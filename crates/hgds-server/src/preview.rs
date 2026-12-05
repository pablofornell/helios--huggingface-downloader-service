//! `GET /api/jobs/{id}/preview`: the schema and one page of rows of a downloaded
//! Parquet file.
//!
//! Two hazards, two walls:
//! - The storage can be an NFS `hard` mount where any call can hang forever. All file
//!   access runs on a plain OS thread, and the request waits for it for a limited time
//!   only. At most [`MAX_RUNNING`] such threads exist: a thread that hangs keeps its
//!   slot until its call returns, so hung calls never add threads without bound. A
//!   request that gets no slot in its time limit fails like a hung one.
//! - A crafted file can make the parser allocate gigabytes, recurse until the stack
//!   overflows, or spin. None of that may stop the server, which also runs the
//!   downloads. So the thread only checks the path and opens the file (without
//!   following symlinks). The parser runs in a child process: this same program with
//!   [`WORKER_FLAG`]. The child gets the open file as its stdin, limits its own memory,
//!   CPU time and file descriptors before it reads anything, and writes the answer to
//!   stdout. The thread kills it when the request ends or times out.

use std::ffi::OsString;
use std::fs::File;
use std::io::{Read, Write};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::process::{Child, ChildStdout, Command, ExitCode, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::extract::State;
use axum::http::header::CONTENT_TYPE;
use axum::response::{IntoResponse, Response};
use parquet::basic::{ConvertedType, LogicalType, Repetition, TimeUnit, Type as Physical};
use parquet::errors::ParquetError;
use parquet::file::metadata::ParquetMetaData;
use parquet::file::reader::{FileReader, SerializedFileReader};
use parquet::record::reader::TreeBuilder;
use parquet::record::{Field, Row};
use parquet::schema::types::Type;
use rustix::event::{PollFd, PollFlags, Timespec};
use rustix::fs::{Mode, OFlags};
use rustix::io::Errno;
use rustix::process::{Resource, Rlimit, Signal};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Number, Value, json};
use tokio::sync::{Semaphore, oneshot};

use crate::api::{ApiError, ApiPath, ApiQuery, AppState, ErrorCode};
use crate::db::{FileState, JobRow};
use crate::queue::JobDetail;
use crate::storage::{
    FILE_FLAGS, FsOp, IoContext, Storage, StorageError, check_repo_path, is_regular, job_folder,
    lock, open_dir, split_path,
};

pub const DEFAULT_LIMIT: u64 = 50;
pub const MAX_LIMIT: u64 = 200;
/// Threads that read a preview at the same time, hung ones included.
pub const MAX_RUNNING: usize = 4;
/// The first argument that makes the program a preview worker. `main` checks it first.
pub const WORKER_FLAG: &str = "--preview-worker";
/// The address space of a worker.
pub const WORKER_MEMORY: u64 = 1 << 30;
/// The time limit of a preview is this many times the `probe_timeout` of the storage.
const TIMEOUT_FACTOR: u32 = 3;
/// Files that a worker may have open: its stdio and the file.
const WORKER_FILES: u64 = 16;
/// Exit code of a worker that wrote an error (`WorkerError`) to stdout.
const WORKER_FAILED: u8 = 3;
/// The most that the server reads from a worker.
const MAX_OUTPUT: usize = 16 << 20;
/// How often the thread looks whether the request still waits.
const POLL_EVERY: Timespec = Timespec {
    tv_sec: 0,
    tv_nsec: 50_000_000,
};
/// No more rows are added when their JSON gets larger than about this.
const ROW_BUDGET: usize = 2 * 1024 * 1024;
const MAX_TEXT_CHARS: usize = 2000;
const MAX_ITEMS: usize = 100;
const MAX_DEPTH: usize = 8;
/// What a worker refuses before it decodes anything.
const MAX_COLUMNS: usize = 10_000;
const MAX_SCHEMA_DEPTH: usize = 64;
const MAX_CHUNK_BYTES: i64 = 512 << 20;
/// Values that a column reader keeps in memory at once. Small: one value can be an image.
const BATCH_SIZE: usize = 64;
/// The largest integer that a JavaScript number holds exactly.
const MAX_SAFE_INTEGER: i64 = (1 << 53) - 1;
/// Put in place of what the answer leaves out.
const CUT: &str = "…";

/// The program, address space and time limit of the workers.
#[derive(Clone, Debug)]
struct Worker {
    exe: PathBuf,
    memory: u64,
    timeout: Duration,
}

/// The slots for preview threads and the worker settings. Cheap to clone; clones
/// share everything.
#[derive(Clone)]
pub struct Previews {
    slots: Arc<Semaphore>,
    worker: Arc<Mutex<Worker>>,
}

impl Previews {
    /// `probe_timeout`: the limit of a storage check; a preview gets a few times more.
    /// The worker is the running program itself, also after it was replaced on disk.
    pub fn new(probe_timeout: Duration) -> Self {
        let worker = Worker {
            exe: PathBuf::from("/proc/self/exe"),
            memory: WORKER_MEMORY,
            timeout: probe_timeout.saturating_mul(TIMEOUT_FACTOR),
        };
        Self {
            slots: Arc::new(Semaphore::new(MAX_RUNNING)),
            worker: Arc::new(Mutex::new(worker)),
        }
    }

    pub fn timeout(&self) -> Duration {
        lock(&self.worker).timeout
    }

    /// Changes the worker program and its limits. Tests run the server binary (they
    /// are another program themselves) and lower the limits.
    pub fn set_worker(&self, exe: impl Into<PathBuf>, memory: u64, timeout: Duration) {
        *lock(&self.worker) = Worker {
            exe: exe.into(),
            memory,
            timeout,
        };
    }

