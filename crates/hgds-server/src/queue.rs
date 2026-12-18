//! The job queue: one running job at a time, oldest first.
//!
//! A single scheduler task starts and ends jobs, so a job never runs twice at
//! once. User actions change only the database state (compare-and-set) and tell
//! the scheduler to stop; they never wait for the storage or the network.
//!
//! The database can be slow. The engine runs on its own tokio runtime, and
//! request handlers use [`Queue::run`], so that only the engine and one extra
//! thread ever wait for it.

use std::collections::{HashMap, HashSet};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::Serialize;
use tokio::runtime::Handle;
use tokio::sync::{Notify, broadcast, mpsc, oneshot};
use tokio::task::{JoinHandle, JoinSet};
use tokio_util::sync::CancellationToken;

use crate::api::{ApiError, ErrorCode};
use crate::db::{
    DatasetFolder, Db, DbError, FileRow, FileState, JobDetailRow, JobRow, JobState, NewFile,
    NewJob, RepoKind, StateChange, WaitReason,
};
use crate::download::{self, FileDone, FileError, FileJob, Found, LiveFile};
use crate::hub::{self, HubClient, HubError};
use crate::storage::{
    Moved, Space, Storage, StorageError, check_repo_path, job_folder, lock, repo_dirs,
};

/// Every event of a job has all its files, and a client that does not read keeps all
/// of these in memory. A client that falls behind gets a new snapshot.
const EVENT_BUFFER: usize = 32;
/// A job with more files than this sends its progress less often.
const FILES_PER_INTERVAL: usize = 1000;
const MAX_INTERVALS: usize = 10;
/// Upper bound for the `parallel_files` setting.
pub const MAX_PARALLEL_FILES: u32 = 8;
/// Pause between looks at storage threads that are still running.
const BUSY_POLL: Duration = Duration::from_millis(100);
/// Database calls of requests that wait for their turn; more wait before this.
const CALL_QUEUE: usize = 64;
const CLEANUP_RETRY: Duration = Duration::from_secs(30);

/// `Job` of the API.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Job {
    #[serde(flatten)]
    pub row: JobRow,
    pub speed_bps: u64,
    pub eta_seconds: Option<u64>,
}

/// `JobDetail` of the API.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct JobDetail {
    #[serde(flatten)]
    pub job: Job,
    pub files: Vec<FileRow>,
}

/// Body of `POST /api/jobs`.
#[derive(Debug, Clone)]
pub struct CreateJob {
    pub kind: RepoKind,
    pub model_id: String,
    pub revision: String,
    /// The commit to use; `None` means the current commit of `revision`.
    pub commit: Option<String>,
    /// `None` means all files.
    pub files: Option<Vec<String>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum StorageState {
    Ok,
    NotConfigured,
    NotInitialized,
    Unavailable,
    Stalled,
}

/// Answer of `GET /api/storage`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct StorageStatus {
    pub state: StorageState,
    pub path: Option<String>,
    pub free_bytes: Option<u64>,
    pub total_bytes: Option<u64>,
    pub reserve_bytes: u64,
    pub message: Option<String>,
}

/// Answer of `POST /api/storage/move-datasets`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct MoveReport {
    pub moved: usize,
    /// Folders that a job still uses.
    pub skipped: usize,
    pub failed: Vec<MoveFailure>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct MoveFailure {
    pub model_id: String,
    pub message: String,
}

/// Answer of `DELETE /api/jobs/{id}?files=true`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RemoveReport {
    pub removed_files: usize,
    /// Files that another job in the same folder needs.
    pub kept_files: usize,
    pub freed_bytes: u64,
}

/// Events for `GET /api/events`.
#[derive(Debug, Clone)]
pub enum Event {
    Job(Arc<JobDetail>),
    JobRemoved(String),
    Storage(StorageStatus),
}

/// In-memory progress of the running job.
struct Live {
    job_id: String,
    root: String,
    stop: CancellationToken,
    /// In database order (by path).
    files: Vec<(FileRow, Arc<LiveFile>)>,
    speed: Mutex<f64>,
}

/// What the live numbers looked like at one moment.
#[derive(PartialEq)]
struct LiveView {
    done: u64,
    received: u64,
    /// Bytes read by the checks of whole files: their progress is sent too.
    checked: u64,
    files_done: usize,
    wait: Option<WaitReason>,
    states: Vec<FileState>,
}

impl Live {
    fn view(&self, storage: &Storage) -> LiveView {
        let mut view = LiveView {
            done: 0,
            received: 0,
            checked: 0,
            files_done: 0,
            wait: None,
            states: Vec::with_capacity(self.files.len()),
        };
        for (_, f) in &self.files {
            view.done += f.done.load(Ordering::Relaxed);
            view.received += f.received.load(Ordering::Relaxed);
            view.checked += f.checked().unwrap_or(0);
            let (state, wait) = f.status();
            view.states.push(state);
            if matches!(state, FileState::Done | FileState::Skipped) {
                view.files_done += 1;
            }
            match wait {
                Some(WaitReason::HfRateLimited) => view.wait = wait,
                Some(_) if view.wait.is_none() => view.wait = wait,
                _ => {}
            }
        }
        if storage.stalled(&self.root) {
            view.wait = Some(WaitReason::StorageStalled);
        }
        view
    }

    fn progress(&self) -> Vec<(String, i64)> {
        self.files
            .iter()
            .map(|(row, f)| {
                let done = f.done.load(Ordering::Relaxed);
                (row.path.clone(), i64::try_from(done).unwrap_or(i64::MAX))
            })
            .collect()
    }
}

enum Outcome {
    Done,
    Stopped,
    Unavailable(String),
    Failed { code: String, message: String },
}

impl From<StorageError> for Outcome {
    fn from(e: StorageError) -> Self {
        FileError::from(e).into()
    }
}

impl From<FileError> for Outcome {
    fn from(e: FileError) -> Self {
        match e {
            FileError::Unavailable(m) => Self::Unavailable(m),
            FileError::Failed { code, message } => Self::Failed {
                code: code.to_owned(),
                message,
            },
        }
    }
}

impl From<DbError> for Outcome {
    fn from(e: DbError) -> Self {
        tracing::error!(error = %e, "database error while a job runs");
        Self::Failed {
            code: "internal".to_owned(),
            message: "Internal error.".to_owned(),
        }
    }
}

