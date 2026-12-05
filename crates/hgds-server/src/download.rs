//! Downloads one file: network stream -> bounded channel -> storage thread,
//! then verification and an atomic move into place.
//!
//! All state of the file on disk ([`PartFile`]) lives on its storage thread.
//! Dropping the future of [`download_file`] at any point is safe: the thread
//! stops after the call it is in, and the `.part` file stays for a later resume.

use std::fs::File;
use std::os::fd::OwnedFd;
use std::os::unix::fs::FileExt;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use bytes::{Bytes, BytesMut};
use futures_util::StreamExt;
use reqwest::StatusCode;
use reqwest::header::{ACCEPT_ENCODING, CONTENT_RANGE, HeaderMap, RANGE};
use rustix::fs::{Advice, AtFlags, Mode, OFlags};
use sha1::Sha1;
use sha2::{Digest, Sha256};
use tokio_util::sync::CancellationToken;

use crate::db::{FileRow, FileState, RepoKind, WaitReason};
use crate::hub::{HubClient, HubError};
use crate::storage::{
    Disk, DiskCtl, FILE_FLAGS, FsOp, IoContext, RootDir, Storage, StorageError, TEMP_DIR,
    is_regular, lock, open_dir, split_path, stat_in,
};

const HASH_BUFFER: usize = 1024 * 1024;
/// Received data is written at least this often on a slow connection.
const FLUSH_AFTER: Duration = Duration::from_millis(500);

/// Live progress of one file. Written by its worker, read by the queue.
pub(crate) struct LiveFile {
    pub(crate) done: AtomicU64,
    /// Bytes received from the network and written in this run.
    pub(crate) received: AtomicU64,
    /// Bytes read so far by the check of a whole file; [`NOT_CHECKING`] otherwise.
    checked: AtomicU64,
    status: Mutex<(FileState, Option<WaitReason>)>,
}

const NOT_CHECKING: u64 = u64::MAX;

impl LiveFile {
    pub(crate) fn new(file: &FileRow) -> Self {
        Self {
            done: AtomicU64::new(u64::try_from(file.done_bytes).unwrap_or(0)),
            received: AtomicU64::new(0),
            checked: AtomicU64::new(NOT_CHECKING),
            status: Mutex::new((file.state, None)),
        }
    }

    /// How far the check that reads the whole file is, while it runs.
    pub(crate) fn checked(&self) -> Option<u64> {
        Some(self.checked.load(Ordering::Relaxed)).filter(|&c| c != NOT_CHECKING)
    }

    pub(crate) fn set_state(&self, state: FileState) {
        *lock(&self.status) = (state, None);
    }

    fn set_wait(&self, wait: Option<WaitReason>) {
        lock(&self.status).1 = wait;
    }

    pub(crate) fn status(&self) -> (FileState, Option<WaitReason>) {
        *lock(&self.status)
    }
}

/// Everything needed to download one file of a job.
pub(crate) struct FileJob {
    pub(crate) storage: Storage,
    pub(crate) hub: HubClient,
    pub(crate) job_id: String,
    pub(crate) root: String,
    /// The folder of the job below the root (see [`crate::storage::job_folder`]).
    pub(crate) folder: String,
    pub(crate) kind: RepoKind,
    pub(crate) model_id: String,
    pub(crate) commit: String,
    pub(crate) file: FileRow,
    pub(crate) live: Arc<LiveFile>,
    /// Cancelled by a pause, a cancel or a shutdown of the job.
    pub(crate) stop: CancellationToken,
}

#[derive(Debug)]
pub(crate) struct FileDone {
    pub(crate) skipped: bool,
    pub(crate) sha256: String,
}

