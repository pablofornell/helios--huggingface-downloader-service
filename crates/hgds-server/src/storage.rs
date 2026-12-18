//! Access to the download destination, which may be an NFS `hard` mount where
//! any call can hang forever.
//!
//! Rules that everything here follows:
//! - File system calls run on plain OS threads, never on async threads and never
//!   on tokio's blocking pool (dropping a runtime waits for that pool).
//! - Every path below the root is walked one segment at a time from an open
//!   root descriptor, without following symlinks.
//! - Nothing is written unless the marker file `.hgds-root` is present in the
//!   very directory that was opened. The root itself is never created.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::io;
use std::os::fd::{AsFd, OwnedFd};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use rustix::fs::{AtFlags, CWD, Dir, FileType, Mode, OFlags, RenameFlags, ResolveFlags, Stat};
use rustix::io::Errno;
use serde::Serialize;
use tokio::sync::{Semaphore, mpsc, oneshot};
use tokio_util::sync::CancellationToken;

use crate::api::{ApiError, ErrorCode};
use crate::db::RepoKind;

pub const MARKER: &str = ".hgds-root";
pub const TEMP_DIR: &str = ".hgds";
pub const DEFAULT_RESERVE_BYTES: u64 = 5 * 1024 * 1024 * 1024;

const MARKER_TEXT: &[u8] =
    b"HGDS download root. Do not delete: without this file HGDS writes nothing here.\n";
/// Paths with a check in flight at the same time; beyond this new checks fail.
const MAX_LANES: usize = 16;
/// `<name>.part` must stay within the 255 byte limit of a file name.
const MAX_SEGMENT: usize = 250;
const MAX_SEGMENTS: usize = 64;

pub(crate) fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Time and size limits. Tests shorten them.
#[derive(Debug, Clone)]
pub struct Limits {
    /// Longest wait for a storage check.
    pub probe_timeout: Duration,
    /// Time between two checks of the configured storage.
    pub probe_interval: Duration,
    /// A storage call without progress for this long counts as stalled.
    pub write_stall: Duration,
    /// Wait before a job tries an unavailable storage again.
    pub storage_retry: Duration,
    /// During a file, the marker is checked again after this long.
    pub marker_recheck: Duration,
    /// Time between two progress updates.
    pub progress_interval: Duration,
    /// Time between two saves of the progress to the database.
    pub persist_interval: Duration,
    /// Network attempts per file without progress.
    pub attempts: u32,
    pub backoff_base: Duration,
    pub backoff_max: Duration,
    /// Bounds of the wait after a 429.
    pub rate_limit_min: Duration,
    pub rate_limit_max: Duration,
    /// Free space that must remain.
    pub reserve_bytes: u64,
    /// Size of one write.
    pub write_buffer: usize,
    /// Writes waiting for the disk, per file.
    pub queue_depth: usize,
    /// Data is synced after this many bytes, so that the final sync stays short.
    pub sync_every: u64,
    /// Longest time [`crate::queue::Queue::shutdown`] takes.
    pub shutdown: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            probe_timeout: Duration::from_secs(10),
            probe_interval: Duration::from_secs(15),
            write_stall: Duration::from_secs(30),
            storage_retry: Duration::from_secs(15),
            marker_recheck: Duration::from_secs(5),
            progress_interval: Duration::from_millis(500),
            persist_interval: Duration::from_secs(5),
            attempts: 5,
            backoff_base: Duration::from_secs(2),
            backoff_max: Duration::from_secs(60),
            rate_limit_min: Duration::from_secs(1),
            rate_limit_max: Duration::from_secs(600),
            reserve_bytes: DEFAULT_RESERVE_BYTES,
            write_buffer: 1024 * 1024,
            queue_depth: 4,
            sync_every: 256 * 1024 * 1024,
            shutdown: Duration::from_secs(5),
        }
    }
}

/// The kinds of storage calls a test hook can delay or fail.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FsOp {
    OpenRoot,
    Read,
    Write,
    Sync,
    Rename,
    /// Sync of the model folder after a file was moved there.
    SyncDir,
    Remove,
    /// Asks whether a rename can refuse to replace a folder. An error makes the
    /// move work as on a file system without that flag (NFS).
    NoReplace,
}

/// Runs on the storage thread before the call. May block; an error replaces the call.
pub type FsHook = Arc<dyn Fn(FsOp, &str) -> io::Result<()> + Send + Sync>;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum StorageError {
    #[error("{0}")]
    InvalidPath(String),
    #[error("The folder is not below an allowed root.")]
    NotAllowed,
    #[error("The marker file {MARKER} is missing: the storage is not mounted or not initialized.")]
    NotInitialized,
    #[error("{0}")]
    Unavailable(String),
    #[error("The storage does not answer.")]
    Stalled,
    #[error("{0}")]
    NoSpace(String),
    /// A permanent failure, for example missing permissions.
    #[error("{0}")]
    Failed(String),
    #[error("The operation was stopped.")]
    Aborted,
}

impl StorageError {
    fn io(what: &str, e: &io::Error) -> Self {
        let message = format!("{what}: {e}");
        let Some(errno) = e.raw_os_error().map(Errno::from_raw_os_error) else {
            return Self::Failed(message);
        };
        match errno {
            Errno::NOSPC | Errno::DQUOT => Self::NoSpace(message),
            Errno::IO
            | Errno::STALE
            | Errno::NOTCONN
            | Errno::NOENT
            | Errno::NODEV
            | Errno::NXIO
            | Errno::TIMEDOUT
            | Errno::HOSTDOWN
            | Errno::HOSTUNREACH
            | Errno::NETUNREACH
            | Errno::CONNREFUSED
            | Errno::CONNRESET
            | Errno::SHUTDOWN => Self::Unavailable(message),
            Errno::LOOP | Errno::NOTDIR | Errno::ISDIR | Errno::NAMETOOLONG | Errno::INVAL => {
                Self::InvalidPath(message)
            }
            _ => Self::Failed(message),
        }
    }
}

/// Adds the context of a storage call to its error.
pub(crate) trait IoContext<T> {
    fn during(self, what: &str) -> Result<T, StorageError>;
}

impl<T, E: Into<io::Error>> IoContext<T> for Result<T, E> {
    fn during(self, what: &str) -> Result<T, StorageError> {
        self.map_err(|e| StorageError::io(what, &e.into()))
    }
}