type Call = Box<dyn FnOnce() + Send>;

/// One thread for calls that may wait for the database.
struct CallThread {
    tx: mpsc::Sender<Call>,
}

impl CallThread {
    fn start() -> std::io::Result<Self> {
        let (tx, mut rx) = mpsc::channel::<Call>(CALL_QUEUE);
        std::thread::Builder::new()
            .name("hgds-db".to_owned())
            .spawn(move || {
                while let Some(call) = rx.blocking_recv() {
                    // A panic is reported by its hook; its caller gets an error.
                    let _ = catch_unwind(AssertUnwindSafe(call));
                }
            })?;
        Ok(Self { tx })
    }

    /// Runs `f` on the thread, in the order of the calls. When the future is
    /// dropped, `f` runs completely or not at all.
    async fn run<T: Send + 'static>(
        &self,
        f: impl FnOnce() -> T + Send + 'static,
    ) -> Result<T, ApiError> {
        let gone = || ApiError::internal("a database call crashed");
        let (tx, rx) = oneshot::channel();
        let call = Box::new(move || {
            let _ = tx.send(f());
        });
        self.tx.send(call).await.map_err(|_| gone())?;
        rx.await.map_err(|_| gone())
    }
}

#[derive(Debug, thiserror::Error)]
pub enum StartError {
    #[error("{0}")]
    Db(#[from] DbError),
    #[error("cannot start a thread: {0}")]
    Thread(#[from] std::io::Error),
}

struct Inner {
    db: Db,
    calls: CallThread,
    hub: HubClient,
    storage: Storage,
    active: Mutex<Option<Arc<Live>>>,
    /// Last check of the configured storage; `None` before the first one.
    checked: Mutex<Option<(String, Result<Space, StorageError>)>>,
    check_turn: tokio::sync::Mutex<()>,
    /// Held while a snapshot is read and sent, so that events never overtake
    /// each other. Remembers the last storage event.
    emit: Mutex<Option<StorageStatus>>,
    events: broadcast::Sender<Event>,
    wake_scheduler: Notify,
    wake_monitor: Notify,
    wake_cleaner: Notify,
    shutdown: CancellationToken,
    tasks: Mutex<Vec<JoinHandle<()>>>,
    /// Held while folders move, and while a request changes the folder settings.
    folders: Arc<tokio::sync::Mutex<()>>,
    /// Held while a move checks, moves and updates one folder, and while a new job is
    /// saved: no job appears in a folder between the check and the update.
    placing: tokio::sync::Mutex<()>,
    /// Repositories whose files are being deleted. One enters under `placing`; while it is
    /// here it gets no new job and no move touches it. Not the folder: one folder can have
    /// two names.
    removing: Mutex<HashSet<(RepoKind, String)>>,
}

/// Keeps a repository in [`Inner::removing`].
struct Removing {
    inner: Arc<Inner>,
    repo: (RepoKind, String),
}

impl Removing {
    fn start(inner: &Arc<Inner>, repo: (RepoKind, String)) -> Result<Self, ApiError> {
        if !lock(&inner.removing).insert(repo.clone()) {
            return Err(being_removed());
        }
        Ok(Self {
            inner: Arc::clone(inner),
            repo,
        })
    }
}

impl Drop for Removing {
    fn drop(&mut self) {
        lock(&self.inner.removing).remove(&self.repo);
    }
}

fn being_removed() -> ApiError {
    ApiError::new(
        ErrorCode::InvalidState,
        "The files of this repository are being deleted. Try again soon.",
    )
}

/// Handle of the download engine. Cheap to clone. The methods that are not async
/// may wait for the database: on an async thread, call them inside [`Queue::run`].
#[derive(Clone)]
pub struct Queue {
    inner: Arc<Inner>,
}

impl Queue {
    /// Recovers from a crash and starts the engine on the runtime `engine`. Request
    /// handlers must not run there: the engine blocks its threads on the database.
    pub fn start(
        db: Db,
        hub: HubClient,
        storage: Storage,
        engine: &Handle,
    ) -> Result<Self, StartError> {
        let recovered = db.reset_running_to_queued()?;
        if recovered > 0 {
            tracing::info!(recovered, "jobs return to the queue after a restart");
        }
        let inner = Arc::new(Inner {
            db,
            calls: CallThread::start()?,
            hub,
            storage,
            active: Mutex::default(),
            checked: Mutex::default(),
            check_turn: tokio::sync::Mutex::new(()),
            emit: Mutex::default(),
            events: broadcast::channel(EVENT_BUFFER).0,
            wake_scheduler: Notify::new(),
            wake_monitor: Notify::new(),
            wake_cleaner: Notify::new(),
            shutdown: CancellationToken::new(),
            tasks: Mutex::default(),
            folders: Arc::default(),
            placing: tokio::sync::Mutex::new(()),
            removing: Mutex::default(),
        });
        let tasks = vec![
            engine.spawn(schedule(Arc::clone(&inner))),
            engine.spawn(monitor(Arc::clone(&inner))),
            engine.spawn(clean(Arc::clone(&inner))),
        ];
        *lock(&inner.tasks) = tasks;
        Ok(Self { inner })
    }

    /// The storage functions (`test`, `initialize`, `check_root`).
    pub fn storage_ops(&self) -> &Storage {
        &self.inner.storage
    }

    pub fn subscribe(&self) -> broadcast::Receiver<Event> {
        self.inner.events.subscribe()
    }

    /// Runs `f` on the thread for database calls. When the future is dropped (the
    /// client went away), `f` runs completely or not at all.
    pub async fn run<T: Send + 'static>(
        &self,
        f: impl FnOnce(&Self) -> Result<T, ApiError> + Send + 'static,
    ) -> Result<T, ApiError> {
        let me = self.clone();
        self.inner.calls.run(move || f(&me)).await?
    }

    /// Creates a job pinned to the given commit, else to the current commit of the
    /// revision.
    pub async fn create(&self, request: CreateJob) -> Result<JobDetail, ApiError> {
        // Early, before the Hub. The folder is chosen again when the job is saved:
        // the settings may change in between.
        let kind = request.kind;
        self.run(move |q| q.inner.place(kind, "").map(drop)).await?;
        // With a commit the revision is only a label, but it is stored and shown.
        hub::validate_revision(&request.revision)?;
        let commit = request
            .commit
            .as_deref()
            .map(hub::parse_commit)
            .transpose()?;
        let info = self
            .inner
            .hub
            .model_info_fresh(
                request.kind,
                &request.model_id,
                commit.as_deref().unwrap_or(&request.revision),
            )
            .await?;
        if commit.is_some_and(|c| c != info.commit) {
            return Err(HubError::Unavailable(
                "Hugging Face answered with another commit.".to_owned(),
            )
            .into());
        }

        let invalid = |m: String| ApiError::new(ErrorCode::InvalidRequest, m);
        let wanted: Option<HashSet<&str>> = match &request.files {
            None => None,
            Some(list) if list.is_empty() => {
                return Err(invalid("Select at least one file.".to_owned()));
            }
            Some(list) => Some(list.iter().map(String::as_str).collect()),
        };
        let known: HashSet<&str> = info.files.iter().map(|f| f.path.as_str()).collect();
        if let Some(unknown) = wanted.iter().flatten().find(|p| !known.contains(**p)) {
            return Err(invalid(format!("There is no file {unknown:?}.")));
        }
        let mut files = Vec::new();
        for f in &info.files {
            if wanted
                .as_ref()
                .is_some_and(|w| !w.contains(f.path.as_str()))
            {
                continue;
            }
            check_repo_path(&f.path)?;
            files.push(NewFile {
                path: f.path.clone(),
                size: i64::try_from(f.size)
                    .map_err(|_| invalid(format!("{:?} is too large.", f.path)))?,
                blob_id: f.blob_id.clone(),
                sha256: f.sha256.clone(),
            });
        }
        if files.is_empty() {
            return Err(invalid("The repository has no files.".to_owned()));
        }
        check_clashes(&files)?;

        let mut job = NewJob {
            id: uuid::Uuid::new_v4().to_string(),
            kind: info.kind,
            model_id: info.id.clone(),
            revision: request.revision,
            commit: info.commit.clone(),
            root: String::new(),
            destination: String::new(),
            files,
        };
        // Not while a move checks, moves and updates one folder.
        let _placing = self.inner.placing.lock().await;
        self.run(move |q| {
            let (root, folder) = q.inner.place(job.kind, &job.model_id)?;
            check_repo_path(&folder)?;
            job.destination = format!("{}/{folder}", root.trim_end_matches('/'));
            job.root = root;
            if lock(&q.inner.removing).contains(&(job.kind, job.model_id.clone())) {
                return Err(being_removed());
            }
            q.inner.db.insert_job(&job)?;
            q.inner.emit_job(&job.id);
            q.inner.wake_scheduler.notify_one();
            q.get(&job.id)
        })
        .await
    }

    /// All jobs, newest first.
    pub fn list(&self) -> Result<Vec<Job>, ApiError> {
        let rows = self.inner.db.list_jobs()?;
        Ok(rows.into_iter().map(|r| self.inner.overlay(r)).collect())
    }

    pub fn get(&self, id: &str) -> Result<JobDetail, ApiError> {
        self.inner.detail(id)?.ok_or_else(ApiError::not_found)
    }

    /// Whether a later job replaced files of this one.
    pub(crate) fn replaced(&self, id: &str) -> Result<bool, ApiError> {
        Ok(self.inner.db.job_replaced(id)?)
    }

    /// The stored job, without its files and live numbers.
    pub(crate) fn get_row(&self, id: &str) -> Result<Option<JobRow>, ApiError> {
        Ok(self.inner.db.get_job(id)?)
    }

    pub fn pause(&self, id: &str) -> Result<Job, ApiError> {
        let from = [JobState::Queued, JobState::Running];
        self.change(id, &from, JobState::Paused)
    }

    pub fn resume(&self, id: &str) -> Result<Job, ApiError> {
        self.change(id, &[JobState::Paused], JobState::Queued)
    }

    pub fn retry(&self, id: &str) -> Result<Job, ApiError> {
        let applied = self.inner.db.retry_job(id)?;
        self.changed(id, applied)
    }

    /// Cancels a job. Its temporary folder is removed in the background.
    pub fn cancel(&self, id: &str) -> Result<Job, ApiError> {
        let from = [
            JobState::Queued,
            JobState::Running,
            JobState::Paused,
            JobState::Failed,
        ];
        self.change(id, &from, JobState::Cancelled)
    }

    /// Deletes a done, failed or cancelled job. Model files stay; the temporary
    /// folder is removed in the background.
    pub fn delete(&self, id: &str) -> Result<(), ApiError> {
        let inner = &self.inner;
        if !inner.db.delete_finished_job(id)? {
            return Err(self.refused(id)?);
        }
        {
            let _order = lock(&inner.emit);
            let _ = inner.events.send(Event::JobRemoved(id.to_owned()));
        }
        inner.wake_cleaner.notify_one();
        Ok(())
    }

    /// Deletes the files of a done job and then the job. It goes on when the client goes
    /// away. After an error the job is still there, so that the user can try again.
    pub async fn delete_with_files(&self, id: String) -> Result<RemoveReport, ApiError> {
        let me = self.clone();
        tokio::spawn(async move { me.remove_files(id).await })
            .await
            .map_err(ApiError::internal)?
    }

    async fn remove_files(&self, id: String) -> Result<RemoveReport, ApiError> {
        let inner = &self.inner;
        // No job is made and no folder moves between the look and the mark.
        let placing = inner.placing.lock().await;
        let job = id.clone();
        let plan = self
            .run(move |q| match q.inner.db.job_removal(&job)? {
                Some(plan) => Ok(plan),
                None => Err(q.refused(&job)?),
            })
            .await?;
        let _removing = Removing::start(inner, (plan.kind, plan.model_id))?;
        drop(placing);

        let folder = job_folder(&plan.root, &plan.destination)?.to_owned();
        let (root, files, needed) = (plan.root.clone(), plan.files, plan.needed);
        let removed = inner
            .storage
            .run_long(&id, &plan.root, &inner.shutdown, move |s, ctl| {
                s.remove_files(ctl, &root, &folder, &files, &needed)
            })
            .await;
        // Also after an error: some files may be gone.
        inner.wake_monitor.notify_one();
        let removed = removed.map_err(|e| {
            tracing::warn!(job = id, error = %e, "cannot delete the files of a job");
            ApiError::reading(e)
        })?;
        tracing::info!(
            job = id,
            files = removed.files,
            bytes = removed.bytes,
            "the files of a job are deleted"
        );
        self.run(move |q| match q.delete(&id) {
            // Someone removed the entry in the meantime.
            Err(e) if e.code == ErrorCode::NotFound => Ok(()),
            other => other,
        })
        .await?;
        Ok(RemoveReport {
            removed_files: removed.files,
            kept_files: removed.kept,
            freed_bytes: removed.bytes,
        })
    }

    /// A signal that ends long storage calls when the server stops.
    pub(crate) fn stopping(&self) -> &CancellationToken {
        &self.inner.shutdown
    }

    fn change(&self, id: &str, from: &[JobState], to: JobState) -> Result<Job, ApiError> {
        let applied = self
            .inner
            .db
            .set_job_state(id, from, &StateChange::to(to))?;
        // Decided by the change itself, not by the state read later: a resume in
        // between must not leave the old run going.
        if applied
            && matches!(to, JobState::Paused | JobState::Cancelled)
            && let Some(live) = self.inner.live_of(id)
        {
            live.stop.cancel();
        }
        self.changed(id, applied)
    }

    fn changed(&self, id: &str, applied: bool) -> Result<Job, ApiError> {
        let inner = &self.inner;
        if !applied {
            return Err(self.refused(id)?);
        }
        let row = inner.db.get_job(id)?.ok_or_else(ApiError::not_found)?;
        inner.emit_job(id);
        inner.wake_scheduler.notify_one();
        inner.wake_cleaner.notify_one();
        Ok(inner.overlay(row))
    }

    fn refused(&self, id: &str) -> Result<ApiError, ApiError> {
        Ok(match self.inner.db.get_job(id)? {
            None => ApiError::not_found(),
            Some(row) => ApiError::new(
                ErrorCode::InvalidState,
                format!(
                    "This is not possible while the job is {}.",
                    row.state.as_str()
                ),
            ),
        })
    }

    /// State of the configured storage. Never waits: it is the result of the last check.
    pub fn storage(&self) -> StorageStatus {
        self.inner.storage_status()
    }

    /// Checks the configured storage now (at most twice `probe_timeout`). Call after a
    /// settings change or an initialization.
    pub async fn refresh_storage(&self) -> Result<StorageStatus, ApiError> {
        self.inner.check_storage().await?;
        self.inner.wake_scheduler.notify_one();
        self.run(|q| Ok(q.storage())).await
    }

    /// A turn to change the folder settings. Refused while folders move, so that a
    /// move never sees the folders change under it.
    pub fn folder_turn(&self) -> Result<tokio::sync::OwnedMutexGuard<()>, ApiError> {
        Arc::clone(&self.inner.folders)
            .try_lock_owned()
            .map_err(|_| {
                ApiError::new(
                    ErrorCode::InvalidState,
                    "Datasets are being moved, or the folders are being changed. Try again soon.",
                )
            })
    }

    /// The folders that [`Queue::move_datasets`] would move now.
    pub fn datasets_elsewhere(&self) -> Result<usize, ApiError> {
        Ok(match self.inner.db.datasets_path()? {
            None => 0,
            Some(path) => {
                let folders = self.inner.db.dataset_folders(&path)?;
                folders.iter().filter(|f| !f.blocked).count()
            }
        })
    }

    /// Moves the folders of done and cancelled dataset jobs that are not in the dataset
    /// folder there, and points their jobs to the new place. One move at a time: a second
    /// one gets `invalid_state`. It goes on when the client goes away, so that a folder is
    /// never moved without its jobs.
    pub async fn move_datasets(&self) -> Result<MoveReport, ApiError> {
        let turn = self.folder_turn()?;
        let me = self.clone();
        tokio::spawn(async move {
            let _turn = turn;
            me.move_all().await
        })
        .await
        .map_err(ApiError::internal)?
    }

    async fn move_all(&self) -> Result<MoveReport, ApiError> {
        let root = self.run(|q| Ok(q.inner.db.datasets_path()?)).await?;
        let root = root.ok_or_else(|| {
            ApiError::new(
                ErrorCode::NotInitialized,
                "Set the dataset folder in the settings first.",
            )
        })?;
        self.inner.storage.probe(&root).await?;
        let path = root.clone();
        let folders = self
            .run(move |q| Ok(q.inner.db.dataset_folders(&path)?))
            .await?;
        let mut report = MoveReport::default();
        // After a storage call that hung, the others would only wait as long: they fail at once.
        let mut stalled = false;
        for folder in folders {
            if stalled {
                report.failed.push(MoveFailure {
                    model_id: folder.model_id,
                    message: StorageError::Stalled.to_string(),
                });
                continue;
            }
            if folder.blocked || !self.settled(&folder.jobs).await {
                report.skipped += 1;
                continue;
            }
            match self.move_one(&folder, &root).await {
                Ok(true) => report.moved += 1,
                Ok(false) => report.skipped += 1,
                Err(e) => {
                    stalled = e == StorageError::Stalled;
                    let message = e.to_string();
                    tracing::warn!(model = folder.model_id, message, "cannot move a dataset");
                    report.failed.push(MoveFailure {
                        model_id: folder.model_id,
                        message,
                    });
                }
            }
        }
        Ok(report)
    }

    /// Waits a little for the storage threads of jobs that just ended. `false` when
    /// some still run after that.
    async fn settled(&self, jobs: &[String]) -> bool {
        let end = Instant::now() + self.inner.storage.limits().probe_timeout;
        loop {
            let busy = jobs
                .iter()
                .any(|id| self.inner.live_of(id).is_some() || self.inner.storage.job_busy(id));
            if !busy {
                return true;
            }
            if Instant::now() >= end {
                return false;
            }
            tokio::time::sleep(BUSY_POLL).await;
        }
    }

    /// Moves one folder; `false` when a job started to use it in the meantime.
    async fn move_one(&self, folder: &DatasetFolder, root: &str) -> Result<bool, StorageError> {
        let from = job_folder(&folder.root, &folder.destination)?;
        check_repo_path(&folder.model_id)?;
        let db_error = |e: ApiError| StorageError::Failed(e.message);
        let _placing = self.inner.placing.lock().await;
        let destination = format!("{}/{}", root.trim_end_matches('/'), folder.model_id);
        let repo = (RepoKind::Dataset, folder.model_id.clone());
        if lock(&self.inner.removing).contains(&repo) {
            return Ok(false);
        }
        let (old, new) = (folder.destination.clone(), destination.clone());
        let in_use = self
            .run(move |q| Ok(q.inner.db.unfinished_at(&[&old, &new])?))
            .await
            .map_err(db_error)?;
        if in_use {
            return Ok(false);
        }
        // Already the same folder, seen from another root: only the jobs change.
        if destination != folder.destination {
            let moved = self
                .inner
                .storage
                .move_folder(&folder.root, from, root, &folder.model_id)
                .await?;
            match moved {
                Moved::Renamed => {}
                Moved::AlreadyThere => {
                    tracing::info!(model = folder.model_id, "the dataset was moved before");
                }
                Moved::Nothing => {
                    tracing::info!(model = folder.model_id, "the dataset has no folder");
                }
            }
        }
        let old = (folder.root.clone(), folder.destination.clone());
        let new = (root.to_owned(), destination);
        self.run(move |q| {
            let ids = q
                .inner
                .db
                .move_dataset_jobs((&old.0, &old.1), (&new.0, &new.1))?;
            for id in ids {
                q.inner.emit_job(&id);
            }
            Ok(())
        })
        .await
        .map_err(db_error)?;
        Ok(true)
    }

    /// Stops all work and saves the progress. Takes `Limits::shutdown` at most,
    /// even when the storage or the database hangs. What a hung database could not
    /// save is repaired at the next start, like after a crash.
    pub async fn shutdown(&self) {
        self.inner.shutdown.cancel();
        let tasks = std::mem::take(&mut *lock(&self.inner.tasks));
        let stopping: Vec<_> = tasks.iter().map(JoinHandle::abort_handle).collect();
        let all = futures_util::future::join_all(tasks);
        if tokio::time::timeout(self.inner.storage.limits().shutdown, all)
            .await
            .is_err()
        {
            tracing::warn!("the download engine did not stop in time");
            for task in stopping {
                task.abort();
            }
        }
    }
}

/// No file may need a directory where another file lies, neither in the model
/// folder nor, with its `.part` suffix, in the temporary folder.
fn check_clashes(files: &[NewFile]) -> Result<(), ApiError> {
    let mut paths = HashSet::new();
    for f in files {
        if !paths.insert(f.path.as_str()) {
            return Err(StorageError::InvalidPath(format!("Duplicate path {:?}.", f.path)).into());
        }
    }
    for f in files {
        for (i, _) in f.path.match_indices('/') {
            let dir = &f.path[..i];
            let temp = dir.strip_suffix(".part");
            if paths.contains(dir) || temp.is_some_and(|t| paths.contains(t)) {
                return Err(StorageError::InvalidPath(format!(
                    "{dir:?} is both a file and a folder."
                ))
                .into());
            }
        }
    }
    Ok(())
}

impl Inner {
    /// Root and folder below it of a new job, from the folder settings now. A dataset
    /// goes to the dataset folder when there is one.
    fn place(&self, kind: RepoKind, id: &str) -> Result<(String, String), ApiError> {
        let datasets = self.db.datasets_path()?;
        let datasets = datasets.filter(|_| kind == RepoKind::Dataset);
        let folder = match datasets {
            Some(_) => id.to_owned(),
            None => repo_dirs(kind, id).collect::<Vec<_>>().join("/"),
        };
        let root = match datasets {
            Some(d) => d,
            None => self.db.download_path()?.ok_or_else(|| {
                ApiError::new(
                    ErrorCode::NotInitialized,
                    "Set the download folder in the settings first.",
                )
            })?,
        };
        Ok((root, folder))
    }