#[derive(Debug)]
pub(crate) enum FileError {
    /// The job must wait for the storage and try again.
    Unavailable(String),
    /// The job fails with this code.
    Failed { code: &'static str, message: String },
}

impl FileError {
    pub(crate) fn failed(code: &'static str, message: impl Into<String>) -> Self {
        Self::Failed {
            code,
            message: message.into(),
        }
    }
}

impl From<StorageError> for FileError {
    fn from(e: StorageError) -> Self {
        let message = e.to_string();
        match e {
            StorageError::Unavailable(_) | StorageError::NotInitialized | StorageError::Stalled => {
                Self::Unavailable(message)
            }
            StorageError::NoSpace(_) => Self::failed("insufficient_space", message),
            StorageError::InvalidPath(_) => Self::failed("invalid_path", message),
            StorageError::NotAllowed => Self::failed("path_not_allowed", message),
            StorageError::Failed(_) => Self::failed("storage_unavailable", message),
            StorageError::Aborted => Self::failed("internal", message),
        }
    }
}

// ---- storage side ----

fn file_size(file: &FileRow) -> u64 {
    u64::try_from(file.size).unwrap_or(0)
}

fn temp_dirs<'a>(
    job_id: &'a str,
    dirs: impl Iterator<Item = &'a str>,
) -> impl Iterator<Item = &'a str> {
    [TEMP_DIR, job_id].into_iter().chain(dirs)
}

/// SHA-256 for every file, and the git blob SHA-1 for files that are not in LFS.
struct Hasher {
    sha256: Sha256,
    blob: Option<Sha1>,
}

impl Hasher {
    fn new(file: &FileRow) -> Self {
        let blob = file.sha256.is_none().then(|| {
            let mut h = Sha1::new();
            h.update(format!("blob {}\0", file.size));
            h
        });
        Self {
            sha256: Sha256::new(),
            blob,
        }
    }

    fn update(&mut self, data: &[u8]) {
        self.sha256.update(data);
        if let Some(h) = &mut self.blob {
            h.update(data);
        }
    }

    /// The SHA-256 if the content is the expected one.
    fn verify(self, file: &FileRow) -> Option<String> {
        let sha256 = hex::encode(self.sha256.finalize());
        let ok = match (&file.sha256, self.blob) {
            (Some(expected), _) => *expected == sha256,
            (None, Some(blob)) => hex::encode(blob.finalize()) == file.blob_id,
            (None, None) => false,
        };
        ok.then_some(sha256)
    }
}

/// What the start of a job found on disk for one file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Found {
    Nothing,
    Part(u64),
    /// A final file of the right size. Its content is not checked here.
    Final,
}

/// Looks at all files of a job and checks the free space for what is missing.
/// `folder` is the folder of the job below the root.
pub(crate) fn start_check(
    storage: &Storage,
    ctl: &DiskCtl,
    root_path: &str,
    job_id: &str,
    folder: &str,
    files: &[FileRow],
) -> Result<Vec<Found>, StorageError> {
    let root = storage.open_root(root_path)?;
    let mut found = Vec::with_capacity(files.len());
    let mut missing = 0u64;
    for file in files {
        ctl.check()?;
        let size = file_size(file);
        let (dirs, name) = split_path(&file.path);
        let final_size = size_in(&root, folder.split('/').chain(dirs), name)?;
        let (dirs, _) = split_path(&file.path);
        let part_size = size_in(&root, temp_dirs(job_id, dirs), &format!("{name}.part"))?;
        let f = match (final_size, part_size) {
            (Some(f), _) if f == size => Found::Final,
            (_, Some(p)) if p <= size => Found::Part(p),
            _ => Found::Nothing,
        };
        missing = missing.saturating_add(match f {
            Found::Final => 0,
            Found::Part(p) => size - p,
            Found::Nothing => size,
        });
        found.push(f);
    }
    check_space(storage, &root, missing)?;
    Ok(found)
}

fn size_in<'a>(
    root: &RootDir,
    dirs: impl Iterator<Item = &'a str>,
    name: &str,
) -> Result<Option<u64>, StorageError> {
    let read = || {
        let Some(dir) = open_dir(&root.fd, dirs, false)? else {
            return Ok(None);
        };
        stat_in(&dir, name)
    };
    let stat: std::io::Result<_> = read();
    Ok(stat
        .during("Cannot read a file")?
        .filter(is_regular)
        .and_then(|s| u64::try_from(s.st_size).ok()))
}

