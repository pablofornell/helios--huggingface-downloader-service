//! Fake Hub, fake CDN, a switchable storage fault, and a running engine.

use std::collections::{HashMap, VecDeque};
use std::io;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use axum::Router;
use axum::body::{Body, Bytes};
use axum::extract::State;
use axum::http::header::{AUTHORIZATION, CONTENT_LENGTH, CONTENT_RANGE, LOCATION, RANGE};
use axum::http::{HeaderMap, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use futures_util::stream;
use hgds_server::config::Secret;
use hgds_server::db::{Db, DbHook, JobState};
use hgds_server::hub::HubClient;
use hgds_server::queue::{CreateJob, JobDetail, Queue};
use hgds_server::storage::{FsHook, FsOp, Limits, MARKER, Storage};
use serde_json::json;
use sha1::Sha1;
use sha2::{Digest, Sha256};
use tokio::net::TcpListener;
use tokio::runtime::Handle;

pub const TOKEN: &str = "hf_engine_token";
pub const SIGNATURE: &str = "sig=TOP-SECRET-SIGNATURE";
pub const COMMIT: &str = "1111111111111111111111111111111111111111";
pub const MODEL: &str = "org/model";

/// How the CDN answers one request for a file.
#[derive(Clone, Debug)]
pub enum Reply {
    Normal,
    /// Breaks the connection after this many body bytes.
    DropAfter(usize),
    /// Sends this many body bytes and then nothing more.
    HangAfter(usize),
    /// Answers 200 with the whole file even to a range request.
    IgnoreRange,
    /// Ignores the range and breaks the connection after this many bytes.
    IgnoreRangeDrop(usize),
    /// 206, but starting one byte too late.
    WrongStart,
    /// 206 with a wrong total size.
    WrongTotal,
    /// Right length, wrong content.
    Garbage,
    /// No content length, and more bytes than the file has.
    TooLong,
    Status(u16),
    /// The Hub redirects to a signed URL on a server that refuses connections.
    DeadCdn,
    /// 429 with this Retry-After.
    Limited(u64),
    /// Sends the body in pieces of this size with this pause between them.
    Slow(usize, Duration),
}

#[derive(Clone)]
pub struct FakeFile {
    pub path: String,
    pub data: Vec<u8>,
    pub lfs: bool,
}

#[derive(Debug, Clone)]
pub struct Seen {
    pub path: String,
    pub range: Option<String>,
    pub authorization: Option<String>,
}

#[derive(Default)]
struct NetState {
    /// Commits of each model with their files; the last one is `main`.
    models: HashMap<String, Vec<(String, Vec<FakeFile>)>>,
    /// The Hub claims this commit, whatever was asked for.
    claimed_commit: Option<String>,
    info_seen: Vec<String>,
    once: HashMap<String, VecDeque<Reply>>,
    always: HashMap<String, Reply>,
    hub_once: HashMap<String, VecDeque<Reply>>,
    hub_seen: Vec<Seen>,
    cdn_seen: Vec<Seen>,
}

#[derive(Clone)]
pub struct Net {
    pub hub: SocketAddr,
    pub cdn: SocketAddr,
    state: Arc<Mutex<NetState>>,
    /// File downloads in progress at the CDN, and the most there ever were.
    pub active: Arc<AtomicUsize>,
    pub peak: Arc<AtomicUsize>,
}

impl NetState {
    /// The commit that a revision means, with its files.
    fn at(&self, id: &str, revision: &str) -> Option<&(String, Vec<FakeFile>)> {
        let commits = self.models.get(id)?;
        match revision {
            "main" => commits.last(),
            _ => commits.iter().find(|(commit, _)| commit == revision),
        }
    }
}

impl Net {
    pub async fn start() -> Self {
        let hub = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let cdn = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let net = Self {
            hub: hub.local_addr().unwrap(),
            cdn: cdn.local_addr().unwrap(),
            state: Arc::default(),
            active: Arc::default(),
            peak: Arc::default(),
        };
        let hub_app = Router::new().fallback(hub_handler).with_state(net.clone());
        let cdn_app = Router::new().fallback(cdn_handler).with_state(net.clone());
        tokio::spawn(async move { axum::serve(hub, hub_app).await });
        tokio::spawn(async move { axum::serve(cdn, cdn_app).await });
        net
    }

    pub fn set_model(&self, id: &str, files: &[FakeFile]) {
        let mut s = self.state.lock().unwrap();
        let commits = vec![(COMMIT.to_owned(), files.to_vec())];
        s.models.insert(id.to_owned(), commits);
    }

    /// A new commit of a model; `main` moves to it and the old commits stay.
    pub fn push_commit(&self, id: &str, commit: &str, files: &[FakeFile]) {
        let mut s = self.state.lock().unwrap();
        let commits = s.models.get_mut(id).unwrap();
        commits.push((commit.to_owned(), files.to_vec()));
    }

    /// The Hub answers every info request with this commit hash.
    pub fn claim_commit(&self, commit: &str) {
        self.state.lock().unwrap().claimed_commit = Some(commit.to_owned());
    }

    /// The revisions of all info requests, in order.
    pub fn info_seen(&self) -> Vec<String> {
        self.state.lock().unwrap().info_seen.clone()
    }

    /// The next CDN requests for this file get these replies, then the normal one.
    pub fn script(&self, path: &str, replies: &[Reply]) {
        let mut s = self.state.lock().unwrap();
        s.once
            .insert(path.to_owned(), replies.iter().cloned().collect());
    }

    pub fn always(&self, path: &str, reply: Reply) {
        self.state
            .lock()
            .unwrap()
            .always
            .insert(path.to_owned(), reply);
    }

    /// The next resolve requests at the Hub itself get these replies.
    pub fn script_hub(&self, path: &str, replies: &[Reply]) {
        let mut s = self.state.lock().unwrap();
        s.hub_once
            .insert(path.to_owned(), replies.iter().cloned().collect());
    }

    pub fn cdn_seen(&self, path: &str) -> Vec<Seen> {
        let s = self.state.lock().unwrap();
        s.cdn_seen
            .iter()
            .filter(|r| r.path == path)
            .cloned()
            .collect()
    }

    pub fn all_cdn_seen(&self) -> Vec<Seen> {
        self.state.lock().unwrap().cdn_seen.clone()
    }

    pub fn resolves(&self, path: &str) -> Vec<Seen> {
        let s = self.state.lock().unwrap();
        s.hub_seen
            .iter()
            .filter(|r| r.path == path)
            .cloned()
            .collect()
    }
}

fn header(headers: &HeaderMap, name: axum::http::HeaderName) -> Option<String> {
    Some(headers.get(name)?.to_str().ok()?.to_owned())
}

fn status_reply(reply: &Reply) -> Option<Response> {
    match reply {
        Reply::Status(code) => Some(StatusCode::from_u16(*code).unwrap().into_response()),
        Reply::Limited(secs) => Some(
            (
                StatusCode::TOO_MANY_REQUESTS,
                [("retry-after", secs.to_string())],
            )
                .into_response(),
        ),
        _ => None,
    }
}

pub fn sha256(data: &[u8]) -> String {
    hex::encode(Sha256::digest(data))
}

pub fn blob_sha1(data: &[u8]) -> String {
    let mut h = Sha1::new();
    h.update(format!("blob {}\0", data.len()));
    h.update(data);
    hex::encode(h.finalize())
}

async fn hub_handler(State(net): State<Net>, uri: Uri, headers: HeaderMap) -> Response {
    let path = uri.path().to_owned();
    if let Some(rest) = path.strip_prefix("/api/models/")
        && let Some((id, revision)) = rest.split_once("/revision/")
    {
        let mut state = net.state.lock().unwrap();
        state.info_seen.push(revision.to_owned());
        let Some((commit, files)) = state.at(id, revision) else {
            return StatusCode::NOT_FOUND.into_response();
        };
        let siblings: Vec<_> = files
            .iter()
            .map(|f| {
                let size = f.data.len();
                let mut v =
                    json!({"rfilename": f.path, "size": size, "blobId": blob_sha1(&f.data)});
                if f.lfs {
                    // The blob id of an LFS file belongs to its pointer, not its content.
                    v["blobId"] = json!("f".repeat(40));
                    v["lfs"] = json!({"sha256": sha256(&f.data), "size": size, "pointerSize": 1});
                }
                v
            })
            .collect();
        let sha = state.claimed_commit.as_ref().unwrap_or(commit);
        let body = json!({"id": id, "sha": sha, "siblings": siblings}).to_string();
        return ([("content-type", "application/json")], body).into_response();
    }
    let Some((id, rest)) = path[1..].split_once("/resolve/") else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let (revision, file) = rest.split_once('/').unwrap();
    let mut state = net.state.lock().unwrap();
    let known = state.at(id, revision).is_some_and(|(c, _)| c == revision);
    assert!(known, "downloads must use a pinned commit, not {revision}");
    state.hub_seen.push(Seen {
        path: file.to_owned(),
        range: header(&headers, RANGE),
        authorization: header(&headers, AUTHORIZATION),
    });
    let scripted = state.hub_once.get_mut(file).and_then(VecDeque::pop_front);
    if let Some(r) = scripted.as_ref().and_then(status_reply) {
        return r;
    }
    let cdn = match scripted {
        Some(Reply::DeadCdn) => "127.0.0.1:1".to_owned(),
        _ => net.cdn.to_string(),
    };
    let target = format!("http://{cdn}/blob/{revision}/{id}/{file}?{SIGNATURE}");
    (StatusCode::FOUND, [(LOCATION, target)]).into_response()
}

struct ActiveGuard(Arc<AtomicUsize>);

impl Drop for ActiveGuard {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

/// The rest of a fake body: the data to send, then what to do.
struct Pieces {
    data: Vec<u8>,
    at: usize,
    piece: usize,
    pause: Duration,
    end: End,
    _guard: ActiveGuard,
}

#[derive(Clone, Copy)]
enum End {
    Close,
    Break,
    Hang,
}

fn body(pieces: Pieces) -> Body {
    Body::from_stream(stream::unfold(pieces, |mut p| async move {
        if p.at < p.data.len() {
            if !p.pause.is_zero() {
                tokio::time::sleep(p.pause).await;
            }
            let end = (p.at + p.piece).min(p.data.len());
            let chunk = Bytes::copy_from_slice(&p.data[p.at..end]);
            p.at = end;
            return Some((Ok(chunk), p));
        }
        match p.end {
            End::Close => None,
            End::Break => {
                // Lets the bytes before the break reach the client first.
                tokio::time::sleep(Duration::from_millis(30)).await;
                Some((Err(io::Error::other("broken on purpose")), p))
            }
            End::Hang => std::future::pending().await,
        }
    }))
}

async fn cdn_handler(State(net): State<Net>, uri: Uri, headers: HeaderMap) -> Response {
    let path = uri.path().strip_prefix("/blob/").unwrap().to_owned();
    let mut segments = path.splitn(4, '/');
    let commit = segments.next().unwrap();
    let id = format!("{}/{}", segments.next().unwrap(), segments.next().unwrap());
    let file = segments.next().unwrap().to_owned();
    let range = header(&headers, RANGE);
    let (data, reply) = {
        let mut state = net.state.lock().unwrap();
        state.cdn_seen.push(Seen {
            path: file.clone(),
            range: range.clone(),
            authorization: header(&headers, AUTHORIZATION),
        });
        let (_, files) = state.at(&id, commit).unwrap();
        let data = files.iter().find(|f| f.path == file).unwrap().data.clone();
        let scripted = state.once.get_mut(&file).and_then(VecDeque::pop_front);
        let reply = scripted
            .or_else(|| state.always.get(&file).cloned())
            .unwrap_or(Reply::Normal);
        (data, reply)
    };
    if let Some(r) = status_reply(&reply) {
        return r;
    }
    let now = net.active.fetch_add(1, Ordering::SeqCst) + 1;
    net.peak.fetch_max(now, Ordering::SeqCst);
    let guard = ActiveGuard(Arc::clone(&net.active));

    let ignore_range = matches!(reply, Reply::IgnoreRange | Reply::IgnoreRangeDrop(_));
    let start = range
        .filter(|_| !ignore_range)
        .map(|r| {
            let from = r.strip_prefix("bytes=").unwrap().strip_suffix('-').unwrap();
            from.parse::<usize>().unwrap()
        })
        .unwrap_or(0);
    let total = data.len();
    let partial = start > 0;
    if partial && start >= total {
        return StatusCode::RANGE_NOT_SATISFIABLE.into_response();
    }
    let mut send = data[start..].to_vec();
    let full = send.len();
    let (mut piece, mut pause, mut end) = (4096, Duration::ZERO, End::Close);
    match reply {
        Reply::DropAfter(n) | Reply::IgnoreRangeDrop(n) => {
            send.truncate(n);
            end = End::Break;
        }
        Reply::HangAfter(n) => {
            send.truncate(n);
            end = End::Hang;
        }
        Reply::Garbage => send.iter_mut().for_each(|b| *b ^= 0x55),
        Reply::TooLong => send.extend_from_slice(&[7; 1000]),
        Reply::Slow(size, p) => (piece, pause) = (size, p),
        _ => {}
    }
    let mut response = Response::builder();
    let range_header = |start: usize, total: usize| format!("bytes {start}-{}/{total}", total - 1);
    response = match reply {
        Reply::WrongStart => response
            .status(206)
            .header(CONTENT_RANGE, range_header(start + 1, total)),
        Reply::WrongTotal => response
            .status(206)
            .header(CONTENT_RANGE, range_header(start, total + 5)),
        _ if partial => response
            .status(206)
            .header(CONTENT_RANGE, range_header(start, total)),
        _ => response.status(200),
    };
    if !matches!(reply, Reply::TooLong) {
        response = response.header(CONTENT_LENGTH, full);
    }
    response
        .body(body(Pieces {
            data: send,
            at: 0,
            piece,
            pause,
            end,
            _guard: guard,
        }))
        .unwrap()
}

// ---- storage faults ----

/// Delays or fails storage calls while the engine runs.
#[derive(Clone, Default)]
pub struct Faults {
    inner: Arc<FaultsInner>,
}

#[derive(Default)]
struct FaultsInner {
    hang: Mutex<Vec<FsOp>>,
    released: Condvar,
    errors: Mutex<Vec<(FsOp, i32)>>,
    /// Every call that reached the storage, after any hang.
    calls: Mutex<Vec<(FsOp, String)>>,
    waiting: AtomicUsize,
}

impl Faults {
    pub fn hook(&self) -> FsHook {
        let me = self.clone();
        Arc::new(move |op, path| me.call(op, path))
    }

    fn call(&self, op: FsOp, path: &str) -> io::Result<()> {
        let mut hang = self.inner.hang.lock().unwrap();
        if hang.contains(&op) {
            // Counted only here: a call that does not hang was never waiting.
            self.inner.waiting.fetch_add(1, Ordering::SeqCst);
            while hang.contains(&op) {
                hang = self.inner.released.wait(hang).unwrap();
            }
            self.inner.waiting.fetch_sub(1, Ordering::SeqCst);
        }
        drop(hang);
        self.inner.calls.lock().unwrap().push((op, path.to_owned()));
        match self
            .inner
            .errors
            .lock()
            .unwrap()
            .iter()
            .find(|(o, _)| *o == op)
        {
            Some((_, code)) => Err(io::Error::from_raw_os_error(*code)),
            None => Ok(()),
        }
    }

    /// Calls of this kind hang until `release`.
    pub fn hang(&self, op: FsOp) {
        self.inner.hang.lock().unwrap().push(op);
    }

    pub fn release(&self) {
        self.inner.hang.lock().unwrap().clear();
        self.inner.released.notify_all();
    }

    /// Calls of this kind fail with this errno until `heal`.
    pub fn fail(&self, op: FsOp, errno: i32) {
        self.inner.errors.lock().unwrap().push((op, errno));
    }

    pub fn heal(&self) {
        self.inner.errors.lock().unwrap().clear();
    }

    /// Storage threads stuck in a hanging call now.
    pub fn waiting(&self) -> usize {
        self.inner.waiting.load(Ordering::SeqCst)
    }

    /// Calls of this kind for one path.
    pub fn count_at(&self, op: FsOp, path: &str) -> usize {
        let calls = self.inner.calls.lock().unwrap();
        calls.iter().filter(|(o, p)| *o == op && p == path).count()
    }

    pub fn count(&self, op: FsOp) -> usize {
        let calls = self.inner.calls.lock().unwrap();
        calls.iter().filter(|(o, _)| *o == op).count()
    }
}

// ---- slow database ----

/// Makes every database call hang, with the database locked.
#[derive(Clone, Default)]
pub struct DbGate {
    inner: Arc<(Mutex<bool>, Condvar)>,
    waiting: Arc<AtomicUsize>,
}

impl DbGate {
    pub fn hook(&self) -> DbHook {
        let me = self.clone();
        Arc::new(move || {
            let (hung, released) = &*me.inner;
            let guard = hung.lock().unwrap();
            if *guard {
                me.waiting.fetch_add(1, Ordering::SeqCst);
                // Bounded, so that a test which blocks itself fails and does not hang.
                let limit = Duration::from_secs(20);
                drop(released.wait_timeout_while(guard, limit, |h| *h).unwrap());
                me.waiting.fetch_sub(1, Ordering::SeqCst);
            }
        })
    }

    pub fn hang(&self) {
        *self.inner.0.lock().unwrap() = true;
    }

    pub fn release(&self) {
        *self.inner.0.lock().unwrap() = false;
        self.inner.1.notify_all();
    }

    /// Calls that hang inside the database (others wait for its lock).
    pub fn waiting(&self) -> usize {
        self.waiting.load(Ordering::SeqCst)
    }
}

// ---- engine ----

pub fn limits() -> Limits {
    Limits {
        probe_timeout: Duration::from_millis(400),
        probe_interval: Duration::from_millis(100),
        write_stall: Duration::from_millis(300),
        storage_retry: Duration::from_millis(100),
        marker_recheck: Duration::ZERO,
        progress_interval: Duration::from_millis(50),
        persist_interval: Duration::from_millis(100),
        attempts: 5,
        backoff_base: Duration::from_millis(20),
        backoff_max: Duration::from_millis(60),
        rate_limit_min: Duration::from_millis(400),
        rate_limit_max: Duration::from_millis(800),
        reserve_bytes: 0,
        write_buffer: 4096,
        queue_depth: 2,
        sync_every: 64 * 1024,
        shutdown: Duration::from_secs(2),
    }
}

pub struct Engine {
    pub net: Net,
    pub db: Db,
    pub queue: Queue,
    pub faults: Faults,
    pub gate: DbGate,
    /// Allowed root; holds `models` (the download root) and `outside`.
    pub dir: tempfile::TempDir,
    pub limits: Limits,
}

pub fn data(len: usize, seed: usize) -> Vec<u8> {
    (0..len)
        .map(|i| ((i * 31 + i / 251 + seed * 7) % 256) as u8)
        .collect()
}

pub fn file(path: &str, data: Vec<u8>, lfs: bool) -> FakeFile {
    FakeFile {
        path: path.to_owned(),
        data,
        lfs,
    }
}

/// A model with one LFS file of 100 000 bytes.
pub fn one_file() -> Vec<FakeFile> {
    vec![file("big.bin", data(100_000, 1), true)]
}

impl Engine {
    pub async fn start(files: &[FakeFile]) -> Self {
        Self::start_with(files, limits()).await
    }

    pub async fn start_with(files: &[FakeFile], limits: Limits) -> Self {
        Self::start_on(files, limits, &Handle::current()).await
    }

    /// Runs the engine on another runtime than the test.
    pub async fn start_on(files: &[FakeFile], limits: Limits, engine: &Handle) -> Self {
        let net = Net::start().await;
        net.set_model(MODEL, files);
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("models")).unwrap();
        let gate = DbGate::default();
        let db = Db::open_with(&dir.path().join("hgds.db"), Some(gate.hook())).unwrap();
        db.set_download_path(dir.path().join("models").to_str().unwrap())
            .unwrap();
        db.set_parallel_files(3).unwrap();
        std::fs::write(dir.path().join("models").join(MARKER), "x").unwrap();
        let faults = Faults::default();
        let queue = start_queue(&net, &db, &dir, &limits, &faults, engine);
        Self {
            net,
            db,
            queue,
            faults,
            gate,
            dir,
            limits,
        }
    }

    /// A new engine on the same database and folders, like a restarted process.
    pub async fn restart(&mut self) {
        self.queue.shutdown().await;
        self.start_again();
    }

    pub fn start_again(&mut self) {
        self.queue = start_queue(
            &self.net,
            &self.db,
            &self.dir,
            &self.limits,
            &self.faults,
            &Handle::current(),
        );
    }

    pub fn root(&self) -> PathBuf {
        self.dir.path().join("models")
    }

    pub fn final_path(&self, file: &str) -> PathBuf {
        self.root().join(MODEL).join(file)
    }

    pub fn temp_dir(&self, id: &str) -> PathBuf {
        self.root().join(".hgds").join(id)
    }

    pub fn part_path(&self, id: &str, file: &str) -> PathBuf {
        self.temp_dir(id).join(format!("{file}.part"))
    }

    pub fn part_len(&self, id: &str, file: &str) -> u64 {
        std::fs::metadata(self.part_path(id, file)).map_or(0, |m| m.len())
    }

    pub fn remove_marker(&self) {
        std::fs::remove_file(self.root().join(MARKER)).unwrap();
    }

    pub fn put_marker(&self) {
        std::fs::write(self.root().join(MARKER), "x").unwrap();
    }

    pub async fn create(&self) -> String {
        self.create_model(MODEL).await.job.row.id
    }

    pub async fn create_model(&self, model: &str) -> JobDetail {
        self.queue.create(request(model, None)).await.unwrap()
    }

    pub async fn wait(&self, id: &str, state: JobState) -> JobDetail {
        self.wait_job(id, state.as_str(), |d| d.job.row.state == state)
            .await
    }

    pub async fn wait_job(
        &self,
        id: &str,
        what: &str,
        ok: impl Fn(&JobDetail) -> bool,
    ) -> JobDetail {
        let end = Instant::now() + Duration::from_secs(15);
        loop {
            let d = self.queue.get(id).unwrap();
            if ok(&d) {
                return d;
            }
            assert!(Instant::now() < end, "never got {what}: {d:?}");
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }

    /// Waits until the part has at least this many bytes.
    pub async fn wait_part(&self, id: &str, file: &str, len: u64) {
        eventually("part length", || self.part_len(id, file) >= len).await;
    }

    pub async fn expect_error(&self, id: &str, code: &str) -> JobDetail {
        let d = self
            .wait_job(id, "an end", |d| {
                matches!(d.job.row.state, JobState::Failed | JobState::Done)
            })
            .await;
        assert_eq!(
            d.job.row.error.as_ref().map(|e| e.code.as_str()),
            Some(code)
        );
        d
    }

    /// All files of the model are in place with the right content.
    pub fn assert_files(&self, files: &[FakeFile]) {
        for f in files {
            let got = std::fs::read(self.final_path(&f.path)).unwrap();
            assert!(got == f.data, "{} differs", f.path);
        }
    }
}

fn start_queue(
    net: &Net,
    db: &Db,
    dir: &tempfile::TempDir,
    limits: &Limits,
    faults: &Faults,
    engine: &Handle,
) -> Queue {
    let hub = HubClient::new(
        url::Url::parse(&format!("http://{}", net.hub)).unwrap(),
        Some(&Secret::new(TOKEN)),
    )
    .unwrap();
    let storage = Storage::new(
        vec![dir.path().to_owned()],
        limits.clone(),
        Some(faults.hook()),
    );
    Queue::start(db.clone(), hub, storage, engine).unwrap()
}

pub fn request(model: &str, files: Option<&[&str]>) -> CreateJob {
    CreateJob {
        model_id: model.to_owned(),
        revision: "main".to_owned(),
        commit: None,
        files: files.map(|l| l.iter().map(|s| (*s).to_owned()).collect()),
    }
}

pub async fn eventually(what: &str, ok: impl Fn() -> bool) {
    let end = Instant::now() + Duration::from_secs(15);
    while !ok() {
        assert!(Instant::now() < end, "never happened: {what}");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

/// All regular files and directories below a folder, as relative paths.
pub fn tree(dir: &std::path::Path) -> Vec<String> {
    fn walk(base: &std::path::Path, dir: &std::path::Path, out: &mut Vec<String>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for e in entries.flatten() {
            let path = e.path();
            out.push(path.strip_prefix(base).unwrap().display().to_string());
            if e.file_type().unwrap().is_dir() {
                walk(base, &path, out);
            }
        }
    }
    let mut out = Vec::new();
    walk(dir, dir, &mut out);
    out.sort();
    out
}