impl From<StorageError> for ApiError {
    fn from(e: StorageError) -> Self {
        let code = match e {
            StorageError::InvalidPath(_) => ErrorCode::InvalidPath,
            StorageError::NotAllowed => ErrorCode::PathNotAllowed,
            StorageError::NotInitialized => ErrorCode::NotInitialized,
            StorageError::NoSpace(_) => ErrorCode::InsufficientSpace,
            StorageError::Unavailable(_)
            | StorageError::Stalled
            | StorageError::Failed(_)
            | StorageError::Aborted => ErrorCode::StorageUnavailable,
        };
        Self::new(code, e.to_string())
    }
}

// ---- path rules ----

/// Checks a configured root and drops trailing slashes and `.` segments.
pub fn normalize_root(raw: &str) -> Result<String, StorageError> {
    let bad = |why: &str| Err(StorageError::InvalidPath(format!("The path {why}.")));
    let path = Path::new(raw);
    if !path.is_absolute() {
        return bad("must be absolute");
    }
    if raw.chars().any(char::is_control) {
        return bad("contains a control character");
    }
    if path.components().any(|c| matches!(c, Component::ParentDir)) {
        return bad("contains \"..\"");
    }
    let normalized: PathBuf = path.components().collect();
    match normalized.to_str() {
        Some(s) => Ok(s.to_owned()),
        None => bad("is not valid text"),
    }
}

/// The folders of a repository below the download root: all that is written there
/// goes through this.
pub(crate) fn repo_dirs(kind: RepoKind, id: &str) -> impl Iterator<Item = &str> {
    kind.folder().into_iter().chain(id.split('/'))
}

/// The names that HGDS keeps for itself in a root.
fn is_reserved(name: &str) -> bool {
    name.eq_ignore_ascii_case(TEMP_DIR) || name.eq_ignore_ascii_case(MARKER)
}

/// The folder of a job below its root: `destination` without `root`. Everything a job
/// reads or writes below the root goes through this, so that a job keeps its folder,
/// whatever the settings say now. Fails when `destination` is not below `root`.
pub(crate) fn job_folder<'a>(root: &str, destination: &'a str) -> Result<&'a str, StorageError> {
    let bad = || {
        StorageError::InvalidPath(format!(
            "The folder {destination:?} of the job is not below {root:?}."
        ))
    };
    let folder = destination
        .strip_prefix(root.trim_end_matches('/'))
        .and_then(|rest| rest.strip_prefix('/'))
        .ok_or_else(bad)?;
    check_repo_path(folder).map_err(|_| bad())?;
    if folder.split('/').any(is_reserved) {
        return Err(bad());
    }
    Ok(folder)
}

/// Checks a path from a repository (or the folder of one) that will be created below the root.
/// Backslashes are refused: they are separators on SMB servers.
pub fn check_repo_path(path: &str) -> Result<(), StorageError> {
    let bad = || StorageError::InvalidPath(format!("Unsafe file path {path:?}."));
    if path.contains('\\') || path.chars().any(char::is_control) {
        return Err(bad());
    }
    let mut count = 0;
    for (i, s) in path.split('/').enumerate() {
        count = i + 1;
        let reserved = i == 0 && is_reserved(s);
        if s.is_empty() || s == "." || s == ".." || s.len() > MAX_SEGMENT || reserved {
            return Err(bad());
        }
    }
    if count > MAX_SEGMENTS {
        return Err(bad());
    }
    Ok(())
}

// ---- directory access without symlinks ----

const DIR_FLAGS: OFlags = OFlags::RDONLY
    .union(OFlags::DIRECTORY)
    .union(OFlags::NOFOLLOW)
    .union(OFlags::CLOEXEC);

/// NONBLOCK: a FIFO placed at the path must not block the open. No effect on regular files.
pub(crate) const FILE_FLAGS: OFlags = OFlags::NOFOLLOW
    .union(OFlags::CLOEXEC)
    .union(OFlags::NONBLOCK);

/// Opens the directory `segments` below `base`, one segment at a time, never through
/// a symlink. Missing directories are created (and their parent synced), or give `None`.
pub(crate) fn open_dir<'a>(
    base: impl AsFd,
    segments: impl Iterator<Item = &'a str>,
    create: bool,
) -> io::Result<Option<OwnedFd>> {
    let mut dir = rustix::fs::openat(&base, ".", DIR_FLAGS, Mode::empty())?;
    for name in segments {
        let next = match rustix::fs::openat(&dir, name, DIR_FLAGS, Mode::empty()) {
            Err(Errno::NOENT) if create => {
                match rustix::fs::mkdirat(&dir, name, Mode::from_raw_mode(0o777)) {
                    Ok(()) => rustix::fs::fsync(&dir)?,
                    Err(Errno::EXIST) => {}
                    Err(e) => return Err(e.into()),
                }
                rustix::fs::openat(&dir, name, DIR_FLAGS, Mode::empty())?
            }
            Err(Errno::NOENT) => return Ok(None),
            other => other?,
        };
        dir = next;
    }
    Ok(Some(dir))
}

/// `stat` of `name` in `dir` without following symlinks; `None` if it does not exist.
pub(crate) fn stat_in(dir: impl AsFd, name: &str) -> io::Result<Option<Stat>> {
    match rustix::fs::statat(dir, name, AtFlags::SYMLINK_NOFOLLOW) {
        Ok(s) => Ok(Some(s)),
        Err(Errno::NOENT) => Ok(None),
        Err(e) => Err(e.into()),
    }
}

pub(crate) fn is_regular(stat: &Stat) -> bool {
    FileType::from_raw_mode(stat.st_mode) == FileType::RegularFile
}

/// Splits `a/b/c` into its directories and the file name.
pub(crate) fn split_path(path: &str) -> (impl Iterator<Item = &str>, &str) {
    let (dir, name) = path.rsplit_once('/').unwrap_or(("", path));
    (dir.split('/').filter(|s| !s.is_empty()), name)
}

/// Removes `name` in `dir`, with everything below it, without following symlinks.
fn remove_tree(dir: &OwnedFd, name: &std::ffi::CStr) -> io::Result<()> {
    match rustix::fs::unlinkat(dir, name, AtFlags::empty()) {
        Ok(()) | Err(Errno::NOENT) => return Ok(()),
        Err(Errno::ISDIR | Errno::PERM) => {}
        Err(e) => return Err(e.into()),
    }
    let sub = rustix::fs::openat(dir, name, DIR_FLAGS, Mode::empty())?;
    // Collected first: removing entries while reading a directory can skip some.
    let mut names = Vec::new();
    for entry in Dir::read_from(&sub)? {
        let entry = entry?;
        if entry.file_name() != c"." && entry.file_name() != c".." {
            names.push(entry.file_name().to_owned());
        }
    }
    for n in &names {
        remove_tree(&sub, n)?;
    }
    rustix::fs::unlinkat(dir, name, AtFlags::REMOVEDIR)?;
    Ok(())
}