fn check_space(storage: &Storage, root: &RootDir, needed: u64) -> Result<(), StorageError> {
    if needed == 0 {
        return Ok(());
    }
    let free = root.space()?.free_bytes;
    let reserve = storage.limits().reserve_bytes;
    if free < needed.saturating_add(reserve) {
        return Err(StorageError::NoSpace(format!(
            "Not enough free space: {needed} bytes needed plus {reserve} bytes reserve, {free} bytes free."
        )));
    }
    Ok(())
}

/// An open `.part` file.
struct Part {
    root: RootDir,
    dir: OwnedFd,
    file: File,
    /// Length of the content that was written.
    offset: u64,
    /// Length that is known to be on stable storage.
    synced: u64,
    /// The hash of the content so far. `None` after a resume: the content from
    /// before is not read again then, and [`PartFile::finish`] reads the whole file once.
    hasher: Option<Hasher>,
}

/// The state that lives on the storage thread of one file.
struct PartFile {
    storage: Storage,
    job_id: String,
    root_path: String,
    /// The folder of the job below the root.
    folder: String,
    file: FileRow,
    live: Arc<LiveFile>,
    part: Option<Part>,
    /// First error of a queued write.
    error: Option<StorageError>,
}

enum Finish {
    Done(String),
    Mismatch,
}

impl PartFile {
    fn part_name(&self) -> String {
        format!("{}.part", split_path(&self.file.path).1)
    }

    /// The folder where the finished file belongs, below the root.
    fn final_dirs(&self) -> impl Iterator<Item = &str> {
        self.folder.split('/').chain(split_path(&self.file.path).0)
    }

    fn part(&mut self) -> Result<&mut Part, StorageError> {
        self.part
            .as_mut()
            .ok_or_else(|| StorageError::Failed("The file is not open.".to_owned()))
    }

    /// The SHA-256 of the final file, if it is there with the expected content.
    fn existing_final(
        &self,
        root: &RootDir,
        ctl: &DiskCtl,
    ) -> Result<Option<String>, StorageError> {
        let (_, name) = split_path(&self.file.path);
        let Some(dir) =
            open_dir(&root.fd, self.final_dirs(), false).during("Cannot open the model folder")?
        else {
            return Ok(None);
        };
        let Some(stat) = stat_in(&dir, name).during("Cannot read the existing file")? else {
            return Ok(None);
        };
        if !is_regular(&stat) {
            return Err(StorageError::InvalidPath(format!(
                "{:?} exists and is not a regular file.",
                self.file.path
            )));
        }
        if u64::try_from(stat.st_size) != Ok(file_size(&self.file)) {
            return Ok(None);
        }
        self.live.set_state(FileState::Verifying);
        let flags = FILE_FLAGS | OFlags::RDONLY;
        let file: File = rustix::fs::openat(&dir, name, flags, Mode::empty())
            .during("Cannot open the existing file")?
            .into();
        let mut hasher = Hasher::new(&self.file);
        self.hash_file(&file, file_size(&self.file), &mut hasher, ctl)?;
        let Some(sha256) = hasher.verify(&self.file) else {
            return Ok(None);
        };
        // The run that moved the file here may have ended before this.
        self.sync_dir(&dir)?;
        Ok(Some(sha256))
    }