    /// Runs `f` on its own thread. Waits for a slot and for the result together for
    /// the time limit at most. `f` gets two flags: `gone`, set when nobody waits any
    /// more, and `opened`, which `f` sets when the file is open.
    async fn run<T: Send + 'static>(
        &self,
        timeout: Duration,
        f: impl FnOnce(&AtomicBool, &AtomicBool) -> Result<T, ApiError> + Send + 'static,
    ) -> Result<T, ApiError> {
        /// Tells the thread that nobody waits for the result any more.
        struct Abandon(Arc<AtomicBool>);
        impl Drop for Abandon {
            fn drop(&mut self) {
                self.0.store(true, Ordering::Relaxed);
            }
        }
        let abandon = Abandon(Arc::default());
        let gone = Arc::clone(&abandon.0);
        let opened = Arc::new(AtomicBool::new(false));
        let thread_opened = Arc::clone(&opened);
        let slots = Arc::clone(&self.slots);
        let mut has_slot = false;
        let work = async {
            let permit = slots
                .acquire_owned()
                .await
                .map_err(|_| ApiError::internal("the preview slots are closed"))?;
            has_slot = true;
            let (tx, rx) = oneshot::channel();
            std::thread::Builder::new()
                .name("hgds-preview".to_owned())
                .spawn(move || {
                    let result = catch_unwind(AssertUnwindSafe(|| f(&gone, &thread_opened)))
                        .unwrap_or_else(|_| Err(ApiError::internal("a preview thread panicked")));
                    drop(permit);
                    let _ = tx.send(result);
                })
                .map_err(|e| ApiError::internal(format!("cannot start a preview thread: {e}")))?;
            rx.await
                .map_err(|_| ApiError::internal("a preview thread ended unexpectedly"))?
        };
        let result = tokio::time::timeout(timeout, work).await;
        drop(abandon);
        result.unwrap_or_else(|_| {
            Err(if opened.load(Ordering::Relaxed) {
                // The storage gave the file: the parse is what takes long.
                ApiError::new(
                    ErrorCode::UnreadableFile,
                    "Reading the file at this row took too long. Try a smaller offset.",
                )
            } else if has_slot {
                ApiError::new(
                    ErrorCode::StorageUnavailable,
                    "The storage did not answer in time.",
                )
            } else {
                ApiError::new(
                    ErrorCode::StorageUnavailable,
                    "Other previews wait for the storage. Try again later.",
                )
            })
        })
    }
}

fn invalid(message: impl Into<String>) -> ApiError {
    ApiError::new(ErrorCode::InvalidRequest, message)
}

fn unreadable(reason: impl std::fmt::Display) -> ApiError {
    let reason = reason.to_string();
    // Some parser messages hold whole byte arrays.
    let short: String = reason.chars().take(300).collect();
    ApiError::new(
        ErrorCode::UnreadableFile,
        format!("The file is not readable as Parquet: {short}"),
    )
}

/// A file that is valid, maybe, but too large for a preview.
fn refused(message: String) -> ApiError {
    ApiError::new(ErrorCode::UnreadableFile, message)
}

fn missing() -> ApiError {
    ApiError::new(ErrorCode::NotFound, "The file is not on the storage.")
}

fn storage_error(e: StorageError) -> ApiError {
    match e {
        // The share is not mounted: for a reader that is the same as not there.
        StorageError::NotInitialized => ApiError::new(ErrorCode::StorageUnavailable, e.to_string()),
        other => other.into(),
    }
}

/// An error of the parser. Errors of the operating system come from the storage.
fn parquet_error(e: ParquetError) -> ApiError {
    if let ParquetError::External(inner) = &e
        && let Some(io) = inner.downcast_ref::<std::io::Error>()
        && let Some(code) = io.raw_os_error()
    {
        let os = std::io::Error::from_raw_os_error(code);
        return storage_error(Err::<(), _>(os).during("Cannot read the file").unwrap_err());
    }
    unreadable(e)
}

// ---- request ----

#[derive(Deserialize)]
pub struct PreviewQuery {
    path: String,
    offset: Option<u64>,
    limit: Option<u64>,
}

/// The answer. The worker makes it; the server sends its JSON as it is.
#[derive(Debug, Serialize)]
struct Preview {
    path: String,
    size: u64,
    num_rows: i64,
    row_groups: usize,
    created_by: Option<String>,
    columns: Vec<Column>,
    offset: u64,
    rows: Vec<Vec<Value>>,
    truncated: bool,
}

#[derive(Debug, Serialize)]
struct Column {
    name: String,
    #[serde(rename = "type")]
    kind: String,
    physical: Option<String>,
    logical: Option<String>,
    nullable: bool,
    compression: Option<String>,
    compressed_bytes: u64,
    uncompressed_bytes: u64,
    null_count: Option<u64>,
}

/// What a worker writes to stdout when it exits with [`WORKER_FAILED`].
#[derive(Serialize, Deserialize)]
struct WorkerError {
    code: String,
    message: String,
}

pub async fn preview(
    State(state): State<AppState>,
    ApiPath(id): ApiPath,
    ApiQuery(query): ApiQuery<PreviewQuery>,
) -> Result<Response, ApiError> {
    let offset = query.offset.unwrap_or(0);
    let limit = query.limit.unwrap_or(DEFAULT_LIMIT).clamp(1, MAX_LIMIT);
    let detail = state.queue.run(move |q| q.get(&id)).await?;
    let path = query.path;
    check_file(&detail, &path)?;
    let job = detail.job.row;
    let storage = state.queue.storage_ops().clone();
    if storage.stalled(&job.root) {
        return Err(storage_error(StorageError::Stalled));
    }
    let worker = lock(&state.previews.worker).clone();
    let timeout = worker.timeout;
    let body = state
        .previews
        .run(timeout, move |gone, opened| {
            let file = open_file(&storage, &job, &path, gone)?;
            opened.store(true, Ordering::Relaxed);
            let args = [offset, limit, worker.memory, cpu_seconds(timeout)]
                .map(|n| n.to_string())
                .into_iter()
                .chain([path]);
            run_worker(&worker.exe, file, args, gone)
        })
        .await?;
    Ok(([(CONTENT_TYPE, "application/json")], body).into_response())
}