/// An open, allowed root directory.
pub(crate) struct RootDir {
    pub(crate) fd: OwnedFd,
    id: (u64, u64),
    /// The path without symlinks.
    real: PathBuf,
    /// Not later than the check of the marker.
    pub(crate) checked: Instant,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Space {
    pub free_bytes: u64,
    pub total_bytes: u64,
}

impl RootDir {
    fn has_marker(&self) -> Result<bool, StorageError> {
        Ok(stat_in(&self.fd, MARKER)
            .during("Cannot read the marker file")?
            .is_some_and(|s| is_regular(&s)))
    }

    pub(crate) fn space(&self) -> Result<Space, StorageError> {
        let v = rustix::fs::fstatvfs(&self.fd).during("Cannot read the free space")?;
        Ok(Space {
            free_bytes: v.f_bavail.saturating_mul(v.f_frsize),
            total_bytes: v.f_blocks.saturating_mul(v.f_frsize),
        })
    }
}

// ---- storage handle ----

/// Answer of `POST /api/storage/test` and `/initialize`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct StorageTest {
    pub path: String,
    pub exists: bool,
    pub writable: bool,
    pub initialized: bool,
    pub filesystem: Option<String>,
    pub is_network: bool,
    pub free_bytes: Option<u64>,
    pub total_bytes: Option<u64>,
    pub message: Option<String>,
}

struct Writer {
    job_id: String,
    root: String,
    ctl: Arc<DiskCtl>,
}

struct Inner {
    allowed_roots: Vec<PathBuf>,
    limits: Limits,
    hook: Option<FsHook>,
    lanes: Mutex<HashMap<String, Arc<Semaphore>>>,
    writers: Mutex<HashMap<u64, Writer>>,
    next_writer: AtomicU64,
}

/// Cheap to clone; clones share the bookkeeping of running storage calls.
#[derive(Clone)]
pub struct Storage {
    inner: Arc<Inner>,
}

impl Storage {
    pub fn new(allowed_roots: Vec<PathBuf>, limits: Limits, hook: Option<FsHook>) -> Self {
        Self {
            inner: Arc::new(Inner {
                allowed_roots,
                limits,
                hook,
                lanes: Mutex::default(),
                writers: Mutex::default(),
                next_writer: AtomicU64::new(0),
            }),
        }
    }

    pub fn limits(&self) -> &Limits {
        &self.inner.limits
    }

    pub(crate) fn hook(&self, op: FsOp, path: &str) -> io::Result<()> {
        self.inner.hook.as_ref().map_or(Ok(()), |h| h(op, path))
    }

    // ---- blocking parts: call only on a storage thread ----

    /// Opens a root after checking that its real path is below an allowed root.
    fn open_unmarked(&self, root: &str) -> Result<RootDir, StorageError> {
        let checked = Instant::now();
        self.hook(FsOp::OpenRoot, root)
            .during("Cannot open the folder")?;
        let real = match std::fs::canonicalize(root) {
            // Says nothing about which folders exist elsewhere.
            Err(_) if !self.lexically_allowed(root) => return Err(StorageError::NotAllowed),
            other => other.during("Cannot open the folder")?,
        };
        // The roots that match by name come first, so that an allowed root which
        // hangs does not block the others.
        let (mut roots, others): (Vec<_>, Vec<_>) = self
            .inner
            .allowed_roots
            .iter()
            .partition(|a| Path::new(root).starts_with(a));
        roots.extend(others);
        let mut allowed = false;
        for a in roots {
            match std::fs::canonicalize(a) {
                Ok(a) => allowed = real.starts_with(a),
                // The root's own allowed folder failed: wait, do not refuse.
                Err(e) if Path::new(root).starts_with(a) => {
                    return Err(e).during("Cannot open the allowed folder");
                }
                Err(_) => {}
            }
            if allowed {
                break;
            }
        }
        if !allowed {
            return Err(StorageError::NotAllowed);
        }
        // `real` has no symlinks; one that appears now makes the open fail.
        let fd = rustix::fs::openat2(
            CWD,
            &real,
            DIR_FLAGS,
            Mode::empty(),
            ResolveFlags::NO_SYMLINKS,
        )
        .during("Cannot open the folder")?;
        let stat = rustix::fs::fstat(&fd).during("Cannot open the folder")?;
        Ok(RootDir {
            fd,
            id: (stat.st_dev, stat.st_ino),
            real,
            checked,
        })
    }

    /// Opens an initialized root.
    pub(crate) fn open_root(&self, root: &str) -> Result<RootDir, StorageError> {
        let dir = self.open_unmarked(root)?;
        if dir.has_marker()? {
            Ok(dir)
        } else {
            Err(StorageError::NotInitialized)
        }
    }

    /// Opens the root again after a call that may have taken long: the marker must
    /// still be there, in the same directory.
    pub(crate) fn reopen_root(
        &self,
        path: &str,
        before: &RootDir,
    ) -> Result<RootDir, StorageError> {
        let now = self.open_root(path)?;
        if now.id != before.id {
            return Err(StorageError::Unavailable(
                "The storage was mounted again.".to_owned(),
            ));
        }
        Ok(now)
    }

    /// Before each step that writes outside a job: not when the caller gave up while
    /// the storage was hanging, and not while another call on it hangs.
    fn may_write(&self, root: &str, abandoned: &AtomicBool) -> Result<(), StorageError> {
        if abandoned.load(Ordering::Relaxed) {
            return Err(StorageError::Aborted);
        }
        if self.stalled(root) {
            return Err(StorageError::Stalled);
        }
        Ok(())
    }

    fn lexically_allowed(&self, root: &str) -> bool {
        self.inner
            .allowed_roots
            .iter()
            .any(|a| Path::new(root).starts_with(a))
    }