    /// Reads `len` bytes of a whole file into `hasher`, and shows how far it is.
    fn hash_file(
        &self,
        file: &File,
        len: u64,
        hasher: &mut Hasher,
        ctl: &DiskCtl,
    ) -> Result<(), StorageError> {
        /// The progress goes away with the check, also when it fails.
        struct Checking<'a>(&'a AtomicU64);
        impl Drop for Checking<'_> {
            fn drop(&mut self) {
                self.0.store(NOT_CHECKING, Ordering::Relaxed);
            }
        }
        let checking = Checking(&self.live.checked);
        checking.0.store(0, Ordering::Relaxed);
        self.storage
            .hook(FsOp::Read, &self.file.path)
            .during("Cannot read a file")?;
        // Read what the server has, not what this machine still has in its cache.
        let _ = rustix::fs::fadvise(file, 0, None, Advice::DontNeed);
        let mut buf = vec![0; HASH_BUFFER];
        let mut at = 0;
        while at < len {
            if at > 0 {
                // Each piece is a storage call of its own, also for the test hook.
                self.storage
                    .hook(FsOp::Read, &self.file.path)
                    .during("Cannot read a file")?;
            }
            ctl.check()?;
            let want = usize::try_from(len - at).map_or(HASH_BUFFER, |n| n.min(HASH_BUFFER));
            let n = file
                .read_at(&mut buf[..want], at)
                .during("Cannot read a file")?;
            if n == 0 {
                return Err(StorageError::Unavailable(
                    "A file became shorter while it was read.".to_owned(),
                ));
            }
            hasher.update(&buf[..n]);
            at += n as u64;
            checking.0.store(at, Ordering::Relaxed);
        }
        Ok(())
    }

    /// Makes the names in a model folder safe.
    fn sync_dir(&self, dir: &OwnedFd) -> Result<(), StorageError> {
        self.storage
            .hook(FsOp::SyncDir, &self.file.path)
            .and_then(|()| Ok(rustix::fs::fsync(dir)?))
            .during("Cannot sync the model folder")
    }

    /// Checks an existing final file, else opens the part.
    /// `Some` is the SHA-256 of a correct final file.
    fn prepare(&mut self, ctl: &DiskCtl) -> Result<Option<String>, StorageError> {
        let root = self.storage.open_root(&self.root_path)?;
        let existing = self.existing_final(&root, ctl)?;
        // The hash can take long. Nothing is created, and no file counts as
        // verified, on a storage that is gone.
        let root = self.storage.reopen_root(&self.root_path, &root)?;
        if let Some(sha256) = existing {
            self.live
                .done
                .store(file_size(&self.file), Ordering::Relaxed);
            return Ok(Some(sha256));
        }
        self.open_part(root, ctl)?;
        Ok(None)
    }

    fn open_part(&mut self, root: RootDir, ctl: &DiskCtl) -> Result<(), StorageError> {
        let size = file_size(&self.file);
        let name = self.part_name();
        let (dirs, _) = split_path(&self.file.path);
        let dirs = temp_dirs(&self.job_id, dirs);
        let have = size_in(&root, dirs, &name)?
            .filter(|p| *p <= size)
            .unwrap_or(0);
        check_space(&self.storage, &root, size - have)?;

        ctl.check()?;
        self.storage
            .hook(FsOp::Write, &name)
            .during("Cannot create the temporary file")?;
        let (dirs, _) = split_path(&self.file.path);
        let dir = open_dir(&root.fd, temp_dirs(&self.job_id, dirs), true)
            .during("Cannot create the temporary folder")?
            .ok_or_else(|| StorageError::Unavailable("The temporary folder is gone.".to_owned()))?;
        let flags = FILE_FLAGS | OFlags::RDWR | OFlags::CREATE;
        let file: File = rustix::fs::openat(&dir, &name, flags, Mode::from_raw_mode(0o666))
            .during("Cannot open the temporary file")?
            .into();
        let meta = file.metadata().during("Cannot read the temporary file")?;
        if !meta.is_file() {
            return Err(StorageError::InvalidPath(
                "The temporary file is not a regular file.".to_owned(),
            ));
        }
        let mut offset = meta.len();
        if offset > size {
            file.set_len(0).during("Cannot reset the temporary file")?;
            offset = 0;
        }
        // What is there already is not read now: on a large file over NFS that takes
        // as long as a download. It is checked with the rest in `finish`.
        let hasher = (offset == 0).then(|| Hasher::new(&self.file));
        self.live.done.store(offset, Ordering::Relaxed);
        self.part = Some(Part {
            root,
            dir,
            file,
            offset,
            synced: offset,
            hasher,
        });
        Ok(())
    }

    /// Checks that the marker is still there, in the directory the part was opened in.
    fn recheck_root(&mut self) -> Result<(), StorageError> {
        let (storage, path) = (self.storage.clone(), self.root_path.clone());
        let part = self.part()?;
        part.root = storage.reopen_root(&path, &part.root)?;
        Ok(())
    }

    /// Queued write. The error is kept for the next [`Self::flushed`].
    fn write(&mut self, data: &Bytes, ctl: &DiskCtl) {
        if self.error.is_some() {
            return;
        }
        if let Err(e) = self.try_write(data) {
            self.error = Some(e);
            ctl.set_failed();
        }
    }

    fn try_write(&mut self, data: &Bytes) -> Result<(), StorageError> {
        if self.part()?.root.checked.elapsed() >= self.storage.limits().marker_recheck {
            self.recheck_root()?;
        }
        let hooked = self.storage.hook(FsOp::Write, &self.file.path);
        let sync_every = self.storage.limits().sync_every;
        let part = self.part()?;
        let written = hooked.and_then(|()| part.file.write_all_at(data, part.offset));
        if let Err(e) = written {
            part.forget_unsynced();
            return Err(e).during("Cannot write the file");
        }
        if let Some(hasher) = &mut part.hasher {
            hasher.update(data);
        }
        part.offset += data.len() as u64;
        let (offset, pending) = (part.offset, part.offset - part.synced);
        self.live.done.store(offset, Ordering::Relaxed);
        self.live
            .received
            .fetch_add(data.len() as u64, Ordering::Relaxed);
        if pending >= sync_every {
            self.sync()?;
        }
        Ok(())
    }

    fn sync(&mut self) -> Result<(), StorageError> {
        let hooked = self.storage.hook(FsOp::Sync, &self.file.path);
        let part = self.part()?;
        if let Err(e) = hooked.and_then(|()| part.file.sync_all()) {
            part.forget_unsynced();
            return Err(e).during("Cannot sync the file");
        }
        part.synced = part.offset;
        Ok(())
    }

    /// Length of the part after all queued writes, or the first write error.
    fn flushed(&mut self) -> Result<u64, StorageError> {
        match self.error.take() {
            Some(e) => Err(e),
            None => Ok(self.part()?.offset),
        }
    }

    /// Throws the part's content away; the download starts at zero again.
    fn restart(&mut self) -> Result<(), StorageError> {
        self.flushed()?;
        let hasher = Hasher::new(&self.file);
        let part = self.part()?;
        part.file
            .set_len(0)
            .during("Cannot reset the temporary file")?;
        part.offset = 0;
        part.synced = 0;
        part.hasher = Some(hasher);
        self.live.done.store(0, Ordering::Relaxed);
        Ok(())
    }

    /// Opens a fresh part after [`Self::finish`] deleted the bad one.
    fn reopen(&mut self, ctl: &DiskCtl) -> Result<(), StorageError> {
        let root = self.storage.open_root(&self.root_path)?;
        self.open_part(root, ctl)
    }

    /// Verifies the complete part and moves it into place. A bad part is deleted.
    /// After a resume this reads the whole part once; a pause or cancel then leaves it.
    fn finish(&mut self, ctl: &DiskCtl) -> Result<Finish, StorageError> {
        let size = file_size(&self.file);
        let name = self.part_name();
        self.sync()?;
        let on_disk = self
            .part()?
            .file
            .metadata()
            .during("Cannot read the temporary file")?;
        // The sync may have hung for long. Look again before anything changes.
        self.recheck_root()?;
        let mut part = self
            .part
            .take()
            .ok_or_else(|| StorageError::Failed("The file is not open.".to_owned()))?;
        let complete = on_disk.len() == size && part.offset == size;
        let verified = match part.hasher.take() {
            _ if !complete => None,
            Some(hasher) => hasher.verify(&self.file),
            None => {
                let mut hasher = Hasher::new(&self.file);
                self.hash_file(&part.file, size, &mut hasher, ctl)?;
                // The read can take long: look at the storage again before the move.
                part.root = self.storage.reopen_root(&self.root_path, &part.root)?;
                hasher.verify(&self.file)
            }
        };
        let Some(sha256) = verified else {
            rustix::fs::unlinkat(&part.dir, &name, AtFlags::empty())
                .during("Cannot delete the bad temporary file")?;
            self.live.done.store(0, Ordering::Relaxed);
            return Ok(Finish::Mismatch);
        };

        ctl.check()?;
        self.storage
            .hook(FsOp::Rename, &self.file.path)
            .during("Cannot move the file into place")?;
        ctl.check()?;
        let (_, final_name) = split_path(&self.file.path);
        let dir = open_dir(&part.root.fd, self.final_dirs(), true)
            .during("Cannot create the model folder")?
            .ok_or_else(|| StorageError::Unavailable("The model folder is gone.".to_owned()))?;
        rustix::fs::renameat(&part.dir, &name, &dir, final_name)
            .during("Cannot move the file into place")?;
        self.sync_dir(&dir)?;
        Ok(Finish::Done(sha256))
    }
}