/// The CPU limit of a worker: the time limit, rounded up.
fn cpu_seconds(timeout: Duration) -> u64 {
    (timeout.as_secs() + u64::from(timeout.subsec_nanos() > 0)).max(1)
}

/// The path must be a finished Parquet file of the job.
fn check_file(detail: &JobDetail, path: &str) -> Result<(), ApiError> {
    let lower = path.to_ascii_lowercase();
    if !(lower.ends_with(".parquet") || lower.ends_with(".pq")) {
        return Err(invalid("Only .parquet and .pq files have a preview."));
    }
    check_repo_path(path).map_err(|e| invalid(e.to_string()))?;
    let file = detail.files.iter().find(|f| f.path == path);
    match file.map(|f| f.state) {
        Some(FileState::Done | FileState::Skipped) => Ok(()),
        Some(_) => Err(invalid("The file is not downloaded yet.")),
        None => Err(invalid("The job has no file with this path.")),
    }
}

// ---- server side: runs on a preview thread ----

/// Opens `<destination>/<path>` without following symlinks.
fn open_file(
    storage: &Storage,
    job: &JobRow,
    path: &str,
    gone: &AtomicBool,
) -> Result<File, ApiError> {
    let folder = job_folder(&job.root, &job.destination).map_err(storage_error)?;
    let root = storage.open_root(&job.root).map_err(storage_error)?;
    let (dirs, name) = split_path(path);
    let dir = open_dir(&root.fd, folder.split('/').chain(dirs), false)
        .during("Cannot open the folder of the file")
        .map_err(storage_error)?
        .ok_or_else(missing)?;
    storage
        .hook(FsOp::Read, path)
        .during("Cannot read the file")
        .map_err(storage_error)?;
    if gone.load(Ordering::Relaxed) {
        return Err(storage_error(StorageError::Aborted));
    }
    let fd = match rustix::fs::openat(&dir, name, FILE_FLAGS | OFlags::RDONLY, Mode::empty()) {
        Err(Errno::NOENT) => return Err(missing()),
        other => other
            .during("Cannot open the file")
            .map_err(storage_error)?,
    };
    let stat = rustix::fs::fstat(&fd)
        .during("Cannot read the file")
        .map_err(storage_error)?;
    if !is_regular(&stat) {
        return Err(invalid("The path is not a regular file."));
    }
    Ok(File::from(fd))
}

/// Runs a worker on `file` and returns its JSON answer. Kills it when the request
/// ends, and always waits for it, so that no worker outlives its slot.
fn run_worker(
    exe: &std::path::Path,
    file: File,
    args: impl Iterator<Item = String>,
    gone: &AtomicBool,
) -> Result<Vec<u8>, ApiError> {
    let mut child = Command::new(exe)
        .arg(WORKER_FLAG)
        .args(args)
        // No password, no token: the worker needs nothing from the environment.
        .env_clear()
        .stdin(Stdio::from(file))
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| ApiError::internal(format!("cannot start a preview worker: {e}")))?;
    let read = match child.stdout.take() {
        Some(mut out) => collect(&mut out, gone),
        None => Err(ApiError::internal("the preview worker has no stdout")),
    };
    finish(child, read)
}

fn finish(mut child: Child, read: Result<Vec<u8>, ApiError>) -> Result<Vec<u8>, ApiError> {
    if read.is_err() {
        let _ = child.kill();
    }
    let status = child
        .wait()
        .map_err(|e| ApiError::internal(format!("cannot wait for a preview worker: {e}")))?;
    let out = read?;
    if status.success() {
        return Ok(out);
    }
    if status.code() == Some(i32::from(WORKER_FAILED))
        && let Ok(e) = serde_json::from_slice::<WorkerError>(&out)
    {
        let code = match e.code.as_str() {
            "storage_unavailable" => ErrorCode::StorageUnavailable,
            "internal" => ErrorCode::Internal,
            _ => ErrorCode::UnreadableFile,
        };
        return Err(ApiError::new(code, e.message));
    }
    // Killed by its memory or CPU limit, or crashed (a stack overflow is a signal).
    tracing::warn!(%status, "a preview worker failed");
    Err(unreadable("the file needs too much memory or time to read"))
}

/// Reads all of `out`, at most [`MAX_OUTPUT`] bytes, while the request waits.
fn collect(out: &mut ChildStdout, gone: &AtomicBool) -> Result<Vec<u8>, ApiError> {
    let mut data = Vec::new();
    let mut buf = vec![0; 64 * 1024];
    loop {
        if gone.load(Ordering::Relaxed) {
            return Err(storage_error(StorageError::Aborted));
        }
        let mut fds = [PollFd::new(&*out, PollFlags::IN)];
        match rustix::event::poll(&mut fds, Some(&POLL_EVERY)) {
            Ok(0) | Err(Errno::INTR) => continue,
            Ok(_) => {}
            Err(e) => return Err(ApiError::internal(format!("cannot poll a worker: {e}"))),
        }
        let n = match out.read(&mut buf) {
            Ok(n) => n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(ApiError::internal(format!("cannot read a worker: {e}"))),
        };
        if n == 0 {
            return Ok(data);
        }
        if data.len() + n > MAX_OUTPUT {
            return Err(refused("The preview of this file is too large.".to_owned()));
        }
        data.extend_from_slice(&buf[..n]);
    }
}

// ---- worker side: a child process ----

/// The preview worker: `<program> --preview-worker <offset> <limit> <memory> <cpu>
/// <path>`, with the file as stdin. Writes the answer, or a `WorkerError` with exit
/// code [`WORKER_FAILED`], to stdout. `main` calls this before anything else: the
/// worker loads no configuration and uses no network or database.
pub fn worker_main(args: impl Iterator<Item = OsString>) -> ExitCode {
    let args: Vec<String> = args.map(|a| a.to_string_lossy().into_owned()).collect();
    let reply = catch_unwind(AssertUnwindSafe(|| worker(&args)));
    let (status, body) = match reply {
        Ok(Ok(body)) => (ExitCode::SUCCESS, body),
        Ok(Err(e)) => (ExitCode::from(WORKER_FAILED), error_body(&e)),
        // The parser has asserts that a damaged file can trip.
        Err(panic) => {
            let reason = panic
                .downcast_ref::<&str>()
                .map(|s| (*s).to_owned())
                .or_else(|| panic.downcast_ref::<String>().cloned())
                .unwrap_or_else(|| "the reader stopped on bad data".to_owned());
            (
                ExitCode::from(WORKER_FAILED),
                error_body(&unreadable(reason)),
            )
        }
    };
    let mut out = std::io::stdout().lock();
    if out.write_all(&body).and_then(|()| out.flush()).is_err() {
        return ExitCode::FAILURE;
    }
    status
}