    fn test_blocking(
        &self,
        path: &str,
        abandoned: &AtomicBool,
    ) -> Result<StorageTest, StorageError> {
        let mut t = StorageTest {
            path: path.to_owned(),
            exists: false,
            writable: false,
            initialized: false,
            filesystem: None,
            is_network: false,
            free_bytes: None,
            total_bytes: None,
            message: None,
        };
        let root = match self.open_unmarked(path) {
            Ok(r) => r,
            Err(e @ StorageError::Unavailable(_)) => {
                t.message = Some(e.to_string());
                return Ok(t);
            }
            Err(e) => return Err(e),
        };
        t.exists = true;
        match self.describe(&root, &mut t, abandoned) {
            Ok(()) => t.writable = true,
            Err(e) => t.message = Some(e.to_string()),
        }
        Ok(t)
    }

    fn describe(
        &self,
        root: &RootDir,
        t: &mut StorageTest,
        abandoned: &AtomicBool,
    ) -> Result<(), StorageError> {
        t.initialized = root.has_marker()?;
        let fs = rustix::fs::fstatfs(&root.fd).during("Cannot read the file system type")?;
        let (name, network) = filesystem_name(fs.f_type as u32);
        t.filesystem = name.map(str::to_owned);
        t.is_network = network;
        let space = root.space()?;
        t.free_bytes = Some(space.free_bytes);
        t.total_bytes = Some(space.total_bytes);
        self.write_test(root, &t.path, abandoned)
    }

    /// Creates, writes, syncs, renames and removes a file with a unique name.
    fn write_test(
        &self,
        root: &RootDir,
        path: &str,
        abandoned: &AtomicBool,
    ) -> Result<(), StorageError> {
        const WHAT: &str = "The write test failed";
        let first = format!(".hgds-test-{}", uuid::Uuid::new_v4());
        let second = format!("{first}-renamed");
        self.may_write(path, abandoned)?;
        self.hook(FsOp::Write, &first).during(WHAT)?;
        self.may_write(path, abandoned)?;
        let file = create_new(root, &first).during(WHAT)?;
        let result = (|| {
            self.may_write(path, abandoned)?;
            io::Write::write_all(&mut &file, b"HGDS write test\n").during(WHAT)?;
            self.may_write(path, abandoned)?;
            self.hook(FsOp::Sync, &first).during(WHAT)?;
            file.sync_all().during(WHAT)?;
            self.may_write(path, abandoned)?;
            self.hook(FsOp::Rename, &first).during(WHAT)?;
            rustix::fs::renameat(&root.fd, &first, &root.fd, &second).during(WHAT)?;
            rustix::fs::unlinkat(&root.fd, &second, AtFlags::empty()).during(WHAT)
        })();
        if result.is_err() {
            // Our own file goes away in any case. Both names: a rename that failed
            // may have happened on the server.
            for name in [&first, &second] {
                let _ = rustix::fs::unlinkat(&root.fd, name, AtFlags::empty());
            }
        }
        result
    }

    fn initialize_blocking(
        &self,
        path: &str,
        abandoned: &AtomicBool,
    ) -> Result<StorageTest, StorageError> {
        let root = match self.open_unmarked(path) {
            Err(StorageError::Unavailable(m)) => return Err(StorageError::InvalidPath(m)),
            other => other?,
        };
        if !root.has_marker()? {
            const WHAT: &str = "Cannot create the marker file";
            self.may_write(path, abandoned)?;
            self.hook(FsOp::Write, MARKER).during(WHAT)?;
            self.may_write(path, abandoned)?;
            (|| {
                let file = match create_new(&root, MARKER) {
                    Err(e) if e.kind() == io::ErrorKind::AlreadyExists => return Ok(()),
                    other => other?,
                };
                io::Write::write_all(&mut &file, MARKER_TEXT)?;
                file.sync_all()?;
                Ok::<_, io::Error>(rustix::fs::fsync(&root.fd)?)
            })()
            .during(WHAT)?;
        }
        self.test_blocking(path, abandoned)
    }

    // ---- bounded checks ----