impl Part {
    /// After a failed write or sync the cached data may never have reached the
    /// storage, and a later sync would not report it again. Keep only what is safe.
    fn forget_unsynced(&self) {
        let _ = self.file.set_len(self.synced);
    }
}

// ---- network side ----

enum Fetch {
    /// Counts as one attempt.
    Network(String),
    RateLimited(Duration),
    Fatal(FileError),
}

impl From<StorageError> for Fetch {
    fn from(e: StorageError) -> Self {
        Self::Fatal(e.into())
    }
}

impl From<HubError> for Fetch {
    fn from(e: HubError) -> Self {
        let message = e.to_string();
        match e {
            HubError::Forbidden | HubError::Refused => {
                Self::Fatal(FileError::failed("hf_forbidden", message))
            }
            HubError::NotFound => Self::Fatal(FileError::failed("hf_not_found", message)),
            HubError::RateLimited { retry_after_secs } => {
                Self::RateLimited(Duration::from_secs(retry_after_secs))
            }
            HubError::Unavailable(_) => Self::Network(message),
            HubError::Invalid(_) | HubError::Setup(_) => {
                Self::Fatal(FileError::failed("internal", message))
            }
        }
    }
}

/// Start and total of `Content-Range: bytes start-end/total`.
fn content_range(headers: &HeaderMap) -> Option<(u64, u64)> {
    let value = headers.get(CONTENT_RANGE)?.to_str().ok()?;
    let (range, total) = value.trim().strip_prefix("bytes ")?.split_once('/')?;
    let (start, end) = range.split_once('-')?;
    let (start, end, total) = (
        start.trim().parse::<u64>().ok()?,
        end.trim().parse::<u64>().ok()?,
        total.trim().parse::<u64>().ok()?,
    );
    (start <= end && end < total).then_some((start, total))
}