    fn live_of(&self, id: &str) -> Option<Arc<Live>> {
        lock(&self.active)
            .as_ref()
            .filter(|l| l.job_id == id)
            .cloned()
    }

    /// Adds the live numbers to a stored job.
    fn overlay(&self, row: JobRow) -> Job {
        let mut job = Job {
            row,
            speed_bps: 0,
            eta_seconds: None,
        };
        let Some(live) = self.live_of(&job.row.id) else {
            return job;
        };
        let view = live.view(&self.storage);
        job.row.done_bytes = i64::try_from(view.done).unwrap_or(i64::MAX);
        job.row.files_done = i64::try_from(view.files_done).unwrap_or(i64::MAX);
        if job.row.state == JobState::Running {
            job.row.wait_reason = view.wait;
            let speed = *lock(&live.speed);
            job.speed_bps = speed as u64;
            if job.speed_bps > 0 {
                let left = (job.row.total_bytes - job.row.done_bytes).max(0);
                job.eta_seconds = Some((left as f64 / speed).ceil() as u64);
            }
        }
        job
    }

    fn detail(&self, id: &str) -> Result<Option<JobDetail>, DbError> {
        let Some(JobDetailRow { job, mut files }) = self.db.get_job_detail(id)? else {
            return Ok(None);
        };
        // A stopped job has no files in work, even while its workers still end.
        let running = job.state == JobState::Running;
        if let Some(live) = self.live_of(id) {
            for (file, (_, now)) in files.iter_mut().zip(&live.files) {
                file.done_bytes =
                    i64::try_from(now.done.load(Ordering::Relaxed)).unwrap_or(i64::MAX);
                if running {
                    file.state = now.status().0;
                    file.checked_bytes = now
                        .checked()
                        .filter(|_| file.state == FileState::Verifying)
                        .map(|c| i64::try_from(c).unwrap_or(i64::MAX));
                }
            }
        }
        Ok(Some(JobDetail {
            job: self.overlay(job),
            files,
        }))
    }

