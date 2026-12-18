//! Download links: the files of a finished job for another computer.
//!
//! `POST /api/jobs/{id}/link` gives an address that works without a login, so that any
//! download program can use it. A job with one file gives that file. Other jobs give an
//! uncompressed tar that the server makes while it sends it. Its bytes depend only on the
//! file list, so every part of it can be asked for by itself (`Range`): a broken download
//! continues, and a program can use many connections at once.
//!
//! The storage can hang. Each answer reads on its own thread, never on an async thread,
//! and at most [`MAX_STREAMS`] of them exist.

use std::collections::HashMap;
use std::io;
use std::num::NonZeroU64;
use std::ops::Range;
use std::os::fd::{AsFd, OwnedFd};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::Json;
use axum::body::{Body, Bytes};
use axum::extract::{Path, State};
use axum::http::header::{
    ACCEPT_RANGES, CONTENT_DISPOSITION, CONTENT_LENGTH, CONTENT_RANGE, CONTENT_TYPE, ETAG,
    IF_RANGE, RANGE,
};
use axum::http::{HeaderMap, Method, StatusCode};
use axum::response::{IntoResponse, Response};
use futures_util::stream;
use rustix::fs::{Advice, Mode, OFlags, Stat};
use rustix::io::Errno;
use serde::Serialize;
use sha2::{Digest, Sha256};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;
use tokio::runtime::Handle;
use tokio::sync::{OwnedSemaphorePermit, Semaphore, mpsc, oneshot};
use tokio_util::sync::CancellationToken;

use crate::api::{ApiError, ApiPath, AppState, ErrorCode};
use crate::db::{JobRow, JobState};
use crate::storage::{
    DiskCtl, FILE_FLAGS, FsOp, IoContext, RootDir, Storage, StorageError, check_repo_path,
    is_regular, job_folder, lock, open_dir, split_path, stat_in,
};

/// Every download link starts with this.
pub const DOWNLOAD_PATH: &str = "/api/download/";
pub const LINK_TTL: Duration = Duration::from_secs(24 * 60 * 60);
/// Answers that are sent at the same time. A download program opens up to 16.
pub const MAX_STREAMS: usize = 64;
/// Size of one read, and how many wait for a slow client.
const CHUNK: usize = 1024 * 1024;
const QUEUE: usize = 4;
/// How long an answer waits for a client that does not read.
const PATIENCE: Duration = Duration::from_secs(5 * 60);
/// How far ahead the kernel is asked to read. A network share is slow without this.
const READ_AHEAD: u64 = 16 * 1024 * 1024;

const BLOCK: u64 = 512;
/// Two empty blocks end a tar.
const TAR_END: u64 = 2 * BLOCK;
/// The largest size in the plain size field of a tar header.
const MAX_PLAIN_SIZE: u64 = 0o777_7777_7777;

// ---- links ----

struct Link {
    job_id: String,
    expires: Instant,
    /// Every answer that is being sent holds this too.
    contents: Arc<Contents>,
    /// Ends the answers that are being sent.
    stop: CancellationToken,
}

/// The download links. They live in memory only, like the sessions.
#[derive(Clone)]
pub struct Links {
    by_token: Arc<Mutex<HashMap<String, Link>>>,
    streams: Arc<Semaphore>,
    /// Milliseconds that an answer waits for a client that does not read.
    patience: Arc<AtomicU64>,
}

impl Default for Links {
    fn default() -> Self {
        Self {
            by_token: Arc::default(),
            streams: Arc::new(Semaphore::new(MAX_STREAMS)),
            patience: Arc::new(AtomicU64::new(PATIENCE.as_millis() as u64)),
        }
    }
}

impl Links {
    /// Tests shorten this.
    pub fn set_patience(&self, patience: Duration) {
        let millis = u64::try_from(patience.as_millis()).unwrap_or(u64::MAX);
        self.patience.store(millis, Ordering::Relaxed);
    }