fn error_body(e: &ApiError) -> Vec<u8> {
    let e = WorkerError {
        code: e.code.as_str().to_owned(),
        message: e.message.clone(),
    };
    serde_json::to_vec(&e).unwrap_or_default()
}

fn worker(args: &[String]) -> Result<Vec<u8>, ApiError> {
    let bad = || ApiError::internal("wrong arguments for the preview worker");
    let [offset, limit, memory, cpu, path] = args else {
        return Err(bad());
    };
    let number = |s: &String| s.parse::<u64>().map_err(|_| bad());
    let (offset, limit) = (number(offset)?, number(limit)?);
    confine(number(memory)?, number(cpu)?)
        .map_err(|e| ApiError::internal(format!("cannot limit the preview worker: {e}")))?;

    let fd = rustix::io::dup(std::io::stdin())
        .map_err(|e| ApiError::internal(format!("the worker has no file: {e}")))?;
    let file = File::from(fd);
    let size = file
        .metadata()
        .during("Cannot read the file")
        .map_err(storage_error)?
        .len();
    let reader = SerializedFileReader::new(file).map_err(parquet_error)?;
    let meta = reader.metadata();
    check_shape(meta, size)?;
    let (rows, truncated) = read_rows(&reader, offset, limit)?;
    let page = Preview {
        path: path.clone(),
        size,
        num_rows: meta.file_metadata().num_rows(),
        row_groups: meta.num_row_groups(),
        created_by: meta.file_metadata().created_by().map(str::to_owned),
        columns: columns(meta),
        offset,
        rows,
        truncated,
    };
    serde_json::to_vec(&page).map_err(ApiError::internal)
}

/// Limits this process before it reads the file: address space, CPU seconds, open
/// files, no core dump and no file writes. Dies with the thread that started it.
fn confine(memory: u64, cpu: u64) -> rustix::io::Result<()> {
    let limit = |resource, soft: u64, hard: u64| {
        // Never above the present hard limit: raising it needs privileges.
        let max = rustix::process::getrlimit(resource).maximum;
        let cap = |v: u64| max.map_or(v, |m| v.min(m));
        rustix::process::setrlimit(
            resource,
            Rlimit {
                current: Some(cap(soft)),
                maximum: Some(cap(hard)),
            },
        )
    };
    rustix::process::set_parent_process_death_signal(Some(Signal::KILL))?;
    limit(Resource::As, memory, memory)?;
    // SIGXCPU at the soft limit, SIGKILL at the hard one.
    limit(Resource::Cpu, cpu, cpu + 1)?;
    limit(Resource::Nofile, WORKER_FILES, WORKER_FILES)?;
    limit(Resource::Core, 0, 0)?;
    limit(Resource::Fsize, 0, 0)
}

/// Refuses files that a preview cannot read cheaply, before anything is decoded.
fn check_shape(meta: &ParquetMetaData, size: u64) -> Result<(), ApiError> {
    let descr = meta.file_metadata().schema_descr();
    if descr.num_columns() > MAX_COLUMNS {
        return Err(refused(format!(
            "The file has {} columns. A preview reads at most {MAX_COLUMNS}.",
            descr.num_columns()
        )));
    }
    // Without recursion: the depth is not known yet.
    let mut stack = vec![(descr.root_schema(), 0)];
    while let Some((ty, depth)) = stack.pop() {
        if depth > MAX_SCHEMA_DEPTH {
            return Err(refused(format!(
                "The schema of the file is nested more than {MAX_SCHEMA_DEPTH} levels deep."
            )));
        }
        if ty.is_group() {
            stack.extend(ty.get_fields().iter().map(|f| (f.as_ref(), depth + 1)));
        }
    }
    for chunk in meta.row_groups().iter().flat_map(|g| g.columns()) {
        let start = chunk
            .dictionary_page_offset()
            .unwrap_or(chunk.data_page_offset());
        let end = u64::try_from(start)
            .ok()
            .zip(u64::try_from(chunk.compressed_size()).ok())
            .and_then(|(start, len)| start.checked_add(len));
        if end.is_none_or(|end| end > size) {
            return Err(unreadable("a column chunk is outside the file"));
        }
        if chunk.uncompressed_size() > MAX_CHUNK_BYTES {
            return Err(refused(format!(
                "A column chunk of the file is larger than {} MiB.",
                MAX_CHUNK_BYTES >> 20
            )));
        }
    }
    Ok(())
}