    /// Sends the current state of a job to all listeners.
    fn emit_job(&self, id: &str) {
        let _order = lock(&self.emit);
        match self.detail(id) {
            Ok(Some(detail)) => {
                let _ = self.events.send(Event::Job(Arc::new(detail)));
            }
            Ok(None) => {}
            Err(e) => tracing::error!(error = %e, "cannot read a job"),
        }
    }

    fn storage_status(&self) -> StorageStatus {
        let mut status = StorageStatus {
            state: StorageState::NotConfigured,
            path: None,
            free_bytes: None,
            total_bytes: None,
            reserve_bytes: self.storage.limits().reserve_bytes,
            message: None,
        };
        let path = match self.db.download_path() {
            Ok(Some(p)) => p,
            Ok(None) => return status,
            Err(e) => {
                tracing::error!(error = %e, "cannot read the settings");
                status.state = StorageState::Unavailable;
                return status;
            }
        };
        let checked = lock(&self.checked).clone();
        let error = match checked {
            Some((p, Ok(space))) if p == path => {
                status.free_bytes = Some(space.free_bytes);
                status.total_bytes = Some(space.total_bytes);
                status.state = StorageState::Ok;
                None
            }
            Some((p, Err(e))) if p == path => {
                status.state = match e {
                    StorageError::Stalled => StorageState::Stalled,
                    StorageError::NotInitialized => StorageState::NotInitialized,
                    _ => StorageState::Unavailable,
                };
                Some(e.to_string())
            }
            _ => {
                status.state = StorageState::Unavailable;
                Some("The storage was not checked yet.".to_owned())
            }
        };
        status.message = error;
        if self.storage.stalled(&path) {
            status.state = StorageState::Stalled;
            status.message = Some(StorageError::Stalled.to_string());
        }
        status.path = Some(path);
        status
    }