    /// Ends the link of a job and the downloads that use it, and waits a little until
    /// their files are closed.
    pub(crate) async fn close(&self, job_id: &str) {
        let closed: Vec<Link> = {
            let mut links = lock(&self.by_token);
            let mine = links.extract_if(|_, l| l.job_id == job_id);
            mine.map(|(_, l)| l).collect()
        };
        for link in &closed {
            link.stop.cancel();
        }
        let end = Instant::now() + Duration::from_secs(2);
        while closed.iter().any(|l| Arc::strong_count(&l.contents) > 1) && Instant::now() < end {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    /// The token of the job. A link that still works is used again, for the full time:
    /// a download that uses it can continue. Not when the files are others now.
    fn token(&self, job_id: &str, contents: Contents, now: Instant) -> String {
        let mut links = lock(&self.by_token);
        links.retain(|_, l| l.expires > now);
        links.retain(|_, l| l.job_id != job_id || l.contents.version == contents.version);
        if let Some((token, link)) = links.iter_mut().find(|(_, l)| l.job_id == job_id) {
            link.expires = now + LINK_TTL;
            return token.clone();
        }
        let mut bytes = [0u8; 32];
        rand::fill(&mut bytes);
        let token = hex::encode(bytes);
        let link = Link {
            job_id: job_id.to_owned(),
            expires: now + LINK_TTL,
            contents: Arc::new(contents),
            stop: CancellationToken::new(),
        };
        links.insert(token.clone(), link);
        token
    }

    fn find(
        &self,
        token: &str,
        now: Instant,
    ) -> Option<(String, Arc<Contents>, CancellationToken)> {
        let links = lock(&self.by_token);
        let link = links.get(token).filter(|l| l.expires > now)?;
        let contents = Arc::clone(&link.contents);
        Some((link.job_id.clone(), contents, link.stop.clone()))
    }
}

// ---- what a link gives ----

/// Tells a file from another one that took its name. A new download of a file is a new
/// file, also when it has the same size.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct Stamp([i128; 5]);

impl Stamp {
    fn of(s: &Stat) -> Self {
        Self([
            s.st_ino.into(),
            s.st_mtime.into(),
            s.st_mtime_nsec.into(),
            s.st_ctime.into(),
            s.st_ctime_nsec.into(),
        ])
    }
}

struct Entry {
    /// Below the folder of the job.
    path: String,
    size: u64,
    /// Where its header starts in the tar.
    start: u64,
    header_len: u64,
    /// Of the file when the link was made.
    stamp: Stamp,
}

struct Contents {
    /// The name of the download.
    name: String,
    /// The folder inside the tar; `None` when the download is the one file itself.
    folder: Option<String>,
    mtime: u64,
    entries: Vec<Entry>,
    total: u64,
    /// A hash of all stamps: other files are another version.
    version: String,
}

impl Contents {
    fn new(job: &JobRow, files: impl Iterator<Item = (String, u64)>) -> Self {
        let files: Vec<_> = files.collect();
        let last = |path: &str| path.rsplit('/').next().unwrap_or_default().to_owned();
        let (name, folder) = match files.as_slice() {
            [(path, _)] => (safe_name(&last(path)), None),
            _ => (
                safe_name(&format!("{}.tar", job.model_id.replace('/', "--"))),
                Some(last(&job.destination)),
            ),
        };
        let mtime = job
            .finished_at
            .as_deref()
            .and_then(|t| OffsetDateTime::parse(t, &Rfc3339).ok())
            .and_then(|t| u64::try_from(t.unix_timestamp()).ok())
            .unwrap_or(0);
        let mut contents = Self {
            name,
            folder,
            mtime,
            entries: Vec::with_capacity(files.len()),
            total: 0,
            version: String::new(),
        };
        for (path, size) in files {
            let header_len = contents.header(&path, size).len() as u64;
            let start = contents.total;
            let data = match contents.folder {
                Some(_) => size.next_multiple_of(BLOCK),
                None => size,
            };
            contents.total += header_len + data;
            contents.entries.push(Entry {
                path,
                size,
                start,
                header_len,
                stamp: Stamp::default(),
            });
        }
        if contents.folder.is_some() {
            contents.total += TAR_END;
        }
        contents
    }

    fn header(&self, path: &str, size: u64) -> Vec<u8> {
        match &self.folder {
            Some(folder) => tar_header(&format!("{folder}/{path}"), size, self.mtime),
            None => Vec::new(),
        }
    }
}

/// A name that is safe in an address, a header and a shell.
fn safe_name(name: &str) -> String {
    let safe = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-');
    let name: String = name
        .chars()
        .map(|c| if safe(c) { c } else { '_' })
        .collect();
    // Not hidden, not `..` and not an option of a program.
    match name.strip_prefix(['.', '-']) {
        Some(rest) => format!("_{rest}"),
        None => name,
    }
}

/// The header of one file: one block, with the records of POSIX.1-2001 (pax) before it
/// for a name or a size that does not fit there.
fn tar_header(name: &str, size: u64, mtime: u64) -> Vec<u8> {
    let mut records = String::new();
    if name.len() > 100 || !name.is_ascii() {
        records.push_str(&pax_record("path", name));
    }
    let plain_size = if size > MAX_PLAIN_SIZE {
        records.push_str(&pax_record("size", &size.to_string()));
        0
    } else {
        size
    };
    let mut out = Vec::new();
    if !records.is_empty() {
        out.extend(tar_block(b"pax_header", records.len() as u64, mtime, b'x'));
        out.extend(records.as_bytes());
        out.resize(out.len().next_multiple_of(BLOCK as usize), 0);
    }
    // Only programs that ignore the records see a name that is cut.
    let short = &name.as_bytes()[..name.len().min(100)];
    out.extend(tar_block(short, plain_size, mtime, b'0'));
    out
}

fn tar_block(name: &[u8], size: u64, mtime: u64, kind: u8) -> [u8; BLOCK as usize] {
    let mut b = [0u8; BLOCK as usize];
    let mut put = |at: usize, bytes: &[u8]| b[at..at + bytes.len()].copy_from_slice(bytes);
    put(0, name);
    put(100, b"0000644\0");
    put(108, b"0000000\0");
    put(116, b"0000000\0");
    put(124, format!("{size:011o}\0").as_bytes());
    put(
        136,
        format!("{:011o}\0", mtime.min(MAX_PLAIN_SIZE)).as_bytes(),
    );
    // The checksum counts its own field as spaces.
    put(148, b"        ");
    put(156, &[kind]);
    put(257, b"ustar\x0000");
    let sum: u32 = b.iter().map(|&x| u32::from(x)).sum();
    b[148..156].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
    b
}

/// `<length> <key>=<value>\n`, where the length counts itself.
fn pax_record(key: &str, value: &str) -> String {
    let rest = key.len() + value.len() + 3;
    let mut len = rest + 1;
    while rest + len.to_string().len() != len {
        len = rest + len.to_string().len();
    }
    format!("{len} {key}={value}\n")
}

// ---- POST /api/jobs/{id}/link ----

#[derive(Serialize)]
pub struct LinkAnswer {
    path: String,
    name: String,
    size: u64,
    archive: bool,
    expires_at: String,
}

pub async fn create_link(
    State(state): State<AppState>,
    ApiPath(id): ApiPath,
) -> Result<Json<LinkAnswer>, ApiError> {
    let (detail, replaced) = state
        .queue
        .run(move |q| Ok((q.get(&id)?, q.replaced(&id)?)))
        .await?;
    let job = detail.job.row;
    if job.state != JobState::Done {
        return Err(ApiError::new(
            ErrorCode::InvalidState,
            "Only a finished download has a link.",
        ));
    }
    if replaced {
        return Err(changed());
    }
    let files = detail
        .files
        .into_iter()
        .map(|f| (f.path, u64::try_from(f.size).unwrap_or(0)));
    let mut contents = Contents::new(&job, files);
    let folder = job_folder(&job.root, &job.destination)
        .map_err(ApiError::reading)?
        .to_owned();
    let root = job.root.clone();
    let (contents, complete) = state
        .queue
        .storage_ops()
        .run_long(&job.id, &job.root, state.queue.stopping(), move |s, ctl| {
            let complete = all_there(s, ctl, &root, &folder, &mut contents)?;
            Ok((contents, complete))
        })
        .await
        .map_err(ApiError::reading)?;
    if !complete {
        return Err(changed());
    }
    let (name, size, archive) = (
        contents.name.clone(),
        contents.total,
        contents.folder.is_some(),
    );
    let token = state.links.token(&job.id, contents, Instant::now());
    let expires_at = (OffsetDateTime::now_utc() + LINK_TTL)
        .replace_nanosecond(0)
        .map_err(ApiError::internal)?
        .format(&Rfc3339)
        .map_err(ApiError::internal)?;
    Ok(Json(LinkAnswer {
        path: format!("{DOWNLOAD_PATH}{token}/{name}"),
        name,
        size,
        archive,
        expires_at,
    }))
}

fn changed() -> ApiError {
    ApiError::new(
        ErrorCode::NotFound,
        "Some files of this download are no longer on the storage, or they changed.",
    )
}

/// Whether every file is there with its size, so that a download does not break in the
/// middle because of a file that was gone from the start. Notes which files these are.
fn all_there(
    storage: &Storage,
    ctl: &DiskCtl,
    root: &str,
    folder: &str,
    contents: &mut Contents,
) -> Result<bool, StorageError> {
    const WHAT: &str = "Cannot read the files";
    let root = storage.open_root(root)?;
    let mut open: Option<(String, OwnedFd)> = None;
    let mut version = Sha256::new();
    for entry in &mut contents.entries {
        ctl.check()?;
        check_repo_path(&entry.path)?;
        let (dir, name) = entry.path.rsplit_once('/').unwrap_or(("", &entry.path));
        if open.as_ref().is_none_or(|(d, _)| d != dir) {
            let dirs = folder.split('/').chain(split_path(&entry.path).0);
            let Some(fd) = open_dir(&root.fd, dirs, false).during(WHAT)? else {
                return Ok(false);
            };
            open = Some((dir.to_owned(), fd));
        }
        let Some((_, fd)) = &open else {
            return Ok(false);
        };
        match stat_in(fd, name).during(WHAT)? {
            Some(s) if is_regular(&s) && u64::try_from(s.st_size) == Ok(entry.size) => {
                entry.stamp = Stamp::of(&s);
            }
            _ => return Ok(false),
        }
        for part in entry.stamp.0 {
            version.update(part.to_le_bytes());
        }
    }
    contents.version = hex::encode(version.finalize());
    Ok(true)
}

// ---- GET /api/download/{token}/{name} ----

/// `name` is only there so that programs save the download under a good name.
pub async fn download(
    State(state): State<AppState>,
    Path((token, _name)): Path<(String, String)>,
    method: Method,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let gone = || {
        ApiError::new(
            ErrorCode::NotFound,
            "This link does not work any more. Make a new one in the library.",
        )
    };
    let (id, contents, stop) = state.links.find(&token, Instant::now()).ok_or_else(gone)?;
    // Read again: a dataset may have moved, and a deleted job has no link.
    let job = state.queue.run(move |q| q.get_row(&id)).await?;
    let job = job.filter(|j| j.state == JobState::Done).ok_or_else(gone)?;

    let etag = format!("\"{}\"", &contents.version[..32]);
    let text = |name| headers.get(name).and_then(|v| v.to_str().ok());
    let same = text(IF_RANGE).is_none_or(|v| v == etag);
    let range = text(RANGE).filter(|_| same);
    let (status, range) = match range.map(|r| parse_range(r, contents.total)) {
        None | Some(Asked::All) => (StatusCode::OK, 0..contents.total),
        Some(Asked::Part(range)) => (StatusCode::PARTIAL_CONTENT, range),
        Some(Asked::Nothing) => {
            let range = format!("bytes */{}", contents.total);
            return Ok(
                (StatusCode::RANGE_NOT_SATISFIABLE, [(CONTENT_RANGE, range)]).into_response(),
            );
        }
    };
    let kind = match contents.folder {
        Some(_) => "application/x-tar",
        None => "application/octet-stream",
    };
    let mut response = (
        status,
        [
            (ACCEPT_RANGES, "bytes".to_owned()),
            (CONTENT_TYPE, kind.to_owned()),
            (CONTENT_LENGTH, (range.end - range.start).to_string()),
            (
                CONTENT_DISPOSITION,
                format!("attachment; filename=\"{}\"", contents.name),
            ),
            (ETAG, etag),
        ],
    )
        .into_response();
    if status == StatusCode::PARTIAL_CONTENT {
        let value = format!("bytes {}-{}/{}", range.start, range.end - 1, contents.total);
        let value = value.parse().map_err(ApiError::internal)?;
        response.headers_mut().insert(CONTENT_RANGE, value);
    }
    if method != Method::HEAD {
        *response.body_mut() = open_stream(&state, &job, contents, range, stop).await?;
    }
    Ok(response)
}

#[derive(Debug, PartialEq)]
enum Asked {
    All,
    Part(Range<u64>),
    /// The range starts after the end.
    Nothing,
}

/// One range of bytes. Several ranges, or something else, give everything, which the
/// standard allows.
fn parse_range(value: &str, total: u64) -> Asked {
    let number = |s: &str| {
        let digits = !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
        digits.then(|| s.parse().unwrap_or(u64::MAX))
    };
    let Some((first, last)) = value
        .strip_prefix("bytes=")
        .and_then(|r| r.trim().split_once('-'))
    else {
        return Asked::All;
    };
    let range = match (number(first), number(last)) {
        (Some(first), Some(last)) if first <= last => first..last.saturating_add(1).min(total),
        (Some(first), None) if last.is_empty() => first..total,
        (None, Some(count)) if first.is_empty() => total.saturating_sub(count)..total,
        _ => return Asked::All,
    };
    if range.start >= range.end {
        Asked::Nothing
    } else {
        Asked::Part(range)
    }
}

/// Starts the thread that reads the files, and waits until it has opened the first one:
/// after that an error can only break the connection.
async fn open_stream(
    state: &AppState,
    job: &JobRow,
    contents: Arc<Contents>,
    range: Range<u64>,
    stop: CancellationToken,
) -> Result<Body, ApiError> {
    let busy = |m: &str| ApiError::new(ErrorCode::StorageUnavailable, m).with_retry_after(5);
    let storage = state.queue.storage_ops().clone();
    if storage.stalled(&job.root) {
        return Err(ApiError::reading(StorageError::Stalled));
    }
    let permit = Arc::clone(&state.links.streams)
        .try_acquire_owned()
        .map_err(|_| busy("Too many downloads run at the same time. Try again soon."))?;
    let folder = job_folder(&job.root, &job.destination)
        .map_err(ApiError::reading)?
        .to_owned();
    let (ready_tx, ready) = oneshot::channel();
    let (tx, rx) = mpsc::channel(QUEUE);
    let reader = Reader {
        storage: storage.clone(),
        root: job.root.clone(),
        folder,
        contents,
        out: Output {
            buf: Vec::new(),
            tx,
            runtime: Handle::current(),
            patience: Duration::from_millis(state.links.patience.load(Ordering::Relaxed)),
            stop,
        },
        _permit: permit,
    };
    std::thread::Builder::new()
        .name("hgds-send".to_owned())
        .spawn(move || reader.run(range, ready_tx))
        .map_err(|e| ApiError::internal(format!("cannot start a thread: {e}")))?;
    tokio::time::timeout(storage.limits().probe_timeout, ready)
        .await
        .map_err(|_| ApiError::reading(StorageError::Stalled))?
        .map_err(|_| ApiError::internal("a download thread ended unexpectedly"))??;
    Ok(Body::from_stream(stream::unfold(rx, async |mut rx| {
        rx.recv().await.map(|chunk| (chunk, rx))
    })))
}

// ---- the thread that reads ----

enum Stop {
    /// The client went away or does not read, or the link ended.
    Closed,
    Failed(ApiError),
}

impl From<StorageError> for Stop {
    fn from(e: StorageError) -> Self {
        Self::Failed(ApiError::reading(e))
    }
}

/// Collects small pieces, so that the network gets large ones.
struct Output {
    buf: Vec<u8>,
    tx: mpsc::Sender<io::Result<Bytes>>,
    runtime: Handle,
    patience: Duration,
    stop: CancellationToken,
}

impl Output {
    fn flush(&mut self) -> Result<(), Stop> {
        if self.buf.is_empty() {
            return Ok(());
        }
        let chunk = Bytes::from(std::mem::take(&mut self.buf));
        self.send(Ok(chunk))
    }

    /// A client that does not read must not hold a thread and an open file for ever: its
    /// connection breaks, and it can ask for the rest later.
    fn send(&self, chunk: io::Result<Bytes>) -> Result<(), Stop> {
        self.runtime.block_on(async {
            tokio::select! {
                biased;
                () = self.stop.cancelled() => Err(Stop::Closed),
                sent = tokio::time::timeout(self.patience, self.tx.send(chunk)) => match sent {
                    Ok(Ok(())) => Ok(()),
                    _ => Err(Stop::Closed),
                },
            }
        })
    }

    /// Adds at most `len` bytes that `fill` writes. Returns how many `fill` gave.
    fn add(
        &mut self,
        len: u64,
        fill: impl FnOnce(&mut [u8]) -> Result<usize, Stop>,
    ) -> Result<usize, Stop> {
        let start = self.buf.len();
        let len = usize::try_from(len).unwrap_or(CHUNK).min(CHUNK - start);
        if self.buf.capacity() == 0 {
            self.buf.reserve_exact(CHUNK);
        }
        self.buf.resize(start + len, 0);
        let n = fill(&mut self.buf[start..])?;
        self.buf.truncate(start + n);
        if self.buf.len() == CHUNK {
            self.flush()?;
        }
        Ok(n)
    }

    fn bytes(&mut self, mut data: &[u8]) -> Result<(), Stop> {
        while !data.is_empty() {
            let n = self.add(data.len() as u64, |to| {
                to.copy_from_slice(&data[..to.len()]);
                Ok(to.len())
            })?;
            data = &data[n..];
        }
        Ok(())
    }

    fn zeros(&mut self, mut len: u64) -> Result<(), Stop> {
        while len > 0 {
            len -= self.add(len, |to| Ok(to.len()))? as u64;
        }
        Ok(())
    }
}

struct Reader {
    storage: Storage,
    root: String,
    folder: String,
    contents: Arc<Contents>,
    out: Output,
    /// Freed when the thread ends, also after a call that hung.
    _permit: OwnedSemaphorePermit,
}

/// The part of `range` inside `start..start + len`, counted from `start`.
fn overlap(range: &Range<u64>, start: u64, len: u64) -> Range<u64> {
    let from = range.start.clamp(start, start + len) - start;
    let to = range.end.clamp(start, start + len) - start;
    from..to
}

impl Reader {
    fn run(mut self, range: Range<u64>, ready: oneshot::Sender<Result<(), ApiError>>) {
        let mut ready = Some(ready);
        match self.send(&range, &mut ready) {
            Ok(()) | Err(Stop::Closed) => {}
            Err(Stop::Failed(e)) => match ready.take() {
                Some(ready) => {
                    let _ = ready.send(Err(e));
                }
                None => {
                    tracing::warn!(error = e.message, "a download to a computer broke");
                    // Breaks the connection: the client sees that the file is not complete.
                    let _ = self.out.send(Err(io::Error::other(e.message)));
                }
            },
        }
    }

    fn send(
        &mut self,
        range: &Range<u64>,
        ready: &mut Option<oneshot::Sender<Result<(), ApiError>>>,
    ) -> Result<(), Stop> {
        let root = self.storage.open_root(&self.root)?;
        let contents = Arc::clone(&self.contents);
        let entries = &contents.entries;
        let first = entries
            .partition_point(|e| e.start <= range.start)
            .saturating_sub(1);
        for entry in entries[first..].iter().take_while(|e| e.start < range.end) {
            let data_start = entry.start + entry.header_len;
            let data = overlap(range, data_start, entry.size);
            let file = if data.is_empty() {
                None
            } else {
                Some(self.open(&root, entry)?)
            };
            start(ready)?;
            let head = overlap(range, entry.start, entry.header_len);
            if !head.is_empty() {
                let header = contents.header(&entry.path, entry.size);
                self.out
                    .bytes(&header[head.start as usize..head.end as usize])?;
            }
            if let Some(file) = file {
                self.file(&file, entry, data)?;
            }
            if contents.folder.is_some() {
                let pad = entry.size.next_multiple_of(BLOCK) - entry.size;
                let pad = overlap(range, data_start + entry.size, pad);
                self.out.zeros(pad.end - pad.start)?;
            }
        }
        start(ready)?;
        if contents.folder.is_some() {
            let end = overlap(range, contents.total - TAR_END, TAR_END);
            self.out.zeros(end.end - end.start)?;
        }
        self.out.flush()
    }

    fn open(&self, root: &RootDir, entry: &Entry) -> Result<OwnedFd, Stop> {
        const WHAT: &str = "Cannot open a file";
        check_repo_path(&entry.path)?;
        let (dirs, name) = split_path(&entry.path);
        let dir = open_dir(&root.fd, self.folder.split('/').chain(dirs), false)
            .during(WHAT)?
            .ok_or_else(|| Stop::Failed(changed()))?;
        self.storage.hook(FsOp::Read, &entry.path).during(WHAT)?;
        let fd = match rustix::fs::openat(&dir, name, FILE_FLAGS | OFlags::RDONLY, Mode::empty()) {
            Err(Errno::NOENT) => return Err(Stop::Failed(changed())),
            other => other.during(WHAT)?,
        };
        let stat = rustix::fs::fstat(&fd).during(WHAT)?;
        if !is_regular(&stat)
            || u64::try_from(stat.st_size) != Ok(entry.size)
            || Stamp::of(&stat) != entry.stamp
        {
            return Err(Stop::Failed(changed()));
        }
        Ok(fd)
    }

    fn file(&mut self, file: &OwnedFd, entry: &Entry, data: Range<u64>) -> Result<(), Stop> {
        let mut at = data.start;
        let mut advised = at;
        while at < data.end {
            // The kernel reads this part while the part before it is sent.
            let ahead = (at + READ_AHEAD).min(data.end);
            if ahead - advised >= READ_AHEAD / 4 || (ahead == data.end && advised < ahead) {
                advise(file, advised..ahead);
                advised = ahead;
            }
            let n = self.out.add(data.end - at, |to| {
                loop {
                    match rustix::io::pread(file, &mut *to, at) {
                        Err(Errno::INTR) => {}
                        Ok(0) => return Err(Stop::Failed(changed())),
                        other => return Ok(other.during("Cannot read a file")?),
                    }
                }
            })?;
            at += n as u64;
        }
        debug_assert!(at <= entry.size);
        Ok(())
    }
}

/// Only a hint: without it the download is slower.
fn advise(file: impl AsFd, range: Range<u64>) {
    let len = NonZeroU64::new(range.end - range.start);
    let _ = rustix::fs::fadvise(file, range.start, len, Advice::WillNeed);
}

/// Tells the request that the answer can start.
fn start(ready: &mut Option<oneshot::Sender<Result<(), ApiError>>>) -> Result<(), Stop> {
    match ready.take() {
        Some(ready) => ready.send(Ok(())).map_err(|_| Stop::Closed),
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranges() {
        for (value, want) in [
            ("bytes=0-", Asked::Part(0..100)),
            ("bytes=0-0", Asked::Part(0..1)),
            ("bytes=10-19", Asked::Part(10..20)),
            ("bytes=90-500", Asked::Part(90..100)),
            ("bytes=5-99999999999999999999999", Asked::Part(5..100)),
            ("bytes=-10", Asked::Part(90..100)),
            ("bytes=-500", Asked::Part(0..100)),
            ("bytes=100-", Asked::Nothing),
            ("bytes=99999999999999999999999-", Asked::Nothing),
            ("bytes=-0", Asked::Nothing),
            ("bytes=0-1,5-6", Asked::All),
            ("bytes=5-1", Asked::All),
            ("bytes=-", Asked::All),
            ("bytes=+1-2", Asked::All),
            ("items=0-1", Asked::All),
            ("", Asked::All),
        ] {
            assert_eq!(parse_range(value, 100), want, "{value:?}");
        }
        assert_eq!(parse_range("bytes=0-", 0), Asked::Nothing);
    }

    #[test]
    fn names_are_safe() {
        for (name, want) in [
            ("org--name.tar", "org--name.tar"),
            ("a b'\"$(x).bin", "a_b____x_.bin"),
            ("é.bin", "_.bin"),
            (".gitattributes", "_gitattributes"),
            ("..", "_."),
            ("-rf", "_rf"),
        ] {
            assert_eq!(safe_name(name), want);
        }
    }

    #[test]
    fn pax_records_count_themselves() {
        for len in (0..2000).chain([9_990, 99_990]) {
            let record = pax_record("path", &"x".repeat(len));
            let (count, _) = record.split_once(' ').unwrap();
            assert_eq!(count.parse::<usize>().unwrap(), record.len());
        }
    }

    #[test]
    fn a_link_expires_and_is_used_again_until_then() {
        let files = |version: &str| Contents {
            name: "a".to_owned(),
            folder: None,
            mtime: 0,
            entries: Vec::new(),
            total: 0,
            version: version.to_owned(),
        };
        let links = Links::default();
        let t0 = Instant::now();
        let hour = Duration::from_secs(3600);
        let a = links.token("a", files("1"), t0);
        assert_eq!(a.len(), 64);
        assert_ne!(links.token("b", files("1"), t0), a);
        assert_eq!(links.token("a", files("1"), t0 + hour), a);
        let other = links.token("c", files("1"), t0);
        assert_ne!(links.token("c", files("2"), t0), other, "other files");
        assert!(links.find(&other, t0).is_none());
        assert_eq!(links.find(&a, t0 + LINK_TTL).unwrap().0, "a");
        assert!(links.find(&a, t0 + hour + LINK_TTL).is_none());
        assert!(links.find("x", t0).is_none());
        assert_ne!(links.token("a", files("1"), t0 + hour + LINK_TTL), a);
        assert_eq!(lock(&links.by_token).len(), 1);
    }
}