    /// Runs `f` on its own thread, at most one per `key`, and waits for
    /// `probe_timeout` at most. A hung call keeps its lane occupied, so that
    /// later checks of the same path wait instead of adding threads.
    async fn bounded<T: Send + 'static>(
        &self,
        key: String,
        f: impl FnOnce(&Self, &AtomicBool) -> Result<T, StorageError> + Send + 'static,
    ) -> Result<T, StorageError> {
        let lane = {
            let mut lanes = lock(&self.inner.lanes);
            lanes.retain(|_, s| s.available_permits() == 0 || Arc::strong_count(s) > 1);
            if lanes.len() >= MAX_LANES && !lanes.contains_key(&key) {
                return Err(StorageError::Stalled);
            }
            Arc::clone(
                lanes
                    .entry(key)
                    .or_insert_with(|| Arc::new(Semaphore::new(1))),
            )
        };

        /// Tells the thread that nobody waits for the result any more.
        struct Abandon(Arc<AtomicBool>);
        impl Drop for Abandon {
            fn drop(&mut self) {
                self.0.store(true, Ordering::Relaxed);
            }
        }
        let abandon = Abandon(Arc::default());
        let abandoned = Arc::clone(&abandon.0);
        let storage = self.clone();
        let work = async move {
            let permit = lane
                .acquire_owned()
                .await
                .map_err(|_| StorageError::Stalled)?;
            let (tx, rx) = oneshot::channel();
            spawn_thread("hgds-probe", move || {
                let result = f(&storage, &abandoned);
                drop(permit);
                let _ = tx.send(result);
            })?;
            rx.await.map_err(|_| thread_gone())?
        };
        let result = tokio::time::timeout(self.limits().probe_timeout, work).await;
        drop(abandon);
        result.unwrap_or(Err(StorageError::Stalled))
    }

    /// Checks that an initialized root is there. Reads only.
    pub async fn probe(&self, root: &str) -> Result<Space, StorageError> {
        let path = root.to_owned();
        self.bounded(root.to_owned(), move |s, _| s.open_root(&path)?.space())
            .await
    }

    /// Validates a path for the settings: normalized, allowed and initialized.
    /// Returns the normalized path.
    pub async fn check_root(&self, raw: &str) -> Result<String, StorageError> {
        let root = normalize_root(raw)?;
        self.probe(&root).await?;
        Ok(root)
    }

    /// The path of an allowed folder without symlinks. Needs no marker.
    pub async fn real_path(&self, root: &str) -> Result<PathBuf, StorageError> {
        let path = root.to_owned();
        self.bounded(root.to_owned(), move |s, _| {
            Ok(s.open_unmarked(&path)?.real)
        })
        .await
    }

    /// Looks at a folder and runs a write test in it.
    pub async fn test(&self, raw: &str) -> Result<StorageTest, StorageError> {
        let path = normalize_root(raw)?;
        self.bounded(path.clone(), move |s, gone| s.test_blocking(&path, gone))
            .await
    }

    /// Creates the marker file in an existing folder.
    pub async fn initialize(&self, raw: &str) -> Result<StorageTest, StorageError> {
        let path = normalize_root(raw)?;
        self.bounded(path.clone(), move |s, gone| {
            s.initialize_blocking(&path, gone)
        })
        .await
    }

    /// Removes `<root>/.hgds/<job_id>`. A missing folder counts as removed.
    pub(crate) async fn remove_job_dir(
        &self,
        root: &str,
        job_id: &str,
    ) -> Result<(), StorageError> {
        let (root, job_id) = (root.to_owned(), job_id.to_owned());
        self.bounded(format!("cleanup\0{root}"), move |s, gone| {
            check_repo_path(&job_id)?;
            let name = std::ffi::CString::new(job_id.as_str())
                .map_err(|_| StorageError::InvalidPath("Invalid job id.".to_owned()))?;
            if job_id.contains('/') {
                return Err(StorageError::InvalidPath("Invalid job id.".to_owned()));
            }
            let dir = s.open_root(&root)?;
            let Some(temp) = open_dir(&dir.fd, [TEMP_DIR].into_iter(), false)
                .during("Cannot open the temporary folder")?
            else {
                return Ok(());
            };
            if gone.load(Ordering::Relaxed) {
                return Err(StorageError::Aborted);
            }
            s.hook(FsOp::Remove, &job_id)
                .and_then(|()| remove_tree(&temp, &name))
                .during("Cannot remove the temporary folder")
        })
        .await
    }

    /// Moves the folder `from` below the root `from_root` to `to` below `to_root`, with
    /// one rename. Both roots must have their marker. `to` must not exist yet, unless
    /// `from` is gone: then an earlier move (or the user) did it, and that counts.
    pub(crate) async fn move_folder(
        &self,
        from_root: &str,
        from: &str,
        to_root: &str,
        to: &str,
    ) -> Result<Moved, StorageError> {
        let paths = [from_root, from, to_root, to].map(str::to_owned);
        self.bounded(format!("move\0{from_root}"), move |s, gone| {
            let [from_root, from, to_root, to] = &paths;
            s.move_blocking((from_root, from), (to_root, to), gone)
        })
        .await
    }

    fn move_blocking(
        &self,
        (from_root, from): (&str, &str),
        (to_root, to): (&str, &str),
        abandoned: &AtomicBool,
    ) -> Result<Moved, StorageError> {
        const WHAT: &str = "Cannot move the folder";
        check_repo_path(from)?;
        check_repo_path(to)?;
        let source_root = self.open_root(from_root)?;
        let target_root = self.open_root(to_root)?;
        let (from_dirs, from_name) = split_path(from);
        let (_, to_name) = split_path(to);
        let source_dir = open_dir(&source_root.fd, from_dirs, false).during(WHAT)?;
        let source = match &source_dir {
            Some(dir) => stat_in(dir, from_name).during(WHAT)?,
            None => None,
        };
        let target_dir = open_dir(&target_root.fd, split_path(to).0, false).during(WHAT)?;
        let target = match &target_dir {
            Some(dir) => stat_in(dir, to_name).during(WHAT)?,
            None => None,
        };
        let not_a_folder = |path: &str| {
            StorageError::InvalidPath(format!("{path:?} is not a folder (or it is a link)."))
        };
        let (source_dir, source) = match (source_dir.zip(source), target) {
            (Some(_), Some(_)) => return Err(exists(to, to_root)),
            (None, Some(t)) if is_dir(&t) => return Ok(Moved::AlreadyThere),
            (None, Some(_)) => return Err(not_a_folder(to)),
            (None, None) => return Ok(Moved::Nothing),
            (Some(found), None) => found,
        };
        if !is_dir(&source) {
            return Err(not_a_folder(from));
        }
        // A rename into itself fails with the same error as a missing flag: never try it.
        if target_root
            .real
            .join(to)
            .starts_with(source_root.real.join(from))
        {
            return Err(StorageError::InvalidPath(format!(
                "The dataset folder is inside the folder {from:?} of {from_root:?}."
            )));
        }
        if source_root.id.0 != target_root.id.0 {
            return Err(different_file_systems());
        }

        self.may_write(from_root, abandoned)?;
        self.may_write(to_root, abandoned)?;
        // Made here, so it goes away again when the move fails.
        let made = target_dir.is_none();
        let renamed = (|| {
            let target_dir = open_dir(&target_root.fd, split_path(to).0, true)
                .during(WHAT)?
                .ok_or_else(|| StorageError::Unavailable("The new folder is gone.".to_owned()))?;
            // A test hook fails or hangs here as the rename itself would.
            let hooked = self.hook(FsOp::Rename, from);
            let flag = self.hook(FsOp::NoReplace, to).is_ok();
            // The last look before the rename: the caller may have given up while it hung.
            self.may_write(from_root, abandoned)?;
            self.may_write(to_root, abandoned)?;
            let renamed = hooked
                .map_err(|e| Errno::from_io_error(&e).unwrap_or(Errno::IO))
                .and_then(|()| rename_new(&source_dir, from_name, &target_dir, to_name, flag));
            match renamed {
                Ok(()) => Ok(target_dir),
                Err(Errno::XDEV) => Err(different_file_systems()),
                Err(Errno::EXIST | Errno::NOTEMPTY) => Err(exists(to, to_root)),
                Err(e) => Err(e).during(WHAT),
            }
        })();
        let target_dir = match renamed {
            Ok(dir) => dir,
            Err(e) => {
                if made {
                    remove_empty_dirs(&target_root, to);
                }
                return Err(e);
            }
        };
        // Until both are synced the rename may still be lost. An error here leaves the
        // database as it is: the next move finds the folder in its new place.
        rustix::fs::fsync(&target_dir).during(WHAT)?;
        rustix::fs::fsync(&source_dir).during(WHAT)?;
        // The folders that held only this one, such as `datasets`. A job that is about
        // to create its folder in one of them at this moment fails to, and tries again
        // like after any storage error.
        remove_empty_dirs(&source_root, from);
        Ok(Moved::Renamed)
    }

    // ---- files of a finished job ----

    /// Runs `f` on a storage thread of the job. It may take long, as long as it makes
    /// progress (see [`DiskCtl::check`]). A call that hangs ends the wait, not the call:
    /// until it returns, its thread counts as busy, so that no job starts on this root.
    pub(crate) async fn run_long<T: Send + 'static>(
        &self,
        job_id: &str,
        root: &str,
        stop: &CancellationToken,
        f: impl FnOnce(&Self, &DiskCtl) -> Result<T, StorageError> + Send + 'static,
    ) -> Result<T, StorageError> {
        let disk = self.open_disk(job_id, root, stop, ())?;
        let storage = self.clone();
        let work = disk.run(move |(), ctl| f(&storage, ctl));
        tokio::pin!(work);
        let every = (self.limits().write_stall / 10).max(Duration::from_millis(10));
        loop {
            tokio::select! {
                result = &mut work => return result,
                () = tokio::time::sleep(every) => {
                    if self.stalled(root) {
                        return Err(StorageError::Stalled);
                    }
                }
            }
        }
    }

    /// Removes `files` (paths below `folder`, sorted), then the folders that are empty
    /// after that, up to the root. Other files stay, and so do those that `needed` lists
    /// for this folder. Its keys are full paths: another path can be the same folder
    /// (a link, or a second mount). What is already gone is fine, so a
    /// removal that stopped in the middle can run again. Call on a storage thread.
    pub(crate) fn remove_files(
        &self,
        ctl: &DiskCtl,
        root: &str,
        folder: &str,
        files: &[String],
        needed: &HashMap<String, HashSet<String>>,
    ) -> Result<Removed, StorageError> {
        const WHAT: &str = "Cannot delete the files";
        let root = self.open_root(root)?;
        let mut removed = Removed::default();
        let here = match open_dir(&root.fd, folder.split('/'), false).during(WHAT)? {
            None => return Ok(removed),
            Some(dir) => rustix::fs::fstat(&dir).during(WHAT)?,
        };
        let mut keep = Vec::new();
        for (other, files) in needed {
            ctl.check()?;
            match rustix::fs::stat(other) {
                Ok(s) if (s.st_dev, s.st_ino) == (here.st_dev, here.st_ino) => keep.push(files),
                Ok(_) | Err(Errno::NOENT | Errno::NOTDIR) => {}
                // It may be this folder: do not guess.
                Err(e) => return Err(e).during("Cannot look at the folder of another download"),
            }
        }
        // Every folder that may be empty afterwards.
        let mut dirs = BTreeSet::new();
        let mut open: Option<(String, Option<OwnedFd>)> = None;
        for path in files {
            ctl.check()?;
            check_repo_path(path)?;
            if keep.iter().any(|files| files.contains(path)) {
                removed.kept += 1;
                continue;
            }
            let full = format!("{folder}/{path}");
            let (dir, name) = full.rsplit_once('/').unwrap_or(("", &full));
            if open.as_ref().is_none_or(|(d, _)| d != dir) {
                if let Some((_, Some(fd))) = &open {
                    rustix::fs::fsync(fd).during(WHAT)?;
                }
                let fd = open_dir(&root.fd, dir.split('/'), false).during(WHAT)?;
                open = Some((dir.to_owned(), fd));
                let parents = dir.match_indices('/').map(|(i, _)| &dir[..i]);
                dirs.extend(parents.chain([dir]).map(str::to_owned));
            }
            let Some((_, Some(fd))) = &open else {
                continue;
            };
            let Some(stat) = stat_in(fd, name).during(WHAT)? else {
                continue;
            };
            if is_dir(&stat) {
                continue; // not ours
            }
            self.hook(FsOp::Remove, path).during(WHAT)?;
            // The call above may have hung until nobody waited any more.
            ctl.check()?;
            match rustix::fs::unlinkat(fd, name, AtFlags::empty()) {
                Ok(()) => {
                    removed.files += 1;
                    if is_regular(&stat) {
                        removed.bytes += u64::try_from(stat.st_size).unwrap_or(0);
                    }
                }
                Err(Errno::NOENT) => {}
                Err(e) => return Err(e).during(WHAT),
            }
        }
        // The entry of the job goes next: a power cut must not bring the files back.
        if let Some((_, Some(fd))) = &open {
            rustix::fs::fsync(fd).during(WHAT)?;
        }
        // A folder sorts before what is in it. One that is not empty stays.
        for dir in dirs.iter().rev() {
            ctl.check()?;
            let (parents, name) = split_path(dir);
            if let Ok(Some(parent)) = open_dir(&root.fd, parents, false) {
                let _ = rustix::fs::unlinkat(&parent, name, AtFlags::REMOVEDIR);
            }
        }
        Ok(removed)
    }

    // ---- writers ----

    /// Starts a storage thread for a job. `state` lives and dies on that thread,
    /// so that closing its files cannot block anything else. `stop` (the job's pause,
    /// cancel or shutdown) ends long calls at once, without waiting for the engine.
    pub(crate) fn open_disk<S: Send + 'static>(
        &self,
        job_id: &str,
        root: &str,
        stop: &CancellationToken,
        state: S,
    ) -> Result<Disk<S>, StorageError> {
        let (tx, mut rx) = mpsc::channel::<Task<S>>(self.limits().queue_depth.max(1));
        let ctl = Arc::new(DiskCtl::new(stop.clone()));
        let guard = WriterGuard::register(self.clone(), job_id, root, Arc::clone(&ctl));
        let thread_ctl = Arc::clone(&ctl);
        let root = root.to_owned();
        spawn_thread("hgds-disk", move || {
            // Declared before `state`: dropped after it.
            let guard = guard;
            let mut state = state;
            while let Some(task) = rx.blocking_recv() {
                // Another call hangs: do not add one more.
                while !thread_ctl.aborted() && guard.storage.stalled_except(&root, guard.id) {
                    std::thread::sleep(Duration::from_millis(20));
                }
                if thread_ctl.aborted() {
                    break;
                }
                thread_ctl.touch();
                task(&mut state, &thread_ctl);
                thread_ctl.idle();
            }
            thread_ctl.touch();
            drop(state);
        })?;
        Ok(Disk { tx, ctl })
    }

    fn stalled_except(&self, root: &str, except: u64) -> bool {
        let limit = self.limits().write_stall;
        lock(&self.inner.writers)
            .iter()
            .any(|(id, w)| *id != except && w.root == root && w.ctl.busy_for() > limit)
    }

    /// A storage call on this root makes no progress.
    pub fn stalled(&self, root: &str) -> bool {
        self.stalled_except(root, u64::MAX)
    }

    pub(crate) fn root_busy(&self, root: &str) -> bool {
        lock(&self.inner.writers).values().any(|w| w.root == root)
    }

    pub(crate) fn job_busy(&self, job_id: &str) -> bool {
        lock(&self.inner.writers)
            .values()
            .any(|w| w.job_id == job_id)
    }
}