    fn emit_storage_if_changed(&self) {
        let mut last = lock(&self.emit);
        let status = self.storage_status();
        if last.as_ref() != Some(&status) {
            *last = Some(status.clone());
            let _ = self.events.send(Event::Storage(status));
        }
    }

    /// One at a time: an older result must not replace a newer one.
    async fn check_storage(self: &Arc<Self>) -> Result<(), ApiError> {
        let _turn = self.check_turn.lock().await;
        let me = Arc::clone(self);
        match self.calls.run(move || me.db.download_path()).await? {
            Ok(Some(path)) => {
                let result = self.storage.probe(&path).await;
                *lock(&self.checked) = Some((path, result));
            }
            Ok(None) => *lock(&self.checked) = None,
            Err(e) => tracing::error!(error = %e, "cannot read the settings"),
        }
        let me = Arc::clone(self);
        self.calls.run(move || me.emit_storage_if_changed()).await
    }

    /// Records why a queued job cannot start.
    fn set_queued_wait(&self, job: &JobRow, reason: WaitReason) -> Result<(), DbError> {
        if job.wait_reason != Some(reason) {
            let change = StateChange::to(JobState::Queued).with_wait(reason);
            if self
                .db
                .set_job_state(&job.id, &[JobState::Queued], &change)?
            {
                self.emit_job(&job.id);
            }
        }
        Ok(())
    }