/// Rows `offset..offset + limit`, fewer when their JSON gets too large (then `true`).
/// Row groups before `offset` are not read at all.
fn read_rows(
    reader: &SerializedFileReader<File>,
    offset: u64,
    limit: u64,
) -> Result<(Vec<Vec<Value>>, bool), ApiError> {
    let meta = reader.metadata();
    let descr = meta.file_metadata().schema_descr_ptr();
    let fields = descr.root_schema().get_fields().to_vec();
    let mut rows = Vec::new();
    let mut used = 0;
    let mut skip = offset;
    for g in 0..meta.num_row_groups() {
        let in_group = u64::try_from(meta.row_group(g).num_rows()).unwrap_or(0);
        if skip >= in_group {
            skip -= in_group;
            continue;
        }
        let group = reader.get_row_group(g).map_err(parquet_error)?;
        let mut iter = TreeBuilder::new()
            .with_batch_size(BATCH_SIZE)
            .as_iter(Arc::clone(&descr), group.as_ref())
            .map_err(parquet_error)?;
        // The record reader cannot skip: rows before `offset` in this group are decoded.
        for _ in 0..skip {
            match iter.next() {
                Some(row) => drop(row.map_err(parquet_error)?),
                None => break,
            }
        }
        skip = 0;
        for row in iter {
            let row = row.map_err(parquet_error)?;
            let mut budget = Budget::new(ROW_BUDGET - used);
            let cells = row_cells(&row, &fields, &mut budget);
            if budget.cut {
                // A row that does not fit waits for the next page, where it is first.
                // The first row goes in cut: else the client could never go on.
                if rows.is_empty() {
                    rows.push(cells);
                }
                return Ok((rows, true));
            }
            used = ROW_BUDGET - budget.left;
            rows.push(cells);
            if rows.len() as u64 >= limit {
                return Ok((rows, false));
            }
        }
    }
    Ok((rows, false))
}

fn row_cells(row: &Row, fields: &[Arc<Type>], budget: &mut Budget) -> Vec<Value> {
    row.get_column_iter()
        .enumerate()
        .map(|(i, (_, f))| cell(f, fields.get(i).map(AsRef::as_ref), 0, budget))
        .collect()
}

// ---- columns ----

/// One pass over the leaves of all row groups.
fn columns(meta: &ParquetMetaData) -> Vec<Column> {
    let descr = meta.file_metadata().schema_descr();
    let root_of: Vec<usize> = (0..descr.num_columns())
        .map(|leaf| descr.get_column_root_idx(leaf))
        .collect();
    let mut columns: Vec<Column> = descr
        .root_schema()
        .get_fields()
        .iter()
        .map(|field| {
            let info = field.get_basic_info();
            let primitive = field.is_primitive();
            Column {
                name: field.name().to_owned(),
                kind: type_name(field, true),
                physical: primitive.then(|| field.get_physical_type().to_string()),
                logical: primitive.then(|| logical_name(field)).flatten(),
                nullable: info.has_repetition() && info.repetition() == Repetition::OPTIONAL,
                compression: None,
                compressed_bytes: 0,
                uncompressed_bytes: 0,
                // A group has none; a leaf none if a chunk has no statistics.
                null_count: primitive.then_some(0),
            }
        })
        .collect();
    let bytes = |n: i64| u64::try_from(n).unwrap_or(0);
    for group in meta.row_groups() {
        for (leaf, chunk) in group.columns().iter().enumerate() {
            let Some(column) = root_of.get(leaf).and_then(|&r| columns.get_mut(r)) else {
                continue;
            };
            column
                .compression
                .get_or_insert_with(|| chunk.compression_codec().to_string());
            column.compressed_bytes = column
                .compressed_bytes
                .saturating_add(bytes(chunk.compressed_size()));
            column.uncompressed_bytes = column
                .uncompressed_bytes
                .saturating_add(bytes(chunk.uncompressed_size()));
            let nulls = chunk.statistics().and_then(|s| s.null_count_opt());
            column.null_count = column
                .null_count
                .zip(nulls)
                .map(|(a, b)| a.saturating_add(b));
        }
    }
    columns
}

/// The name of the logical type (`String`, `Timestamp`...), else of the converted type.
fn logical_name(ty: &Type) -> Option<String> {
    let info = ty.get_basic_info();
    if let Some(logical) = info.logical_type_ref() {
        let debug = format!("{logical:?}");
        let end = debug
            .find(|c: char| !c.is_alphanumeric() && c != '_')
            .unwrap_or(debug.len());
        return Some(debug[..end].to_owned());
    }
    (info.converted_type() != ConvertedType::NONE).then(|| info.converted_type().to_string())
}

fn is_list(ty: &Type) -> bool {
    ty.is_group()
        && (ty.get_basic_info().converted_type() == ConvertedType::LIST
            || matches!(
                ty.get_basic_info().logical_type_ref(),
                Some(LogicalType::List)
            ))
}

fn is_map(ty: &Type) -> bool {
    ty.is_group()
        && (matches!(
            ty.get_basic_info().converted_type(),
            ConvertedType::MAP | ConvertedType::MAP_KEY_VALUE
        ) || matches!(
            ty.get_basic_info().logical_type_ref(),
            Some(LogicalType::Map)
        ))
}

fn is_repeated(ty: &Type) -> bool {
    let info = ty.get_basic_info();
    info.has_repetition() && info.repetition() == Repetition::REPEATED
}

/// The element type of a list, by the rules of the Parquet format (with the old
/// two-level lists). For a repeated field that is not in a list: the field itself.
fn list_item(ty: &Type) -> Option<&Type> {
    if !is_list(ty) {
        return Some(ty);
    }
    let repeated = ty.get_fields().first()?;
    let two_level = repeated.is_primitive()
        || repeated.get_fields().len() > 1
        || repeated.name() == "array"
        || repeated.name().ends_with("_tuple");
    if two_level {
        Some(repeated)
    } else {
        repeated.get_fields().first().map(AsRef::as_ref)
    }
}

/// The key and value types of a map.
fn map_entry(ty: &Type) -> (Option<&Type>, Option<&Type>) {
    let fields = ty
        .get_fields()
        .first()
        .filter(|kv| kv.is_group())
        .map(|kv| kv.get_fields())
        .unwrap_or_default();
    (
        fields.first().map(AsRef::as_ref),
        fields.get(1).map(AsRef::as_ref),
    )
}

/// A short type: `string`, `int64`, `list<string>`, `struct<a: int32>`...
/// `wrap`: a repeated field outside a list is a list itself.
fn type_name(ty: &Type, wrap: bool) -> String {
    let base = if is_list(ty) {
        let item = list_item(ty).map_or_else(|| "?".to_owned(), |t| type_name(t, false));
        format!("list<{item}>")
    } else if is_map(ty) {
        let name = |t: Option<&Type>| t.map_or_else(|| "?".to_owned(), |t| type_name(t, true));
        let (key, value) = map_entry(ty);
        format!("map<{}, {}>", name(key), name(value))
    } else if ty.is_group() {
        let fields: Vec<String> = ty
            .get_fields()
            .iter()
            .map(|f| format!("{}: {}", f.name(), type_name(f, true)))
            .collect();
        format!("struct<{}>", fields.join(", "))
    } else {
        leaf_type(ty)
    };
    if wrap && is_repeated(ty) {
        format!("list<{base}>")
    } else {
        base
    }
}