/// What [`Storage::remove_files`] did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Removed {
    pub files: usize,
    pub bytes: u64,
    /// Files that stay because another job needs them.
    pub kept: usize,
}

/// What [`Storage::move_folder`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Moved {
    Renamed,
    /// The folder was already in its new place.
    AlreadyThere,
    /// Neither folder is there: the jobs never placed a file.
    Nothing,
}

fn exists(to: &str, to_root: &str) -> StorageError {
    StorageError::Failed(format!("The folder {to:?} already exists in {to_root:?}."))
}

fn is_dir(stat: &Stat) -> bool {
    FileType::from_raw_mode(stat.st_mode) == FileType::Directory
}

fn different_file_systems() -> StorageError {
    StorageError::Failed("The folders are on different file systems. Move it by hand.".to_owned())
}

/// Renames without replacing what is at the new name. Without `flag`, or where the
/// flag is not supported (NFS), it looks first, which leaves a short race with an
/// empty folder. The caller makes sure that `new` is not inside `old`: then `INVAL`
/// can only mean the flag.
fn rename_new(
    old_dir: &OwnedFd,
    old: &str,
    new_dir: &OwnedFd,
    new: &str,
    flag: bool,
) -> Result<(), Errno> {
    if flag {
        match rustix::fs::renameat_with(old_dir, old, new_dir, new, RenameFlags::NOREPLACE) {
            Err(Errno::INVAL | Errno::NOSYS | Errno::OPNOTSUPP) => {}
            other => return other,
        }
    }
    match rustix::fs::statat(new_dir, new, AtFlags::SYMLINK_NOFOLLOW) {
        Ok(_) => Err(Errno::EXIST),
        Err(Errno::NOENT) => rustix::fs::renameat(old_dir, old, new_dir, new),
        Err(e) => Err(e),
    }
}