    /// The oldest queued job that can start, or when to look again.
    async fn pick(
        &self,
        retry_at: &mut HashMap<String, Instant>,
    ) -> Result<Result<JobRow, Option<Duration>>, DbError> {
        let mut again: Option<Duration> = None;
        let mut look_again = |after: Duration| {
            again = Some(again.map_or(after, |a| a.min(after)));
        };
        for job in self.db.queued_jobs()? {
            // Threads of an earlier run may still write to this storage.
            if self.storage.root_busy(&job.root) {
                if self.storage.stalled(&job.root) {
                    self.set_queued_wait(&job, WaitReason::StorageStalled)?;
                }
                look_again(BUSY_POLL);
                continue;
            }
            let wait = retry_at
                .get(&job.root)
                .map(|t| t.saturating_duration_since(Instant::now()))
                .filter(|d| !d.is_zero());
            if let Some(wait) = wait {
                look_again(wait);
                continue;
            }
            let reason = match self.storage.probe(&job.root).await {
                Ok(_) => return Ok(Ok(job)),
                Err(StorageError::Stalled) => WaitReason::StorageStalled,
                Err(e) => match Outcome::from(e) {
                    Outcome::Failed { code, message } => {
                        self.finish(&job.id, JobState::Queued, code, message)?;
                        continue;
                    }
                    _ => WaitReason::StorageUnavailable,
                },
            };
            self.set_queued_wait(&job, reason)?;
            let retry = self.storage.limits().storage_retry;
            retry_at.insert(job.root, Instant::now() + retry);
            look_again(retry);
        }
        Ok(Err(again))
    }

    fn finish(
        &self,
        id: &str,
        from: JobState,
        code: String,
        message: String,
    ) -> Result<(), DbError> {
        tracing::warn!(job = id, code, message, "job failed");
        let change = StateChange::to(JobState::Failed).with_error(code, message);
        if self.db.set_job_state(id, &[from], &change)? {
            self.emit_job(id);
        }
        Ok(())
    }