type PartDisk = Disk<PartFile>;

/// One request: asks for everything after `offset` and writes what arrives.
async fn fetch(job: &FileJob, disk: &PartDisk, offset: u64) -> Result<(), Fetch> {
    let size = file_size(&job.file);
    // A new resolve URL each time: the signed CDN URL behind it expires.
    let url = job
        .hub
        .resolve_url(job.kind, &job.model_id, &job.commit, &job.file.path)?;
    let mut request = job
        .hub
        .download_request(&url)
        .header(ACCEPT_ENCODING, "identity");
    if offset > 0 {
        request = request.header(RANGE, format!("bytes={offset}-"));
    }
    // Errors of `reqwest` contain the signed URL; `from_transport` drops it.
    let response = request
        .send()
        .await
        .map_err(|e| HubError::from_transport(&e))?;
    let status = response.status();
    let mut at = offset;
    match status {
        StatusCode::PARTIAL_CONTENT => {
            if content_range(response.headers()) != Some((offset, size)) {
                disk.run(|p, _| p.restart()).await?;
                return Err(Fetch::Network(
                    "The server sent a different part of the file.".to_owned(),
                ));
            }
        }
        StatusCode::OK => {
            if response.content_length().is_some_and(|l| l != size) {
                return Err(Fetch::Network(
                    "The server announced a different file size.".to_owned(),
                ));
            }
            if offset > 0 {
                disk.run(|p, _| p.restart()).await?;
                at = 0;
            }
        }
        StatusCode::RANGE_NOT_SATISFIABLE => {
            disk.run(|p, _| p.restart()).await?;
            return Err(Fetch::Network(
                "The server refused to continue the file.".to_owned(),
            ));
        }
        // Other client errors do not go away by trying again.
        s if s.is_client_error() && !matches!(s.as_u16(), 401 | 403 | 404 | 408 | 425 | 429) => {
            return Err(Fetch::Fatal(FileError::failed(
                "hf_unavailable",
                format!("The server answered with status {}.", s.as_u16()),
            )));
        }
        s => return Err(HubError::from_status(s, response.headers()).into()),
    }

    let buffer = job.storage.limits().write_buffer;
    let mut buf = BytesMut::with_capacity(buffer);
    let mut flushed_at = Instant::now();
    let mut stream = response.bytes_stream();
    let mut broken = None;
    while let Some(chunk) = stream.next().await {
        let chunk = match chunk {
            Ok(c) => c,
            Err(e) => {
                broken = Some(HubError::from_transport(&e).to_string());
                break;
            }
        };
        at += chunk.len() as u64;
        if at > size {
            disk.run(|p, _| p.restart()).await?;
            return Err(Fetch::Network(
                "The server sent more bytes than expected.".to_owned(),
            ));
        }
        buf.extend_from_slice(&chunk);
        if buf.len() >= buffer || flushed_at.elapsed() >= FLUSH_AFTER {
            submit_write(disk, &mut buf).await?;
            flushed_at = Instant::now();
            if disk.failed() {
                break;
            }
        }
    }
    submit_write(disk, &mut buf).await?;
    let written = disk.run(|p, _| p.flushed()).await?;
    match broken {
        Some(message) => Err(Fetch::Network(message)),
        None if written < size => Err(Fetch::Network(
            "The connection closed before the end of the file.".to_owned(),
        )),
        None => Ok(()),
    }
}