/// Removes the parent folders of `path` below the root that are empty, deepest
/// first. Stops at the first that is not empty. Errors are ignored.
fn remove_empty_dirs(root: &RootDir, path: &str) {
    let dirs: Vec<&str> = split_path(path).0.collect();
    for end in (1..=dirs.len()).rev() {
        let Ok(Some(parent)) = open_dir(&root.fd, dirs[..end - 1].iter().copied(), false) else {
            return;
        };
        if rustix::fs::unlinkat(&parent, dirs[end - 1], AtFlags::REMOVEDIR).is_err() {
            return;
        }
        let _ = rustix::fs::fsync(&parent);
    }
}

fn create_new(root: &RootDir, name: &str) -> io::Result<std::fs::File> {
    let flags = FILE_FLAGS | OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL;
    let fd = rustix::fs::openat(&root.fd, name, flags, Mode::from_raw_mode(0o666))?;
    Ok(fd.into())
}

fn spawn_thread(name: &str, f: impl FnOnce() + Send + 'static) -> Result<(), StorageError> {
    std::thread::Builder::new()
        .name(name.to_owned())
        .spawn(f)
        .map(drop)
        .map_err(|e| StorageError::Failed(format!("Cannot start a storage thread: {e}")))
}

fn thread_gone() -> StorageError {
    StorageError::Failed("A storage thread ended unexpectedly.".to_owned())
}

fn filesystem_name(magic: u32) -> (Option<&'static str>, bool) {
    match magic {
        0x6969 => (Some("nfs"), true),
        0xFF53_4D42 => (Some("cifs"), true),
        0xFE53_4D42 => (Some("smb"), true),
        0x00C3_6400 => (Some("ceph"), true),
        0x0102_1997 => (Some("9p"), true),
        0xEF53 => (Some("ext4"), false),
        0x5846_5342 => (Some("xfs"), false),
        0x9123_683E => (Some("btrfs"), false),
        0x2FC1_2FC1 => (Some("zfs"), false),
        0xF2F5_2010 => (Some("f2fs"), false),
        0x0102_1994 => (Some("tmpfs"), false),
        0x794C_7630 => (Some("overlay"), false),
        0x6573_5546 => (Some("fuse"), false),
        0x2011_BAB0 => (Some("exfat"), false),
        0x4D44 => (Some("vfat"), false),
        0x0187 => (Some("autofs"), false),
        _ => (None, false),
    }
}

// ---- storage threads ----

type Task<S> = Box<dyn FnOnce(&mut S, &DiskCtl) + Send>;

/// Shared between a storage thread and the rest of the server.
pub(crate) struct DiskCtl {
    start: Instant,
    /// Milliseconds since `start` of the last progress, plus 1; 0 when idle.
    busy: AtomicU64,
    abort: AtomicBool,
    /// The job no longer wants the work. Set by the user's action itself: the engine,
    /// which drops the [`Disk`], may come much later (slow database, busy runtime),
    /// and a call that ends in between must not place a file after a cancel.
    stop: CancellationToken,
    failed: AtomicBool,
}

impl DiskCtl {
    fn new(stop: CancellationToken) -> Self {
        Self {
            start: Instant::now(),
            busy: AtomicU64::new(0),
            abort: AtomicBool::new(false),
            stop,
            failed: AtomicBool::new(false),
        }
    }

    fn now(&self) -> u64 {
        self.start.elapsed().as_millis() as u64
    }

    fn touch(&self) {
        self.busy.store(self.now() + 1, Ordering::Relaxed);
    }

    fn idle(&self) {
        self.busy.store(0, Ordering::Relaxed);
    }

    fn busy_for(&self) -> Duration {
        match self.busy.load(Ordering::Relaxed) {
            0 => Duration::ZERO,
            since => Duration::from_millis((self.now() + 1).saturating_sub(since)),
        }
    }

    fn aborted(&self) -> bool {
        self.abort.load(Ordering::Relaxed) || self.stop.is_cancelled()
    }

    /// Records progress and ends a long operation that nobody wants any more.
    pub(crate) fn check(&self) -> Result<(), StorageError> {
        self.touch();
        if self.aborted() {
            Err(StorageError::Aborted)
        } else {
            Ok(())
        }
    }