    /// Runs one job from start to end.
    async fn run(
        self: &Arc<Self>,
        job: JobRow,
        retry_at: &mut HashMap<String, Instant>,
    ) -> Result<(), DbError> {
        let files = self.db.job_files(&job.id)?;
        let live = Arc::new(Live {
            job_id: job.id.clone(),
            root: job.root.clone(),
            stop: self.shutdown.child_token(),
            files: files
                .into_iter()
                .map(|f| {
                    let live = Arc::new(LiveFile::new(&f));
                    (f, live)
                })
                .collect(),
            speed: Mutex::new(0.0),
        });
        // Registered before the state changes, so that a pause right after the
        // change finds the token to cancel.
        *lock(&self.active) = Some(Arc::clone(&live));
        let started = self.db.set_job_state(
            &job.id,
            &[JobState::Queued],
            &StateChange::to(JobState::Running),
        );
        if !matches!(started, Ok(true)) {
            *lock(&self.active) = None;
            return started.map(drop);
        }
        self.emit_job(&job.id);

        let mut workers = JoinSet::new();
        let outcome = tokio::select! {
            biased;
            () = live.stop.cancelled() => Outcome::Stopped,
            outcome = self.work(&job, &live, &mut workers) => outcome,
            () = self.watch(&live) => Outcome::Stopped,
        };
        // A stop ends the storage calls at once, with an error. On another thread that
        // error can end the work in the same poll that found no stop yet.
        let outcome = match outcome {
            Outcome::Unavailable(_) | Outcome::Failed { .. } if live.stop.is_cancelled() => {
                Outcome::Stopped
            }
            outcome => outcome,
        };
        // After this no worker is left that could open a new storage thread.
        workers.shutdown().await;
        self.db.save_progress(&job.id, &live.progress())?;

        let running = [JobState::Running];
        match outcome {
            Outcome::Done => {
                let change = StateChange::to(JobState::Done);
                self.db.set_job_state(&job.id, &running, &change)?
            }
            // After a pause or cancel the state is no longer running; this is
            // for a shutdown, and for a resume that came before the start.
            Outcome::Stopped => {
                let change = StateChange::to(JobState::Queued);
                self.db.set_job_state(&job.id, &running, &change)?
            }
            Outcome::Unavailable(message) => {
                tracing::warn!(job = job.id, message, "job waits for the storage");
                let retry = self.storage.limits().storage_retry;
                retry_at.insert(job.root.clone(), Instant::now() + retry);
                let change =
                    StateChange::to(JobState::Queued).with_wait(WaitReason::StorageUnavailable);
                self.db.set_job_state(&job.id, &running, &change)?
            }
            Outcome::Failed { code, message } => {
                tracing::warn!(job = job.id, code, message, "job failed");
                let change = StateChange::to(JobState::Failed).with_error(code, message);
                self.db.set_job_state(&job.id, &running, &change)?
            }
        };
        *lock(&self.active) = None;
        self.emit_job(&job.id);
        self.wake_monitor.notify_one();
        self.wake_cleaner.notify_one();
        Ok(())
    }

    async fn work(
        self: &Arc<Self>,
        job: &JobRow,
        live: &Arc<Live>,
        workers: &mut JoinSet<(usize, Result<FileDone, FileError>)>,
    ) -> Outcome {
        match self.start_check(job, live).await {
            Ok(todo) => match self.transfer(job, live, todo, workers).await {
                Ok(()) => Outcome::Done,
                Err(outcome) => outcome,
            },
            Err(outcome) => outcome,
        }
    }

    /// Finds out what is already there. Returns the files that need work.
    async fn start_check(&self, job: &JobRow, live: &Live) -> Result<Vec<usize>, Outcome> {
        let rows: Vec<FileRow> = live.files.iter().map(|(r, _)| r.clone()).collect();
        let folder = job_folder(&job.root, &job.destination)?.to_owned();
        let disk = self.storage.open_disk(&job.id, &job.root, &live.stop, ())?;
        let (storage, root, id) = (self.storage.clone(), job.root.clone(), job.id.clone());
        let found = disk
            .run(move |(), ctl| download::start_check(&storage, ctl, &root, &id, &folder, &rows))
            .await?;
        let mut todo = Vec::new();
        for (i, ((row, file), found)) in live.files.iter().zip(found).enumerate() {
            let finished = matches!(row.state, FileState::Done | FileState::Skipped);
            match found {
                // Verified in an earlier run of this job and still there.
                Found::Final if finished => continue,
                Found::Final | Found::Nothing => file.done.store(0, Ordering::Relaxed),
                Found::Part(have) => file.done.store(have, Ordering::Relaxed),
            }
            if row.state != FileState::Pending {
                self.db
                    .set_file_state(&job.id, &row.path, FileState::Pending, None)?;
                file.set_state(FileState::Pending);
            }
            todo.push(i);
        }
        Ok(todo)
    }

    async fn transfer(
        self: &Arc<Self>,
        job: &JobRow,
        live: &Arc<Live>,
        todo: Vec<usize>,
        workers: &mut JoinSet<(usize, Result<FileDone, FileError>)>,
    ) -> Result<(), Outcome> {
        let mut todo = todo.into_iter().peekable();
        let folder = job_folder(&job.root, &job.destination)?;
        loop {
            // Read each time, so that a changed setting applies at once.
            let parallel = self.db.parallel_files()?.clamp(1, MAX_PARALLEL_FILES);
            while workers.len() < parallel as usize
                && let Some(i) = todo.next()
            {
                let (row, file) = &live.files[i];
                let file_job = FileJob {
                    storage: self.storage.clone(),
                    hub: self.hub.clone(),
                    job_id: job.id.clone(),
                    root: job.root.clone(),
                    folder: folder.to_owned(),
                    kind: job.kind,
                    model_id: job.model_id.clone(),
                    commit: job.commit.clone(),
                    file: row.clone(),
                    live: Arc::clone(file),
                    stop: live.stop.clone(),
                };
                workers.spawn(async move { (i, download::download_file(file_job).await) });
            }
            let Some(ended) = workers.join_next().await else {
                return Ok(());
            };
            let (i, result) = ended.map_err(|e| {
                tracing::error!(error = %e, "a download task crashed");
                FileError::failed("internal", "Internal error.")
            })?;
            let (row, file) = &live.files[i];
            match result {
                Ok(done) => {
                    let state = if done.skipped {
                        FileState::Skipped
                    } else {
                        FileState::Done
                    };
                    self.db.set_file_done_bytes(&job.id, &row.path, row.size)?;
                    if row.sha256.is_none() {
                        self.db.set_file_sha256(&job.id, &row.path, &done.sha256)?;
                    }
                    self.db.set_file_state(&job.id, &row.path, state, None)?;
                    file.set_state(state);
                }
                // The error of a call that the stop ended is not the file's.
                Err(_) if live.stop.is_cancelled() => return Err(Outcome::Stopped),
                Err(e) => {
                    if let FileError::Failed { message, .. } = &e {
                        let failed = FileState::Failed;
                        self.db
                            .set_file_state(&job.id, &row.path, failed, Some(message))?;
                        file.set_state(failed);
                    }
                    return Err(e.into());
                }
            }
        }
    }