fn unit_name(unit: &TimeUnit) -> &'static str {
    match unit {
        TimeUnit::MILLIS => "ms",
        TimeUnit::MICROS => "us",
        TimeUnit::NANOS => "ns",
    }
}

fn leaf_type(ty: &Type) -> String {
    let info = ty.get_basic_info();
    match info.logical_type_ref() {
        Some(LogicalType::String | LogicalType::Enum | LogicalType::Json) => {
            return "string".to_owned();
        }
        Some(LogicalType::Integer(i)) => {
            let sign = if i.is_signed { "" } else { "u" };
            return format!("{sign}int{}", i.bit_width);
        }
        Some(LogicalType::Decimal(d)) => return format!("decimal({},{})", d.precision, d.scale),
        Some(LogicalType::Date) => return "date".to_owned(),
        Some(LogicalType::Time(_)) => return "time".to_owned(),
        Some(LogicalType::Timestamp(t)) => {
            let utc = if t.is_adjusted_to_u_t_c { ", UTC" } else { "" };
            return format!("timestamp[{}{utc}]", unit_name(&t.unit));
        }
        Some(LogicalType::Float16) => return "float16".to_owned(),
        Some(LogicalType::Uuid) => return "uuid".to_owned(),
        _ => {}
    }
    let name = match info.converted_type() {
        ConvertedType::UTF8 | ConvertedType::ENUM | ConvertedType::JSON => "string",
        ConvertedType::INT_8 => "int8",
        ConvertedType::INT_16 => "int16",
        ConvertedType::INT_32 => "int32",
        ConvertedType::INT_64 => "int64",
        ConvertedType::UINT_8 => "uint8",
        ConvertedType::UINT_16 => "uint16",
        ConvertedType::UINT_32 => "uint32",
        ConvertedType::UINT_64 => "uint64",
        ConvertedType::DECIMAL => {
            return format!("decimal({},{})", ty.get_precision(), ty.get_scale());
        }
        ConvertedType::DATE => "date",
        ConvertedType::TIME_MILLIS | ConvertedType::TIME_MICROS => "time",
        ConvertedType::TIMESTAMP_MILLIS => "timestamp[ms, UTC]",
        ConvertedType::TIMESTAMP_MICROS => "timestamp[us, UTC]",
        _ => match ty.get_physical_type() {
            Physical::BOOLEAN => "bool",
            Physical::INT32 => "int32",
            Physical::INT64 => "int64",
            Physical::INT96 => "timestamp[ns]",
            Physical::FLOAT => "float",
            Physical::DOUBLE => "double",
            _ => "binary",
        },
    };
    name.to_owned()
}

// ---- cells ----

/// What one row may still add to the answer, in bytes of JSON (about).
struct Budget {
    left: usize,
    /// Something was left out for the budget.
    cut: bool,
}

impl Budget {
    fn new(left: usize) -> Self {
        Self { left, cut: false }
    }

    fn take(&mut self, n: usize) -> bool {
        if !self.cut && n <= self.left {
            self.left -= n;
            true
        } else {
            self.cut = true;
            false
        }
    }
}

/// A value as JSON for the viewer. `ty` is its type in the schema, if known: it gives
/// the unit of timestamps that the record reader leaves as plain integers. When the
/// budget is used up, the value is [`CUT`].
fn cell(field: &Field, ty: Option<&Type>, depth: usize, budget: &mut Budget) -> Value {
    let cost = match field {
        Field::Str(s) => s.len().min(4 * MAX_TEXT_CHARS) + 32,
        Field::Bytes(_) => 48,
        Field::Group(_) | Field::ListInternal(_) | Field::MapInternal(_) => 2,
        _ => 24,
    };
    if depth > MAX_DEPTH || !budget.take(cost) {
        return json!(CUT);
    }
    let leaf = ty.filter(|t| t.is_primitive());
    match field {
        Field::Null => Value::Null,
        Field::Bool(b) => json!(b),
        Field::Byte(n) => json!(n),
        Field::Short(n) => json!(n),
        Field::Int(n) => json!(n),
        Field::UByte(n) => json!(n),
        Field::UShort(n) => json!(n),
        Field::UInt(n) => json!(n),
        Field::Long(n) => long(*n, leaf),
        Field::ULong(n) => match i64::try_from(*n) {
            Ok(n) if n <= MAX_SAFE_INTEGER => json!(n),
            _ => json!(n.to_string()),
        },
        Field::Float16(f) => float(f64::from(f.to_f32())),
        Field::Float(f) => {
            // Through text, so that 0.1f32 stays 0.1 and not 0.10000000149011612.
            float(f.to_string().parse().unwrap_or(f64::from(*f)))
        }
        Field::Double(f) => float(*f),
        // `Display` of a decimal field is its exact decimal text.
        Field::Decimal(_) => json!(field.to_string()),
        Field::Str(s) => text(s),
        Field::Bytes(b) => json!({"$bytes": b.len(), "mime": sniff(b.data())}),
        Field::Date(days) => date(*days),
        Field::TimeMillis(ms) => json!(time_of_day(i64::from(*ms) * 1_000_000)),
        Field::TimeMicros(us) => json!(time_of_day(us.saturating_mul(1000))),
        Field::TimestampMillis(ms) => timestamp(i128::from(*ms) * 1_000_000),
        Field::TimestampMicros(us) => timestamp(i128::from(*us) * 1000),
        Field::Group(row) => {
            let mut object = Map::new();
            for (name, value) in row.get_column_iter() {
                if !budget.take(name.len() + 4) {
                    object.insert(CUT.to_owned(), json!(CUT));
                    break;
                }
                let child = ty
                    .filter(|t| t.is_group())
                    .and_then(|t| t.get_fields().iter().find(|f| f.name() == name));
                // `$bytes`, `$text`, `$list` are markers: a field with such a name
                // gets one more `$`.
                let key = if name.starts_with('$') {
                    format!("${name}")
                } else {
                    name.clone()
                };
                let value = cell(value, child.map(AsRef::as_ref), depth + 1, budget);
                object.insert(key, value);
            }
            Value::Object(object)
        }
        Field::ListInternal(list) => {
            let item = ty.and_then(list_item);
            let items = list.elements().iter();
            let values = items_until_cut(items, budget, |e, b| cell(e, item, depth + 1, b));
            capped(values, list.len())
        }
        Field::MapInternal(map) => {
            let (key, value) = ty.map(map_entry).unwrap_or_default();
            let entries = items_until_cut(map.entries().iter(), budget, |(k, v), b| {
                let k = cell(k, key, depth + 2, b);
                let v = cell(v, value, depth + 2, b);
                json!({"key": k, "value": v})
            });
            capped(entries, map.len())
        }
    }
}