async fn submit_write(disk: &PartDisk, buf: &mut BytesMut) -> Result<(), StorageError> {
    if buf.is_empty() {
        return Ok(());
    }
    let data = buf.split().freeze();
    disk.submit(move |p, ctl| p.write(&data, ctl)).await
}

/// Wait before attempt `attempt + 1`: grows by a factor of 3, with some jitter.
fn backoff(job: &FileJob, attempt: u32) -> Duration {
    let limits = job.storage.limits();
    let wait = limits
        .backoff_base
        .saturating_mul(3u32.saturating_pow(attempt.saturating_sub(1)))
        .min(limits.backoff_max);
    wait.mul_f64(rand::random_range(0.9..1.1))
}

async fn wait(job: &FileJob, reason: WaitReason, time: Duration) {
    job.live.set_wait(Some(reason));
    tokio::time::sleep(time).await;
    job.live.set_wait(None);
}

/// Downloads, verifies and places one file.
pub(crate) async fn download_file(job: FileJob) -> Result<FileDone, FileError> {
    let size = file_size(&job.file);
    let disk = job.storage.open_disk(
        &job.job_id,
        &job.root,
        &job.stop,
        PartFile {
            storage: job.storage.clone(),
            job_id: job.job_id.clone(),
            root_path: job.root.clone(),
            folder: job.folder.clone(),
            file: job.file.clone(),
            live: Arc::clone(&job.live),
            part: None,
            error: None,
        },
    )?;
    if let Some(sha256) = disk.run(|p, ctl| p.prepare(ctl)).await? {
        return Ok(FileDone {
            skipped: true,
            sha256,
        });
    }

    let mut attempts = 0;
    let mut mismatches = 0;
    // Only bytes beyond this count as progress. Without it, a server that makes
    // the file restart again and again would reset the attempts forever.
    let mut best = disk.run(|p, _| p.flushed()).await?;
    loop {
        let offset = disk.run(|p, _| p.flushed()).await?;
        if offset == size {
            job.live.set_state(FileState::Verifying);
            match disk.run(|p, ctl| p.finish(ctl)).await? {
                Finish::Done(sha256) => {
                    return Ok(FileDone {
                        skipped: false,
                        sha256,
                    });
                }
                Finish::Mismatch if mismatches > 0 => {
                    return Err(FileError::failed(
                        "hash_mismatch",
                        format!("{:?} has the wrong content.", job.file.path),
                    ));
                }
                Finish::Mismatch => {
                    mismatches += 1;
                    best = 0;
                    attempts = 0;
                    disk.run(|p, ctl| p.reopen(ctl)).await?;
                    continue;
                }
            }
        }
        job.live.set_state(FileState::Downloading);
        match fetch(&job, &disk, offset).await {
            Ok(()) => {}
            Err(Fetch::Fatal(e)) => return Err(e),
            Err(Fetch::RateLimited(told)) => {
                let limits = job.storage.limits();
                let time = told.clamp(limits.rate_limit_min, limits.rate_limit_max);
                wait(&job, WaitReason::HfRateLimited, time).await;
            }
            Err(Fetch::Network(message)) => {
                let now = disk.run(|p, _| p.flushed()).await?;
                if now > best {
                    best = now;
                    attempts = 0;
                }
                attempts += 1;
                if attempts >= job.storage.limits().attempts {
                    return Err(FileError::failed("network", message));
                }
                wait(&job, WaitReason::NetworkRetry, backoff(&job, attempts)).await;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use reqwest::header::HeaderValue;

    #[test]
    fn content_range_parsing() {
        let parse = |v: &'static str| {
            let mut h = HeaderMap::new();
            h.insert(CONTENT_RANGE, HeaderValue::from_static(v));
            content_range(&h)
        };
        assert_eq!(parse("bytes 5-9/10"), Some((5, 10)));
        for bad in [
            "bytes 5-9/*",
            "bytes 9-5/10",
            "bytes 5-10/10",
            "bytes */10",
            "5-9/10",
            "bytes -1-9/10",
        ] {
            assert_eq!(parse(bad), None, "{bad}");
        }
        assert_eq!(content_range(&HeaderMap::new()), None);
    }

    fn row(sha256: Option<&str>, blob: &str) -> FileRow {
        FileRow {
            path: "a".to_owned(),
            size: 6,
            done_bytes: 0,
            state: FileState::Pending,
            error: None,
            blob_id: blob.to_owned(),
            sha256: sha256.map(str::to_owned),
            checked_bytes: None,
        }
    }

    #[test]
    fn hashes_match_git_and_sha256sum() {
        // `printf 'hello\n' | git hash-object --stdin` and `| sha256sum`.
        const BLOB: &str = "ce013625030ba8dba906f756967f9e9ca394464a";
        const SHA: &str = "5891b5b522d5df086d0ff0b110fbd9d21bb4fc7163af34d08286a2e846f6be03";
        let check = |r: &FileRow, data: &[u8]| {
            let mut h = Hasher::new(r);
            h.update(data);
            h.verify(r)
        };
        assert_eq!(check(&row(None, BLOB), b"hello\n").as_deref(), Some(SHA));
        assert_eq!(
            check(&row(Some(SHA), "x"), b"hello\n").as_deref(),
            Some(SHA)
        );
        assert_eq!(check(&row(None, BLOB), b"hellO\n"), None);
        assert_eq!(check(&row(Some(SHA), "x"), b"hellO\n"), None);
    }
}