    /// Measures the speed, sends progress events and saves the progress now and then.
    async fn watch(&self, live: &Live) {
        let limits = self.storage.limits();
        let mut last = live.view(&self.storage);
        let mut last_saved = Instant::now();
        let mut last_tick = Instant::now();
        let mut last_speed = 0;
        let mut last_sent = Instant::now();
        let mut unsent = false;
        let intervals = (1 + live.files.len() / FILES_PER_INTERVAL).min(MAX_INTERVALS);
        // Half an interval less, so that a timer that is early by a little still counts.
        let pause = limits.progress_interval.mul_f64(intervals as f64 - 0.5);
        loop {
            tokio::time::sleep(limits.progress_interval).await;
            let view = live.view(&self.storage);
            let elapsed = last_tick.elapsed().as_secs_f64().max(0.001);
            last_tick = Instant::now();
            let now = view.received.saturating_sub(last.received) as f64 / elapsed;
            let speed = {
                let mut speed = lock(&live.speed);
                *speed = if *speed == 0.0 {
                    now
                } else {
                    *speed * 0.7 + now * 0.3
                };
                if *speed < 1.0 {
                    *speed = 0.0;
                }
                *speed as u64
            };
            let stall_changed = (view.wait == Some(WaitReason::StorageStalled))
                != (last.wait == Some(WaitReason::StorageStalled));
            if stall_changed {
                self.emit_storage_if_changed();
                self.wake_monitor.notify_one();
            }
            unsent |= view != last || speed != last_speed;
            // Why a job waits is shown at once.
            if unsent && (view.wait != last.wait || last_sent.elapsed() >= pause) {
                self.emit_job(&live.job_id);
                last_sent = Instant::now();
                unsent = false;
            }
            if view.done != last.done && last_saved.elapsed() >= limits.persist_interval {
                last_saved = Instant::now();
                if let Err(e) = self.db.save_progress(&live.job_id, &live.progress()) {
                    tracing::error!(error = %e, "cannot save the progress");
                }
            }
            last = view;
            last_speed = speed;
        }
    }
}

async fn schedule(inner: Arc<Inner>) {
    // Roots that were unavailable, with the time of the next try.
    let mut retry_at = HashMap::new();
    // After a database error the last job may still be marked as running.
    let mut recover = false;
    while !inner.shutdown.is_cancelled() {
        if recover {
            recover = inner.db.reset_running_to_queued().is_err();
        }
        let picked = tokio::select! {
            () = inner.shutdown.cancelled() => return,
            p = inner.pick(&mut retry_at) => p,
        };
        let pause = match picked {
            Ok(Ok(job)) => match inner.run(job, &mut retry_at).await {
                Ok(()) => continue,
                Err(e) => Err(e),
            },
            Ok(Err(again)) => Ok(again),
            Err(e) => Err(e),
        };
        let again = pause.unwrap_or_else(|e| {
            tracing::error!(error = %e, "database error in the scheduler");
            *lock(&inner.active) = None;
            recover = true;
            Some(Duration::from_secs(1))
        });
        let timer = async {
            match again {
                Some(d) => tokio::time::sleep(d).await,
                None => std::future::pending().await,
            }
        };
        tokio::select! {
            () = inner.shutdown.cancelled() => return,
            () = inner.wake_scheduler.notified() => {}
            () = timer => {}
        }
    }
}

/// Keeps the state of the configured storage fresh.
async fn monitor(inner: Arc<Inner>) {
    let interval = inner.storage.limits().probe_interval;
    let work = async {
        loop {
            // An error is already in the log.
            let _ = inner.check_storage().await;
            tokio::select! {
                () = tokio::time::sleep(interval) => {}
                () = inner.wake_monitor.notified() => {}
            }
        }
    };
    tokio::select! {
        () = inner.shutdown.cancelled() => {}
        () = work => {}
    }
}

/// Removes temporary folders of done, cancelled and deleted jobs, after the last
/// storage thread of the job has ended. What fails is tried again later.
async fn clean(inner: Arc<Inner>) {
    // Roots where a removal failed, with the time of the next try.
    let mut retry_at = HashMap::new();
    let work = async {
        loop {
            let after = clean_once(&inner, &mut retry_at).await.unwrap_or_else(|e| {
                tracing::error!(error = %e, "cannot read the cleanup list");
                Some(CLEANUP_RETRY)
            });
            let timer = async {
                match after {
                    Some(d) => tokio::time::sleep(d).await,
                    None => std::future::pending().await,
                }
            };
            tokio::select! {
                () = timer => {}
                () = inner.wake_cleaner.notified() => {}
            }
        }
    };
    tokio::select! {
        () = inner.shutdown.cancelled() => {}
        () = work => {}
    }
}

/// Returns when to look again; `None` when nothing is left to do.
async fn clean_once(
    inner: &Inner,
    retry_at: &mut HashMap<String, Instant>,
) -> Result<Option<Duration>, DbError> {
    let retry = CLEANUP_RETRY.min(inner.storage.limits().storage_retry.saturating_mul(2));
    let mut again: Option<Duration> = None;
    let mut look_again = |after: Duration| {
        again = Some(again.map_or(after, |a| a.min(after)));
    };
    for (job_id, root) in inner.db.pending_cleanups()? {
        if inner.live_of(&job_id).is_some() || inner.storage.job_busy(&job_id) {
            look_again(BUSY_POLL);
            continue;
        }
        let wait = retry_at
            .get(&root)
            .map(|t| t.saturating_duration_since(Instant::now()))
            .filter(|d| !d.is_zero());
        if let Some(wait) = wait {
            look_again(wait);
            continue;
        }
        match inner.storage.remove_job_dir(&root, &job_id).await {
            Ok(()) => inner.db.cleanup_done(&job_id)?,
            Err(e) => {
                tracing::warn!(job = job_id, error = %e, "cannot remove a temporary folder yet");
                retry_at.insert(root, Instant::now() + retry);
                look_again(retry);
            }
        }
    }
    Ok(again)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn files(paths: &[&str]) -> Vec<NewFile> {
        paths
            .iter()
            .map(|p| NewFile {
                path: (*p).to_owned(),
                size: 1,
                blob_id: String::new(),
                sha256: None,
            })
            .collect()
    }

    #[test]
    fn clashing_paths_are_found() {
        assert!(check_clashes(&files(&["a", "b/c", "b/d", "ab/c", "a.part"])).is_ok());
        for bad in [
            &["a", "a"][..],
            &["a", "a/b"],
            &["x/a/b/c", "x/a"],
            &["a", "a.part/b"],
        ] {
            assert!(check_clashes(&files(bad)).is_err(), "{bad:?}");
        }
    }
}