/// The first [`MAX_ITEMS`] values, up to the one where the budget ran out.
fn items_until_cut<T>(
    items: impl Iterator<Item = T>,
    budget: &mut Budget,
    mut render: impl FnMut(T, &mut Budget) -> Value,
) -> Vec<Value> {
    let mut values = Vec::new();
    for item in items.take(MAX_ITEMS) {
        values.push(render(item, budget));
        if budget.cut {
            break;
        }
    }
    values
}

/// A list longer than [`MAX_ITEMS`] becomes `{"$list": [...], "length": n}`.
fn capped(values: Vec<Value>, len: usize) -> Value {
    if len > MAX_ITEMS {
        json!({"$list": values, "length": len})
    } else {
        Value::Array(values)
    }
}

fn text(s: &str) -> Value {
    match s.char_indices().nth(MAX_TEXT_CHARS) {
        None => json!(s),
        Some((cut, _)) => json!({"$text": &s[..cut], "length": s.chars().count()}),
    }
}

fn float(f: f64) -> Value {
    match Number::from_f64(f) {
        Some(n) => Value::Number(n),
        None if f.is_nan() => json!("NaN"),
        None if f > 0.0 => json!("Infinity"),
        None => json!("-Infinity"),
    }
}

/// An INT64: a timestamp or time of day when the schema says so, else a number (as
/// text when JavaScript cannot hold it exactly).
fn long(n: i64, ty: Option<&Type>) -> Value {
    let per_unit = |unit: &TimeUnit| -> i64 {
        match unit {
            TimeUnit::MILLIS => 1_000_000,
            TimeUnit::MICROS => 1000,
            TimeUnit::NANOS => 1,
        }
    };
    match ty.and_then(|t| t.get_basic_info().logical_type_ref()) {
        Some(LogicalType::Timestamp(t)) => {
            return timestamp(i128::from(n) * i128::from(per_unit(&t.unit)));
        }
        Some(LogicalType::Time(t)) => {
            return json!(time_of_day(n.saturating_mul(per_unit(&t.unit))));
        }
        _ => {}
    }
    if n.unsigned_abs() <= MAX_SAFE_INTEGER.unsigned_abs() {
        json!(n)
    } else {
        json!(n.to_string())
    }
}

/// RFC 3339 in UTC; out of range, the nanoseconds as text.
fn timestamp(nanos: i128) -> Value {
    time::OffsetDateTime::from_unix_timestamp_nanos(nanos)
        .ok()
        .and_then(|t| {
            t.format(&time::format_description::well_known::Rfc3339)
                .ok()
        })
        .map_or_else(|| json!(nanos.to_string()), Value::String)
}

/// `YYYY-MM-DD`; out of range, the number of days.
fn date(days: i32) -> Value {
    const UNIX_EPOCH_JULIAN_DAY: i32 = 2_440_588;
    let day = UNIX_EPOCH_JULIAN_DAY
        .checked_add(days)
        .and_then(|d| time::Date::from_julian_day(d).ok());
    match day {
        Some(d) => json!(format!(
            "{:04}-{:02}-{:02}",
            d.year(),
            u8::from(d.month()),
            d.day()
        )),
        None => json!(days),
    }
}

/// `HH:MM:SS` with as many fraction digits as needed; `-` before a negative time.
fn time_of_day(nanos: i64) -> String {
    let sign = if nanos < 0 { "-" } else { "" };
    let n = nanos.unsigned_abs();
    let (secs, frac) = (n / 1_000_000_000, n % 1_000_000_000);
    let hms = format!("{:02}:{:02}:{:02}", secs / 3600, secs / 60 % 60, secs % 60);
    if frac == 0 {
        format!("{sign}{hms}")
    } else {
        let digits = format!("{frac:09}");
        format!("{sign}{hms}.{}", digits.trim_end_matches('0'))
    }
}