    pub(crate) fn set_failed(&self) {
        self.failed.store(true, Ordering::Relaxed);
    }
}

/// Counts a storage thread as running until it really ends.
struct WriterGuard {
    storage: Storage,
    id: u64,
}

impl WriterGuard {
    fn register(storage: Storage, job_id: &str, root: &str, ctl: Arc<DiskCtl>) -> Self {
        let id = storage.inner.next_writer.fetch_add(1, Ordering::Relaxed);
        let writer = Writer {
            job_id: job_id.to_owned(),
            root: root.to_owned(),
            ctl,
        };
        lock(&storage.inner.writers).insert(id, writer);
        Self { storage, id }
    }
}

impl Drop for WriterGuard {
    fn drop(&mut self) {
        lock(&self.storage.inner.writers).remove(&self.id);
    }
}

/// Handle of a storage thread. Dropping it stops the thread after the call it is in.
pub(crate) struct Disk<S> {
    tx: mpsc::Sender<Task<S>>,
    ctl: Arc<DiskCtl>,
}

impl<S> Drop for Disk<S> {
    fn drop(&mut self) {
        self.ctl.abort.store(true, Ordering::Relaxed);
    }
}

impl<S: Send + 'static> Disk<S> {
    /// Runs `f` on the thread and returns its result. Cancel-safe: when the
    /// future is dropped, `f` still ends on its thread.
    pub(crate) async fn run<T: Send + 'static>(
        &self,
        f: impl FnOnce(&mut S, &DiskCtl) -> Result<T, StorageError> + Send + 'static,
    ) -> Result<T, StorageError> {
        let (tx, rx) = oneshot::channel();
        self.submit(move |s, c| {
            let _ = tx.send(f(s, c));
        })
        .await?;
        rx.await.map_err(|_| thread_gone())?
    }

    /// Queues `f` and returns as soon as there is room for it.
    pub(crate) async fn submit(
        &self,
        f: impl FnOnce(&mut S, &DiskCtl) + Send + 'static,
    ) -> Result<(), StorageError> {
        self.tx.send(Box::new(f)).await.map_err(|_| thread_gone())
    }

    /// A submitted task reported an error with [`DiskCtl::set_failed`].
    pub(crate) fn failed(&self) -> bool {
        self.ctl.failed.load(Ordering::Relaxed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roots_are_normalized() {
        assert_eq!(normalize_root("/mnt/models").unwrap(), "/mnt/models");
        assert_eq!(normalize_root("/mnt//models/./").unwrap(), "/mnt/models");
        for bad in [
            "",
            "models",
            "./x",
            "/mnt/../etc",
            "/mnt/..",
            "/a\0b",
            "/a\nb",
        ] {
            assert!(normalize_root(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn repo_folders() {
        let dirs = |kind, id| repo_dirs(kind, id).collect::<Vec<_>>().join("/");
        assert_eq!(dirs(RepoKind::Model, "org/name"), "org/name");
        assert_eq!(dirs(RepoKind::Model, "gpt2"), "gpt2");
        assert_eq!(dirs(RepoKind::Dataset, "org/name"), "datasets/org/name");
        assert_eq!(dirs(RepoKind::Dataset, "squad"), "datasets/squad");
    }

    #[test]
    fn job_folders() {
        for (root, destination, folder) in [
            ("/mnt/m", "/mnt/m/org/name", "org/name"),
            ("/mnt/m", "/mnt/m/datasets/org/name", "datasets/org/name"),
            ("/mnt/m", "/mnt/m/datasets/squad", "datasets/squad"),
            ("/mnt/d", "/mnt/d/squad", "squad"),
            ("/", "/org/name", "org/name"),
        ] {
            assert_eq!(job_folder(root, destination).unwrap(), folder);
        }
        for (root, destination) in [
            ("/mnt/m", "/mnt/m"),
            ("/mnt/m", "/mnt/m/"),
            ("/mnt/m", "/mnt/mx/org"),
            ("/mnt/m", "/mnt/other/org/name"),
            ("/mnt/m", "/mnt/m/../x"),
            ("/mnt/m", "/mnt/m/org/../../x"),
            ("/mnt/m", "/mnt/m/./org"),
            ("/mnt/m", "/mnt/m//org"),
            ("/mnt/m", "/mnt/m/.hgds/x"),
            ("/mnt/m", "/mnt/m/org/.HGDS"),
            ("/mnt/m", "/mnt/m/org/.hgds-root"),
            ("/mnt/m", "/mnt/m/a\\b"),
            ("/mnt/m", ""),
        ] {
            assert!(
                matches!(
                    job_folder(root, destination),
                    Err(StorageError::InvalidPath(_))
                ),
                "{destination:?}"
            );
        }
    }

    #[test]
    fn repo_paths() {
        for ok in [
            "a",
            "a/b/c.bin",
            ".gitattributes",
            "sub/.hgds",
            "a..b",
            ".hgdsx",
            "é",
        ] {
            assert!(check_repo_path(ok).is_ok(), "{ok:?}");
        }
        for bad in [
            "",
            "/",
            "/a",
            "a/",
            "a//b",
            ".",
            "..",
            "./a",
            "a/..",
            "a/../b",
            "a/./b",
            "a\0b",
            "a\\b",
            "..\\a",
            "a\nb",
            ".hgds",
            ".hgds/x",
            ".hgds-root",
            ".HGDS/x",
            ".Hgds-Root",
            &"x".repeat(251),
            &"a/".repeat(64),
        ] {
            assert!(check_repo_path(bad).is_err(), "{bad:?}");
        }
        let deep = format!("{}z", "a/".repeat(64));
        assert!(check_repo_path(&deep).is_err());
    }

    #[test]
    fn error_classes() {
        let class = |e: Errno| StorageError::io("x", &e.into());
        for e in [Errno::NOSPC, Errno::DQUOT] {
            assert!(matches!(class(e), StorageError::NoSpace(_)));
        }
        for e in [Errno::IO, Errno::STALE, Errno::NOTCONN] {
            assert!(matches!(class(e), StorageError::Unavailable(_)));
        }
        for e in [Errno::LOOP, Errno::NOTDIR, Errno::ISDIR] {
            assert!(matches!(class(e), StorageError::InvalidPath(_)));
        }
        for e in [Errno::ACCESS, Errno::ROFS] {
            assert!(matches!(class(e), StorageError::Failed(_)));
        }
    }
}