/// The media type of common images and sounds, by their first bytes.
fn sniff(b: &[u8]) -> Option<&'static str> {
    let riff = |kind: &[u8]| b.len() >= 12 && b.starts_with(b"RIFF") && &b[8..12] == kind;
    if b.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if b.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("image/jpeg")
    } else if riff(b"WEBP") {
        Some("image/webp")
    } else if b.starts_with(b"GIF87a") || b.starts_with(b"GIF89a") {
        Some("image/gif")
    } else if riff(b"WAVE") {
        Some("audio/wav")
    } else if b.starts_with(b"fLaC") {
        Some("audio/flac")
    } else if b.starts_with(b"ID3") || (b.len() >= 2 && b[0] == 0xFF && b[1] & 0xE0 == 0xE0) {
        Some("audio/mpeg")
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn render(field: &Field) -> Value {
        cell(field, None, 0, &mut Budget::new(ROW_BUDGET))
    }

    #[test]
    fn numbers_that_json_cannot_hold() {
        assert_eq!(render(&Field::Double(f64::NAN)), json!("NaN"));
        assert_eq!(render(&Field::Float(f32::INFINITY)), json!("Infinity"));
        assert_eq!(
            render(&Field::Double(f64::NEG_INFINITY)),
            json!("-Infinity")
        );
        assert_eq!(render(&Field::Float(0.1)), json!(0.1));
        let safe = MAX_SAFE_INTEGER;
        assert_eq!(render(&Field::Long(safe)), json!(safe));
        let over = MAX_SAFE_INTEGER + 1;
        assert_eq!(render(&Field::Long(over)), json!(over.to_string()));
        assert_eq!(render(&Field::Long(-over)), json!((-over).to_string()));
        assert_eq!(render(&Field::ULong(u64::MAX)), json!(u64::MAX.to_string()));
    }

    #[test]
    fn dates_and_times() {
        assert_eq!(render(&Field::Date(0)), json!("1970-01-01"));
        assert_eq!(render(&Field::Date(19_000)), json!("2022-01-08"));
        // Out of range, and past the end of i32 after the epoch offset.
        assert_eq!(render(&Field::Date(i32::MAX)), json!(i32::MAX));
        assert_eq!(render(&Field::Date(i32::MIN)), json!(i32::MIN));
        let ts = Field::TimestampMillis(1_700_000_000_123);
        assert_eq!(render(&ts), json!("2023-11-14T22:13:20.123Z"));
        let t = Field::TimeMicros(3_723_000_500);
        assert_eq!(render(&t), json!("01:02:03.0005"));
        assert_eq!(render(&Field::TimeMillis(0)), json!("00:00:00"));
        assert_eq!(render(&Field::TimeMillis(-1500)), json!("-00:00:01.5"));
        assert_eq!(time_of_day(i64::MIN), "-2562047:47:16.854775808");
    }

    #[test]
    fn long_texts_and_lists_are_cut() {
        let long = "é".repeat(MAX_TEXT_CHARS + 5);
        let v = render(&Field::Str(long));
        assert_eq!(v["length"], MAX_TEXT_CHARS + 5);
        assert_eq!(v["$text"].as_str().unwrap().chars().count(), MAX_TEXT_CHARS);
        let exact = "a".repeat(MAX_TEXT_CHARS);
        assert_eq!(render(&Field::Str(exact.clone())), json!(exact));

        let v = capped((0..MAX_ITEMS).map(|i| json!(i)).collect(), 150);
        assert_eq!(v["length"], 150);
        assert_eq!(v["$list"].as_array().unwrap().len(), MAX_ITEMS);
        let all = capped((0..MAX_ITEMS).map(|i| json!(i)).collect(), MAX_ITEMS);
        assert_eq!(all.as_array().unwrap().len(), MAX_ITEMS);
    }

    #[test]
    fn deep_values_are_cut() {
        let mut v = Field::Int(7);
        for _ in 0..12 {
            v = Field::Group(Row::new(vec![("a".to_owned(), v)]));
        }
        let mut out = render(&v);
        let mut depth = 0;
        while let Some(inner) = out.get("a") {
            out = inner.clone();
            depth += 1;
        }
        assert_eq!((depth, out), (MAX_DEPTH + 1, json!(CUT)));
    }

    #[test]
    fn a_row_stops_where_its_budget_ends() {
        let s = |c: &str| Field::Str(c.repeat(100));
        let fields = (0..5).map(|i| (format!("f{i}"), s("x"))).collect();
        let row = Field::Group(Row::new(fields));
        // Room for about two of the five strings.
        let mut budget = Budget::new(300);
        let v = cell(&row, None, 0, &mut budget);
        assert!(budget.cut);
        let object = v.as_object().unwrap();
        assert_eq!(object["f0"], json!("x".repeat(100)));
        assert_eq!(object["f1"], json!("x".repeat(100)));
        assert_eq!(object["f2"], json!(CUT));
        assert_eq!(object[CUT], json!(CUT));
        assert_eq!(object.len(), 4);
        // Once cut, every later value is cut too.
        assert_eq!(cell(&Field::Int(1), None, 0, &mut budget), json!(CUT));
    }

    #[test]
    fn struct_fields_named_like_markers_are_renamed() {
        let fields = vec![
            ("$bytes".to_owned(), Field::Int(1)),
            ("$$x".to_owned(), Field::Int(2)),
            ("plain".to_owned(), Field::Int(3)),
        ];
        let v = render(&Field::Group(Row::new(fields)));
        assert_eq!(v, json!({"$$bytes": 1, "$$$x": 2, "plain": 3}));
    }

    #[test]
    fn cpu_limit_is_the_time_limit_rounded_up() {
        assert_eq!(cpu_seconds(Duration::from_secs(30)), 30);
        assert_eq!(cpu_seconds(Duration::from_millis(1200)), 2);
        assert_eq!(cpu_seconds(Duration::ZERO), 1);
    }

    #[test]
    fn media_types_by_magic_bytes() {
        let cases: [(&[u8], Option<&str>); 9] = [
            (b"\x89PNG\r\n\x1a\n....", Some("image/png")),
            (&[0xFF, 0xD8, 0xFF, 0xE0], Some("image/jpeg")),
            (b"RIFF\0\0\0\0WEBPVP8 ", Some("image/webp")),
            (b"GIF89a..", Some("image/gif")),
            (b"RIFF\0\0\0\0WAVEfmt ", Some("audio/wav")),
            (b"ID3\x04", Some("audio/mpeg")),
            (&[0xFF, 0xFB, 0x90], Some("audio/mpeg")),
            (b"fLaC\0", Some("audio/flac")),
            (b"RIFF", None),
        ];
        for (bytes, mime) in cases {
            assert_eq!(sniff(bytes), mime, "{bytes:?}");
        }
        let v = render(&Field::Bytes(b"plain".to_vec().into()));
        assert_eq!(v, json!({"$bytes": 5, "mime": null}));
    }
}
