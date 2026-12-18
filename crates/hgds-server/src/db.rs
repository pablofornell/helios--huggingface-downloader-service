//! SQLite persistence: settings, jobs and per-file state.
//!
//! One connection behind a mutex. Every method locks, runs and unlocks before
//! returning, so the lock can never be held across an `.await`. The database
//! must live on local disk (WAL does not work over NFS).
//!
//! Any method can block for seconds on a busy disk: never call one on an async
//! thread that serves requests (see `Queue::run`).
//!
//! A commit does not wait for the disk (`synchronous = NORMAL`). A power cut can
//! lose the last changes, always from the end, never in the middle. What was lost
//! must not matter for the files: see [`Db::set_job_state`].

use std::collections::{HashMap, HashSet};
use std::fs::{self, OpenOptions, Permissions};
use std::io;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use rusqlite::config::DbConfig;
use rusqlite::types::{FromSql, FromSqlError, FromSqlResult, ToSql, ToSqlOutput, ValueRef};
use rusqlite::{Connection, OptionalExtension, Row, params};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

pub const DEFAULT_PARALLEL_FILES: u32 = 3;

const KEY_DOWNLOAD_PATH: &str = "download_path";
const KEY_DATASETS_PATH: &str = "datasets_path";
const KEY_PARALLEL_FILES: &str = "parallel_files";
const KEY_ACCESS_PROFILE: &str = "access_profile";

/// Each entry upgrades the schema by one `user_version`. Never edit an entry
/// that has shipped; append a new one.
const MIGRATIONS: &[&str] = &[
    "
    CREATE TABLE settings (
        key   TEXT PRIMARY KEY NOT NULL,
        value TEXT NOT NULL
    ) WITHOUT ROWID;

    CREATE TABLE jobs (
        seq           INTEGER PRIMARY KEY AUTOINCREMENT,
        id            TEXT NOT NULL UNIQUE,
        model_id      TEXT NOT NULL,
        revision      TEXT NOT NULL,
        commit_hash   TEXT NOT NULL,
        root          TEXT NOT NULL,
        destination   TEXT NOT NULL,
        state         TEXT NOT NULL
            CHECK (state IN ('queued','running','paused','done','failed','cancelled')),
        wait_reason   TEXT
            CHECK (wait_reason IS NULL OR wait_reason IN
                ('storage_unavailable','storage_stalled','hf_rate_limited','network_retry')),
        error_code    TEXT,
        error_message TEXT,
        created_at    TEXT NOT NULL,
        started_at    TEXT,
        finished_at   TEXT
    );

    -- At most one unfinished job per model and root. A failed job still counts:
    -- it can be retried, so a second job for the same destination must not exist.
    CREATE UNIQUE INDEX jobs_one_unfinished ON jobs (model_id, root)
        WHERE state IN ('queued','running','paused','failed');

    CREATE TABLE job_files (
        job_id     TEXT NOT NULL REFERENCES jobs (id) ON DELETE CASCADE,
        path       TEXT NOT NULL,
        size       INTEGER NOT NULL CHECK (size >= 0),
        blob_id    TEXT NOT NULL,
        sha256     TEXT,
        state      TEXT NOT NULL DEFAULT 'pending'
            CHECK (state IN ('pending','downloading','verifying','done','skipped','failed')),
        done_bytes INTEGER NOT NULL DEFAULT 0 CHECK (done_bytes >= 0),
        error      TEXT,
        PRIMARY KEY (job_id, path)
    ) WITHOUT ROWID;
    ",
    // Temporary folders that must be removed. Kept apart from `jobs` so that
    // the removal survives a crash, a hung storage and the job's own deletion.
    "
    CREATE TABLE cleanups (
        job_id TEXT PRIMARY KEY NOT NULL,
        root   TEXT NOT NULL
    ) WITHOUT ROWID;
    ",
    // A model and a dataset can have the same id.
    "
    ALTER TABLE jobs ADD COLUMN kind TEXT NOT NULL DEFAULT 'model'
        CHECK (kind IN ('model','dataset'));
    DROP INDEX jobs_one_unfinished;
    CREATE UNIQUE INDEX jobs_one_unfinished ON jobs (kind, model_id, root)
        WHERE state IN ('queued','running','paused','failed');
    ",
];

#[derive(Debug, thiserror::Error)]
pub enum DbError {
    #[error("database error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("cannot make the database private: {0}")]
    Private(#[from] io::Error),
    #[error("an unfinished job for this repository and root already exists")]
    DuplicateJob,
    #[error("database schema version {found} is newer than this build supports ({supported})")]
    TooNew { found: u32, supported: u32 },
}

/// Declares a string-backed enum stored as TEXT and serialized in snake_case.
macro_rules! text_enum {
    ($(#[$meta:meta])* $name:ident {
        $($(#[$default:meta])* $variant:ident => $text:literal),+ $(,)?
    }) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
        pub enum $name {
            $(
                $(#[$default])*
                #[serde(rename = $text)]
                $variant,
            )+
        }

        impl $name {
            pub fn as_str(self) -> &'static str {
                match self { $(Self::$variant => $text),+ }
            }
        }

        impl std::str::FromStr for $name {
            type Err = ();
            fn from_str(s: &str) -> Result<Self, ()> {
                match s { $($text => Ok(Self::$variant),)+ _ => Err(()) }
            }
        }

        impl ToSql for $name {
            fn to_sql(&self) -> rusqlite::Result<ToSqlOutput<'_>> {
                Ok(ToSqlOutput::from(self.as_str()))
            }
        }

        impl FromSql for $name {
            fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
                value.as_str()?.parse().map_err(|()| FromSqlError::InvalidType)
            }
        }
    };
}

text_enum!(
    /// What a repository on the Hub is. An id is unique only together with it.
    #[derive(Default, Deserialize, Hash)]
    RepoKind {
        #[default]
        Model => "model",
        Dataset => "dataset",
    }
);

text_enum!(JobState {
    Queued => "queued",
    Running => "running",
    Paused => "paused",
    Done => "done",
    Failed => "failed",
    Cancelled => "cancelled",
});

impl JobState {
    /// States that block a second job for the same repository and root.
    pub fn is_unfinished(self) -> bool {
        matches!(
            self,
            Self::Queued | Self::Running | Self::Paused | Self::Failed
        )
    }
}

text_enum!(WaitReason {
    StorageUnavailable => "storage_unavailable",
    StorageStalled => "storage_stalled",
    HfRateLimited => "hf_rate_limited",
    NetworkRetry => "network_retry",
});

text_enum!(FileState {
    Pending => "pending",
    Downloading => "downloading",
    Verifying => "verifying",
    Done => "done",
    Skipped => "skipped",
    Failed => "failed",
});

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct JobError {
    pub code: String,
    pub message: String,
}

/// A job as stored, with byte and file totals computed from its files.
/// `speed_bps` and `eta_seconds` are live values the queue adds itself.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct JobRow {
    pub id: String,
    pub kind: RepoKind,
    pub model_id: String,
    pub revision: String,
    pub commit: String,
    pub root: String,
    pub destination: String,
    pub state: JobState,
    pub wait_reason: Option<WaitReason>,
    pub error: Option<JobError>,
    pub total_bytes: i64,
    pub done_bytes: i64,
    pub file_count: i64,
    pub files_done: i64,
    /// Files whose name ends in `.parquet` or `.pq`, whatever their state:
    /// the Library shows the data preview only when this is above zero.
    pub parquet_count: i64,
    pub created_at: String,
    pub started_at: Option<String>,
    pub finished_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FileRow {
    pub path: String,
    pub size: i64,
    pub done_bytes: i64,
    pub state: FileState,
    pub error: Option<String>,
    /// Git blob sha1 from the Hub; internal, not part of the API.
    #[serde(skip_serializing)]
    pub blob_id: String,
    /// Known up front for LFS files, filled in after download for the others.
    #[serde(skip_serializing)]
    pub sha256: Option<String>,
    /// While a `verifying` file is read whole for its check: the bytes read so far.
    /// Live only, never stored; absent from the API otherwise.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub checked_bytes: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct JobDetailRow {
    #[serde(flatten)]
    pub job: JobRow,
    pub files: Vec<FileRow>,
}

#[derive(Debug, Clone)]
pub struct NewFile {
    pub path: String,
    pub size: i64,
    pub blob_id: String,
    pub sha256: Option<String>,
}

/// The folder of some finished dataset jobs, outside the dataset folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DatasetFolder {
    pub model_id: String,
    pub root: String,
    pub destination: String,
    /// The done and cancelled jobs in it, oldest first.
    pub jobs: Vec<String>,
    /// An unfinished job uses this folder or the one it would move to.
    pub blocked: bool,
}

/// The files to delete with a finished job.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JobRemoval {
    pub kind: RepoKind,
    pub model_id: String,
    pub root: String,
    pub destination: String,
    /// Sorted.
    pub files: Vec<String>,
    /// The files that other jobs need, by the folder of those jobs.
    pub needed: HashMap<String, HashSet<String>>,
}

#[derive(Debug, Clone)]
pub struct NewJob {
    pub id: String,
    pub kind: RepoKind,
    pub model_id: String,
    pub revision: String,
    pub commit: String,
    pub root: String,
    pub destination: String,
    pub files: Vec<NewFile>,
}

/// Target of a job state change.
#[derive(Debug, Clone)]
pub struct StateChange {
    pub to: JobState,
    pub wait_reason: Option<WaitReason>,
    pub error: Option<JobError>,
}

impl StateChange {
    pub fn to(state: JobState) -> Self {
        Self {
            to: state,
            wait_reason: None,
            error: None,
        }
    }

    pub fn with_wait(mut self, reason: WaitReason) -> Self {
        self.wait_reason = Some(reason);
        self
    }

    pub fn with_error(mut self, code: impl Into<String>, message: impl Into<String>) -> Self {
        self.error = Some(JobError {
            code: code.into(),
            message: message.into(),
        });
        self
    }
}

/// Current time as an RFC 3339 UTC string with second precision.
pub fn now_rfc3339() -> String {
    let now = OffsetDateTime::now_utc();
    now.replace_nanosecond(0)
        .unwrap_or(now)
        .format(&Rfc3339)
        .unwrap_or_else(|_| "1970-01-01T00:00:00Z".to_owned())
}

const JOB_SELECT: &str = "
    SELECT j.id, j.model_id, j.revision, j.commit_hash, j.root, j.destination, j.state,
           j.wait_reason, j.error_code, j.error_message, j.created_at, j.started_at, j.finished_at,
           COALESCE((SELECT SUM(size) FROM job_files f WHERE f.job_id = j.id), 0),
           COALESCE((SELECT SUM(done_bytes) FROM job_files f WHERE f.job_id = j.id), 0),
           (SELECT COUNT(*) FROM job_files f WHERE f.job_id = j.id),
           (SELECT COUNT(*) FROM job_files f WHERE f.job_id = j.id AND f.state IN ('done','skipped')),
           j.kind,
           (SELECT COUNT(*) FROM job_files f
             WHERE f.job_id = j.id AND (lower(f.path) LIKE '%.parquet' OR lower(f.path) LIKE '%.pq'))
    FROM jobs j";

fn job_from_row(row: &Row<'_>) -> rusqlite::Result<JobRow> {
    let error = match (
        row.get::<_, Option<String>>(8)?,
        row.get::<_, Option<String>>(9)?,
    ) {
        (Some(code), message) => Some(JobError {
            code,
            message: message.unwrap_or_default(),
        }),
        _ => None,
    };
    Ok(JobRow {
        id: row.get(0)?,
        model_id: row.get(1)?,
        revision: row.get(2)?,
        commit: row.get(3)?,
        root: row.get(4)?,
        destination: row.get(5)?,
        state: row.get(6)?,
        wait_reason: row.get(7)?,
        error,
        created_at: row.get(10)?,
        started_at: row.get(11)?,
        finished_at: row.get(12)?,
        total_bytes: row.get(13)?,
        done_bytes: row.get(14)?,
        file_count: row.get(15)?,
        files_done: row.get(16)?,
        kind: row.get(17)?,
        parquet_count: row.get(18)?,
    })
}

fn file_from_row(row: &Row<'_>) -> rusqlite::Result<FileRow> {
    Ok(FileRow {
        path: row.get(0)?,
        size: row.get(1)?,
        done_bytes: row.get(2)?,
        state: row.get(3)?,
        error: row.get(4)?,
        blob_id: row.get(5)?,
        sha256: row.get(6)?,
        checked_bytes: None,
    })
}

fn is_unfinished_violation(e: &rusqlite::Error) -> bool {
    matches!(
        e,
        rusqlite::Error::SqliteFailure(err, Some(msg))
            if err.extended_code == rusqlite::ffi::SQLITE_CONSTRAINT_UNIQUE
                && msg.contains("jobs.model_id")
    )
}

/// Runs inside every database call, while the database is locked. May block, like
/// a slow disk.
pub type DbHook = Arc<dyn Fn() + Send + Sync>;

/// Shared database handle. Clone it freely.
#[derive(Clone)]
pub struct Db {
    conn: Arc<Mutex<Connection>>,
    hook: Option<DbHook>,
}

impl Db {
    /// Opens (creating if needed) the database and migrates it to the latest schema.
    pub fn open(path: &Path) -> Result<Self, DbError> {
        Self::open_with(path, None)
    }

    /// Like [`Db::open`], with a hook for tests.
    pub fn open_with(path: &Path, hook: Option<DbHook>) -> Result<Self, DbError> {
        make_private(path)?;
        let mut conn = Connection::open(path)?;
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        conn.pragma_update(None, "foreign_keys", true)?;
        // journal_mode returns a row, so it cannot go through execute.
        conn.query_row("PRAGMA journal_mode = WAL", [], |r| r.get::<_, String>(0))?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        // Closing must not wait for the disk: the next start reads the WAL.
        conn.set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)?;
        migrate(&mut conn)?;
        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
            hook,
        })
    }

    fn lock(&self) -> MutexGuard<'_, Connection> {
        // A panic while holding the lock leaves SQLite itself consistent
        // (open transactions roll back on drop), so carry on.
        let conn = self.conn.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(hook) = &self.hook {
            hook();
        }
        conn
    }

    pub fn schema_version(&self) -> Result<u32, DbError> {
        Ok(user_version(&self.lock())?)
    }

    // ---- settings ----

    fn get_setting(&self, key: &str) -> Result<Option<String>, DbError> {
        Ok(self
            .lock()
            .query_row("SELECT value FROM settings WHERE key = ?1", [key], |r| {
                r.get(0)
            })
            .optional()?)
    }

    fn put_setting(&self, key: &str, value: &str) -> Result<(), DbError> {
        self.lock().execute(
            "INSERT INTO settings (key, value) VALUES (?1, ?2)
             ON CONFLICT (key) DO UPDATE SET value = excluded.value",
            params![key, value],
        )?;
        Ok(())
    }

    /// The configured download root; `None` until the first configuration.
    pub fn download_path(&self) -> Result<Option<String>, DbError> {
        self.get_setting(KEY_DOWNLOAD_PATH)
    }

    pub fn set_download_path(&self, path: &str) -> Result<(), DbError> {
        self.put_setting(KEY_DOWNLOAD_PATH, path)
    }

    /// The folder for new dataset jobs; `None` means `<download_path>/datasets`.
    pub fn datasets_path(&self) -> Result<Option<String>, DbError> {
        self.get_setting(KEY_DATASETS_PATH)
    }

    /// Saves the given settings in one transaction: all or none. `datasets_path`
    /// `Some(None)` removes the dataset folder.
    pub fn set_settings(
        &self,
        download_path: Option<&str>,
        datasets_path: Option<Option<&str>>,
        parallel_files: Option<u32>,
    ) -> Result<(), DbError> {
        let mut conn = self.lock();
        let tx = conn.transaction()?;
        let sql = "INSERT INTO settings (key, value) VALUES (?1, ?2)
                   ON CONFLICT (key) DO UPDATE SET value = excluded.value";
        if let Some(path) = download_path {
            tx.execute(sql, params![KEY_DOWNLOAD_PATH, path])?;
        }
        match datasets_path {
            None => {}
            Some(Some(path)) => {
                tx.execute(sql, params![KEY_DATASETS_PATH, path])?;
            }
            Some(None) => {
                tx.execute("DELETE FROM settings WHERE key = ?1", [KEY_DATASETS_PATH])?;
            }
        }
        if let Some(n) = parallel_files {
            tx.execute(sql, params![KEY_PARALLEL_FILES, n.to_string()])?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn parallel_files(&self) -> Result<u32, DbError> {
        Ok(self
            .get_setting(KEY_PARALLEL_FILES)?
            .and_then(|v| v.parse().ok())
            .unwrap_or(DEFAULT_PARALLEL_FILES))
    }

    pub fn set_parallel_files(&self, n: u32) -> Result<(), DbError> {
        self.put_setting(KEY_PARALLEL_FILES, &n.to_string())
    }

    /// The saved answers for access forms, as JSON text.
    pub fn access_profile(&self) -> Result<Option<String>, DbError> {
        self.get_setting(KEY_ACCESS_PROFILE)
    }

    pub fn set_access_profile(&self, json: &str) -> Result<(), DbError> {
        self.put_setting(KEY_ACCESS_PROFILE, json)
    }

    // ---- jobs ----

    /// Inserts a queued job and all its files in one transaction.
    /// Fails with [`DbError::DuplicateJob`] when an unfinished job exists for
    /// the same kind, id and root.
    pub fn insert_job(&self, job: &NewJob) -> Result<(), DbError> {
        let mut conn = self.lock();
        let tx = conn.transaction()?;
        tx.execute(
            "INSERT INTO jobs (id, model_id, revision, commit_hash, root, destination, state, created_at, kind)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, 'queued', ?7, ?8)",
            params![
                job.id,
                job.model_id,
                job.revision,
                job.commit,
                job.root,
                job.destination,
                now_rfc3339(),
                job.kind
            ],
        )
        .map_err(|e| {
            if is_unfinished_violation(&e) {
                DbError::DuplicateJob
            } else {
                DbError::Sqlite(e)
            }
        })?;
        {
            let mut stmt = tx.prepare(
                "INSERT INTO job_files (job_id, path, size, blob_id, sha256) VALUES (?1, ?2, ?3, ?4, ?5)",
            )?;
            for f in &job.files {
                stmt.execute(params![job.id, f.path, f.size, f.blob_id, f.sha256])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn get_job(&self, id: &str) -> Result<Option<JobRow>, DbError> {
        Ok(self
            .lock()
            .query_row(&format!("{JOB_SELECT} WHERE j.id = ?1"), [id], job_from_row)
            .optional()?)
    }

    pub fn get_job_detail(&self, id: &str) -> Result<Option<JobDetailRow>, DbError> {
        let conn = self.lock();
        let Some(job) = conn
            .query_row(&format!("{JOB_SELECT} WHERE j.id = ?1"), [id], job_from_row)
            .optional()?
        else {
            return Ok(None);
        };
        let files = files_of(&conn, id)?;
        Ok(Some(JobDetailRow { job, files }))
    }

    pub fn job_files(&self, id: &str) -> Result<Vec<FileRow>, DbError> {
        Ok(files_of(&self.lock(), id)?)
    }

    /// All jobs, newest first.
    pub fn list_jobs(&self) -> Result<Vec<JobRow>, DbError> {
        let conn = self.lock();
        let mut stmt = conn.prepare(&format!("{JOB_SELECT} ORDER BY j.seq DESC"))?;
        let rows = stmt.query_map([], job_from_row)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// The oldest queued job.
    pub fn next_queued(&self) -> Result<Option<JobRow>, DbError> {
        Ok(self
            .lock()
            .query_row(
                &format!("{JOB_SELECT} WHERE j.state = 'queued' ORDER BY j.seq ASC LIMIT 1"),
                [],
                job_from_row,
            )
            .optional()?)
    }

    /// All queued jobs, oldest first.
    pub fn queued_jobs(&self) -> Result<Vec<JobRow>, DbError> {
        let conn = self.lock();
        let mut stmt = conn.prepare(&format!(
            "{JOB_SELECT} WHERE j.state = 'queued' ORDER BY j.seq ASC"
        ))?;
        let rows = stmt.query_map([], job_from_row)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// The unfinished job (queued, running, paused or failed) for a repository and root.
    pub fn find_unfinished(
        &self,
        kind: RepoKind,
        model_id: &str,
        root: &str,
    ) -> Result<Option<JobRow>, DbError> {
        Ok(self
            .lock()
            .query_row(
                &format!(
                    "{JOB_SELECT} WHERE j.model_id = ?1 AND j.root = ?2 AND j.kind = ?3
                     AND j.state IN ('queued','running','paused','failed')"
                ),
                params![model_id, root, kind],
                job_from_row,
            )
            .optional()?)
    }

    /// Moves a job to a new state only if it is currently in one of `from`
    /// (compare-and-set, so a late worker cannot overwrite a user's cancel).
    /// Returns whether the change was applied. `started_at` is set the first
    /// time the job runs; `finished_at` on done/failed/cancelled and cleared
    /// otherwise. Wait reason and error are replaced by those in `change`.
    /// Done and cancelled jobs get their temporary folder scheduled for removal
    /// in the same transaction.
    ///
    /// The change to running waits for the disk, and makes everything before it
    /// safe too. So when a job writes its first file, a power cut can no longer
    /// bring back an older job for the same folder, which would take the files of
    /// the new job for its own finished ones.
    pub fn set_job_state(
        &self,
        id: &str,
        from: &[JobState],
        change: &StateChange,
    ) -> Result<bool, DbError> {
        let mut conn = self.lock();
        if change.to != JobState::Running {
            return Self::change_state(&mut conn, id, from, change);
        }
        conn.pragma_update(None, "synchronous", "FULL")?;
        let result = Self::change_state(&mut conn, id, from, change);
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        result
    }

    fn change_state(
        conn: &mut Connection,
        id: &str,
        from: &[JobState],
        change: &StateChange,
    ) -> Result<bool, DbError> {
        let to = change.to;
        let tx = conn.transaction()?;
        let current: Option<JobState> = tx
            .query_row("SELECT state FROM jobs WHERE id = ?1", [id], |r| r.get(0))
            .optional()?;
        if !current.is_some_and(|s| from.contains(&s)) {
            return Ok(false);
        }
        let now = now_rfc3339();
        tx.execute(
            "UPDATE jobs SET state = ?2, wait_reason = ?3, error_code = ?4, error_message = ?5,
                 started_at = CASE WHEN ?2 = 'running' AND started_at IS NULL THEN ?6 ELSE started_at END,
                 finished_at = CASE WHEN ?2 IN ('done','failed','cancelled') THEN ?6 END
             WHERE id = ?1",
            params![
                id,
                to,
                change.wait_reason,
                change.error.as_ref().map(|e| &e.code),
                change.error.as_ref().map(|e| &e.message),
                now
            ],
        )?;
        if matches!(to, JobState::Done | JobState::Cancelled) {
            schedule_cleanup(&tx, id)?;
        }
        tx.commit()?;
        Ok(true)
    }

    /// Sets only the wait reason of a job (for example while a running job waits for the Hub).
    pub fn set_wait_reason(&self, id: &str, reason: Option<WaitReason>) -> Result<bool, DbError> {
        let n = self.lock().execute(
            "UPDATE jobs SET wait_reason = ?2 WHERE id = ?1",
            params![id, reason],
        )?;
        Ok(n > 0)
    }

    pub fn set_file_state(
        &self,
        job_id: &str,
        path: &str,
        state: FileState,
        error: Option<&str>,
    ) -> Result<bool, DbError> {
        let n = self.lock().execute(
            "UPDATE job_files SET state = ?3, error = ?4 WHERE job_id = ?1 AND path = ?2",
            params![job_id, path, state, error],
        )?;
        Ok(n > 0)
    }

    pub fn set_file_done_bytes(
        &self,
        job_id: &str,
        path: &str,
        done_bytes: i64,
    ) -> Result<bool, DbError> {
        let n = self.lock().execute(
            "UPDATE job_files SET done_bytes = ?3 WHERE job_id = ?1 AND path = ?2",
            params![job_id, path, done_bytes],
        )?;
        Ok(n > 0)
    }

    /// Stores the progress of several files in one transaction. Writes only what
    /// changed: a job can have thousands of files.
    pub fn save_progress(&self, job_id: &str, files: &[(String, i64)]) -> Result<(), DbError> {
        let mut conn = self.lock();
        let tx = conn.transaction()?;
        {
            let mut stmt = tx.prepare(
                "UPDATE job_files SET done_bytes = ?3
                 WHERE job_id = ?1 AND path = ?2 AND done_bytes <> ?3",
            )?;
            for (path, done) in files {
                stmt.execute(params![job_id, path, done])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// failed -> queued; its failed files become pending again.
    pub fn retry_job(&self, id: &str) -> Result<bool, DbError> {
        let mut conn = self.lock();
        let tx = conn.transaction()?;
        let n = tx.execute(
            "UPDATE jobs SET state = 'queued', wait_reason = NULL, error_code = NULL,
                 error_message = NULL, finished_at = NULL
             WHERE id = ?1 AND state = 'failed'",
            [id],
        )?;
        if n == 0 {
            return Ok(false);
        }
        tx.execute(
            "UPDATE job_files SET state = 'pending', error = NULL
             WHERE job_id = ?1 AND state = 'failed'",
            [id],
        )?;
        tx.commit()?;
        Ok(true)
    }

    pub fn set_file_sha256(&self, job_id: &str, path: &str, sha256: &str) -> Result<bool, DbError> {
        let n = self.lock().execute(
            "UPDATE job_files SET sha256 = ?3 WHERE job_id = ?1 AND path = ?2",
            params![job_id, path, sha256],
        )?;
        Ok(n > 0)
    }

    /// Crash recovery: every running job goes back to queued and its in-flight
    /// files back to pending. Returns the number of jobs reset.
    pub fn reset_running_to_queued(&self) -> Result<usize, DbError> {
        let mut conn = self.lock();
        let tx = conn.transaction()?;
        tx.execute(
            "UPDATE job_files SET state = 'pending'
             WHERE state IN ('downloading','verifying')
               AND job_id IN (SELECT id FROM jobs WHERE state = 'running')",
            [],
        )?;
        let n = tx.execute(
            "UPDATE jobs SET state = 'queued', wait_reason = NULL WHERE state = 'running'",
            [],
        )?;
        tx.commit()?;
        Ok(n)
    }

    /// Deletes a job and (by cascade) its files. Returns whether it existed.
    pub fn delete_job(&self, id: &str) -> Result<bool, DbError> {
        let n = self
            .lock()
            .execute("DELETE FROM jobs WHERE id = ?1", [id])?;
        Ok(n > 0)
    }

    /// Deletes a done, failed or cancelled job and schedules the removal of its
    /// temporary folder. Returns whether a row was deleted.
    pub fn delete_finished_job(&self, id: &str) -> Result<bool, DbError> {
        let mut conn = self.lock();
        let tx = conn.transaction()?;
        schedule_cleanup(&tx, id)?;
        let n = tx.execute(
            "DELETE FROM jobs WHERE id = ?1 AND state IN ('done','failed','cancelled')",
            [id],
        )?;
        if n == 0 {
            return Ok(false); // the transaction rolls back, with the cleanup
        }
        tx.commit()?;
        Ok(true)
    }

    /// Whether a later job replaced a file of this job with other content.
    pub fn job_replaced(&self, id: &str) -> Result<bool, DbError> {
        Ok(self.lock().query_row(
            "SELECT EXISTS (
                 SELECT 1 FROM jobs me
                 JOIN jobs j ON j.destination = me.destination AND j.seq > me.seq
                 JOIN job_files theirs ON theirs.job_id = j.id AND theirs.state IN ('done','skipped')
                 JOIN job_files mine ON mine.job_id = me.id AND mine.path = theirs.path
                 WHERE me.id = ?1
                   AND (mine.blob_id <> theirs.blob_id OR mine.sha256 <> theirs.sha256))",
            [id],
            |r| r.get(0),
        )?)
    }

    /// What to delete with a done job. `None` when there is no such job, or when it is in
    /// another state. The other jobs of the same repository can use the same folder, also
    /// under another name; cancelled jobs need nothing.
    pub fn job_removal(&self, id: &str) -> Result<Option<JobRemoval>, DbError> {
        let conn = self.lock();
        let Some((root, destination, kind, model_id)) = conn
            .query_row(
                "SELECT root, destination, kind, model_id FROM jobs WHERE id = ?1 AND state = 'done'",
                [id],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, RepoKind>(2)?,
                        r.get::<_, String>(3)?,
                    ))
                },
            )
            .optional()?
        else {
            return Ok(None);
        };
        let mut stmt = conn.prepare(
            "SELECT j.destination, f.path FROM jobs j JOIN job_files f ON f.job_id = j.id
             WHERE (j.destination = ?1 OR (j.kind = ?3 AND j.model_id = ?4))
               AND j.id <> ?2 AND j.state <> 'cancelled'",
        )?;
        let mut needed: HashMap<String, HashSet<String>> = HashMap::new();
        for row in stmt.query_map(params![destination, id, kind, model_id], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
        })? {
            let (folder, path) = row?;
            needed.entry(folder).or_default().insert(path);
        }
        let mut stmt =
            conn.prepare("SELECT path FROM job_files WHERE job_id = ?1 ORDER BY path")?;
        let files = stmt
            .query_map([id], |r| r.get(0))?
            .collect::<Result<Vec<String>, _>>()?;
        Ok(Some(JobRemoval {
            kind,
            model_id,
            root,
            destination,
            files,
            needed,
        }))
    }

    /// The folders of finished (done or cancelled) dataset jobs whose root is not
    /// `datasets_path`, one entry per root and destination, in the order of the
    /// destinations. `blocked` when an unfinished job uses the folder, or the folder
    /// it would move to (`<datasets_path>/<id>`).
    pub fn dataset_folders(&self, datasets_path: &str) -> Result<Vec<DatasetFolder>, DbError> {
        let conn = self.lock();
        let mut stmt = conn.prepare(
            "SELECT j.model_id, j.root, j.destination, j.id,
                    EXISTS (SELECT 1 FROM jobs u
                            WHERE u.state IN ('queued','running','paused','failed')
                              AND (u.destination = j.destination OR u.destination = ?2 || j.model_id))
             FROM jobs j
             WHERE j.kind = 'dataset' AND j.state IN ('done','cancelled') AND j.root <> ?1
             ORDER BY j.destination, j.root, j.seq",
        )?;
        let target = format!("{}/", datasets_path.trim_end_matches('/'));
        let rows = stmt.query_map(params![datasets_path, target], |r| {
            Ok((
                DatasetFolder {
                    model_id: r.get(0)?,
                    root: r.get(1)?,
                    destination: r.get(2)?,
                    jobs: Vec::new(),
                    blocked: r.get(4)?,
                },
                r.get::<_, String>(3)?,
            ))
        })?;
        let mut folders: Vec<DatasetFolder> = Vec::new();
        for row in rows {
            let (folder, job) = row?;
            match folders.last_mut() {
                Some(last)
                    if last.root == folder.root && last.destination == folder.destination =>
                {
                    last.jobs.push(job);
                }
                _ => folders.push(DatasetFolder {
                    jobs: vec![job],
                    ..folder
                }),
            }
        }
        Ok(folders)
    }

    /// Whether a model job has one of these roots.
    pub fn model_root_in(&self, roots: &[String]) -> Result<bool, DbError> {
        let conn = self.lock();
        let mut stmt =
            conn.prepare("SELECT EXISTS (SELECT 1 FROM jobs WHERE kind = 'model' AND root = ?1)")?;
        for root in roots {
            if stmt.query_row([root], |r| r.get::<_, bool>(0))? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Whether a dataset job in one of these roots was made with a dataset folder:
    /// its folder is `<root>/<id>`, without `datasets`, as a model's would be.
    pub fn own_dataset_root_in(&self, roots: &[String]) -> Result<bool, DbError> {
        let conn = self.lock();
        let mut stmt = conn.prepare(
            "SELECT root, destination, model_id FROM jobs WHERE kind = 'dataset' AND root = ?1",
        )?;
        for root in roots {
            let rows = stmt.query_map([root], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                ))
            })?;
            for row in rows {
                let (root, destination, id) = row?;
                if destination == format!("{}/{id}", root.trim_end_matches('/')) {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }

    /// Whether an unfinished job (queued, running, paused or failed) uses one of these folders.
    pub fn unfinished_at(&self, destinations: &[&str]) -> Result<bool, DbError> {
        let conn = self.lock();
        let mut stmt = conn.prepare(
            "SELECT EXISTS (SELECT 1 FROM jobs WHERE destination = ?1
                            AND state IN ('queued','running','paused','failed'))",
        )?;
        for d in destinations {
            if stmt.query_row([d], |r| r.get::<_, bool>(0))? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Gives the done and cancelled dataset jobs in one folder a new root and
    /// destination, in one transaction. Returns their ids.
    pub fn move_dataset_jobs(
        &self,
        (root, destination): (&str, &str),
        (new_root, new_destination): (&str, &str),
    ) -> Result<Vec<String>, DbError> {
        let mut conn = self.lock();
        let tx = conn.transaction()?;
        let ids = {
            let mut stmt = tx.prepare(
                "UPDATE jobs SET root = ?3, destination = ?4
                 WHERE kind = 'dataset' AND root = ?1 AND destination = ?2
                   AND state IN ('done','cancelled')
                 RETURNING id",
            )?;
            let rows = stmt
                .query_map(params![root, destination, new_root, new_destination], |r| {
                    r.get(0)
                })?;
            rows.collect::<Result<Vec<String>, _>>()?
        };
        tx.commit()?;
        Ok(ids)
    }

    /// Temporary folders to remove, as `(job id, root)`.
    pub fn pending_cleanups(&self) -> Result<Vec<(String, String)>, DbError> {
        let conn = self.lock();
        let mut stmt = conn.prepare("SELECT job_id, root FROM cleanups ORDER BY job_id")?;
        let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn cleanup_done(&self, job_id: &str) -> Result<(), DbError> {
        self.lock()
            .execute("DELETE FROM cleanups WHERE job_id = ?1", [job_id])?;
        Ok(())
    }
}

fn schedule_cleanup(conn: &Connection, job_id: &str) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT OR IGNORE INTO cleanups (job_id, root) SELECT id, root FROM jobs WHERE id = ?1",
        [job_id],
    )?;
    Ok(())
}

fn files_of(conn: &Connection, job_id: &str) -> rusqlite::Result<Vec<FileRow>> {
    let mut stmt = conn.prepare(
        "SELECT path, size, done_bytes, state, error, blob_id, sha256
         FROM job_files WHERE job_id = ?1 ORDER BY path",
    )?;
    let rows = stmt.query_map([job_id], file_from_row)?;
    rows.collect()
}

/// The database holds personal data: only its user may read it. SQLite gives the
/// mode of the main file to every WAL and SHM file that it makes.
///
/// An existing file is never opened here: closing it would drop the locks that other
/// connections of this process have on it.
fn make_private(path: &Path) -> io::Result<()> {
    let new = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path);
    match new {
        Err(e) if e.kind() != io::ErrorKind::AlreadyExists => return Err(e),
        _ => {}
    }
    // The files are next to the real one, also when `path` is a link.
    let main = fs::canonicalize(path)?;
    for end in ["", "-wal", "-shm"] {
        let mut name = main.clone().into_os_string();
        name.push(end);
        match fs::set_permissions(&name, Permissions::from_mode(0o600)) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
            _ => {}
        }
    }
    Ok(())
}

fn user_version(conn: &Connection) -> rusqlite::Result<u32> {
    conn.query_row("PRAGMA user_version", [], |r| r.get(0))
}

fn migrate(conn: &mut Connection) -> Result<(), DbError> {
    let supported = MIGRATIONS.len() as u32;
    let found = user_version(conn)?;
    if found > supported {
        return Err(DbError::TooNew { found, supported });
    }
    for (i, sql) in MIGRATIONS.iter().enumerate().skip(found as usize) {
        let tx = conn.transaction()?;
        tx.execute_batch(sql)?;
        tx.pragma_update(None, "user_version", i as u32 + 1)?;
        tx.commit()?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn open_temp() -> (tempfile::TempDir, Db) {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(&dir.path().join("hgds.db")).unwrap();
        (dir, db)
    }

    fn pragma(db: &Db, name: &str) -> i64 {
        db.lock()
            .pragma_query_value(None, name, |r| r.get(0))
            .unwrap()
    }

    #[test]
    fn commits_do_not_wait_for_the_disk() {
        let (_dir, db) = open_temp();
        let mode: String = db
            .lock()
            .pragma_query_value(None, "journal_mode", |r| r.get(0))
            .unwrap();
        assert_eq!(mode, "wal");
        assert_eq!(pragma(&db, "synchronous"), 1); // NORMAL
    }

    #[test]
    fn only_the_change_to_running_waits_for_the_disk() {
        let (_dir, db) = open_temp();
        // Records the mode in which each change of a job is made.
        db.lock()
            .execute_batch(
                "CREATE TEMP TABLE seen (state TEXT, mode INTEGER);
                 CREATE TEMP TRIGGER watch AFTER UPDATE OF state ON jobs BEGIN
                     INSERT INTO seen SELECT NEW.state, synchronous FROM pragma_synchronous;
                 END;",
            )
            .unwrap();
        db.insert_job(&job("a", "org/m", "/r")).unwrap();
        let change = |from, to| {
            db.set_job_state("a", &[from], &StateChange::to(to))
                .unwrap();
        };
        change(JobState::Queued, JobState::Running);
        change(JobState::Running, JobState::Paused);
        change(JobState::Paused, JobState::Queued);
        // A change that is refused leaves the mode as it was, too.
        change(JobState::Paused, JobState::Running);
        assert_eq!(pragma(&db, "synchronous"), 1);
        change(JobState::Queued, JobState::Running);
        change(JobState::Running, JobState::Done);
        let conn = db.lock();
        let mut stmt = conn.prepare("SELECT state, mode FROM seen").unwrap();
        let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        let seen: Vec<(String, i64)> = rows.map(Result::unwrap).collect();
        let expected = [
            ("running", 2), // FULL
            ("paused", 1),
            ("queued", 1),
            ("running", 2),
            ("done", 1),
        ];
        assert_eq!(seen, expected.map(|(s, m)| (s.to_owned(), m)));
    }

    #[test]
    fn closing_leaves_the_work_for_the_disk_to_the_next_start() {
        let (dir, db) = open_temp();
        db.insert_job(&job("a", "org/m", "/r")).unwrap();
        let main = std::fs::read(dir.path().join("hgds.db")).unwrap();
        drop(db);
        assert_eq!(std::fs::read(dir.path().join("hgds.db")).unwrap(), main);
        assert!(
            std::fs::metadata(dir.path().join("hgds.db-wal"))
                .unwrap()
                .len()
                > 0
        );
        let db = Db::open(&dir.path().join("hgds.db")).unwrap();
        assert!(db.get_job("a").unwrap().is_some());
    }

    /// The mode of the main file, of the WAL and of the SHM.
    fn modes(dir: &Path) -> [u32; 3] {
        ["", "-wal", "-shm"].map(|end| {
            let file = fs::metadata(dir.join(format!("hgds.db{end}"))).unwrap();
            file.permissions().mode() & 0o777
        })
    }

    #[test]
    fn only_the_user_of_the_service_can_read_the_database() {
        let (dir, db) = open_temp();
        assert_eq!(modes(dir.path()), [0o600; 3]);
        // Files that SQLite makes again later.
        drop(db);
        for end in ["-wal", "-shm"] {
            fs::remove_file(dir.path().join(format!("hgds.db{end}"))).unwrap();
        }
        let path = dir.path().join("hgds.db");
        let db = Db::open(&path).unwrap();
        db.set_access_profile("{}").unwrap();
        assert_eq!(modes(dir.path()), [0o600; 3]);
        // A connection that does not know this rule makes them private, too.
        drop(db);
        for end in ["-wal", "-shm"] {
            fs::remove_file(dir.path().join(format!("hgds.db{end}"))).unwrap();
        }
        let plain = Connection::open(&path).unwrap();
        plain.execute_batch("PRAGMA user_version = 3").unwrap();
        assert_eq!(modes(dir.path()), [0o600; 3]);
    }

    #[test]
    fn a_database_that_others_could_read_becomes_private() {
        let (dir, db) = open_temp();
        db.set_access_profile("{\"email\":\"x\"}").unwrap();
        drop(db);
        for end in ["", "-wal", "-shm"] {
            let path = dir.path().join(format!("hgds.db{end}"));
            fs::set_permissions(path, Permissions::from_mode(0o644)).unwrap();
        }
        // Also when the path of the configuration is a link.
        let link = dir.path().join("link.db");
        std::os::unix::fs::symlink(dir.path().join("hgds.db"), &link).unwrap();
        let db = Db::open(&link).unwrap();
        assert_eq!(modes(dir.path()), [0o600; 3]);
        assert!(db.access_profile().unwrap().is_some());
    }

    fn file(path: &str, size: i64) -> NewFile {
        NewFile {
            path: path.to_owned(),
            size,
            blob_id: "a".repeat(40),
            sha256: None,
        }
    }

    fn job(id: &str, model: &str, root: &str) -> NewJob {
        NewJob {
            id: id.to_owned(),
            kind: RepoKind::Model,
            model_id: model.to_owned(),
            revision: "main".to_owned(),
            commit: "b".repeat(40),
            root: root.to_owned(),
            destination: format!("{root}/{model}"),
            files: vec![file("a.bin", 10), file("sub/b.bin", 30)],
        }
    }

    #[test]
    fn timestamp_shape() {
        let t = now_rfc3339();
        assert_eq!(t.len(), "2026-01-01T00:00:00Z".len(), "{t}");
        assert!(t.ends_with('Z'));
    }

    #[test]
    fn settings_persist_across_reopen() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("hgds.db");
        {
            let db = Db::open(&path).unwrap();
            assert_eq!(db.download_path().unwrap(), None);
            assert_eq!(db.parallel_files().unwrap(), DEFAULT_PARALLEL_FILES);
            db.set_download_path("/mnt/models").unwrap();
            db.set_download_path("/mnt/models2").unwrap();
            db.set_parallel_files(5).unwrap();
        }
        let db = Db::open(&path).unwrap();
        assert_eq!(db.download_path().unwrap().as_deref(), Some("/mnt/models2"));
        assert_eq!(db.parallel_files().unwrap(), 5);
    }

    #[test]
    fn migration_is_idempotent_and_keeps_data() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("hgds.db");
        {
            let db = Db::open(&path).unwrap();
            assert_eq!(db.schema_version().unwrap(), MIGRATIONS.len() as u32);
            db.insert_job(&job("j1", "o/m", "/mnt")).unwrap();
        }
        let db = Db::open(&path).unwrap();
        assert_eq!(db.schema_version().unwrap(), MIGRATIONS.len() as u32);
        assert!(db.get_job("j1").unwrap().is_some());
    }

    #[test]
    fn jobs_of_the_old_schema_become_model_jobs() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("hgds.db");
        let states = ["queued", "running", "paused", "done", "failed", "cancelled"];
        {
            let conn = Connection::open(&path).unwrap();
            for sql in &MIGRATIONS[..2] {
                conn.execute_batch(sql).unwrap();
            }
            conn.pragma_update(None, "user_version", 2).unwrap();
            for state in states {
                conn.execute(
                    "INSERT INTO jobs (id, model_id, revision, commit_hash, root, destination,
                         state, error_code, error_message, created_at)
                     VALUES (?1, 'org/' || ?1, 'main', 'c', '/mnt', '/mnt/org/' || ?1, ?1,
                         'network', 'boom', '2026-01-01T00:00:00Z')",
                    [state],
                )
                .unwrap();
                conn.execute(
                    "INSERT INTO job_files (job_id, path, size, blob_id, done_bytes)
                     VALUES (?1, 'a/b.bin', 10, 'x', 7)",
                    [state],
                )
                .unwrap();
            }
            conn.execute("INSERT INTO cleanups VALUES ('gone', '/mnt')", [])
                .unwrap();
            conn.execute("INSERT INTO settings VALUES ('download_path', '/mnt')", [])
                .unwrap();
        }
        for _ in 0..2 {
            let db = Db::open(&path).unwrap();
            assert_eq!(db.schema_version().unwrap(), MIGRATIONS.len() as u32);
            assert_eq!(db.list_jobs().unwrap().len(), states.len());
            for state in states {
                let d = db.get_job_detail(state).unwrap().unwrap();
                assert_eq!(d.job.kind, RepoKind::Model);
                assert_eq!(d.job.state.as_str(), state);
                assert_eq!(d.job.model_id, format!("org/{state}"));
                assert_eq!(d.job.destination, format!("/mnt/org/{state}"));
                assert_eq!(d.job.error.unwrap().message, "boom");
                assert_eq!((d.job.total_bytes, d.job.done_bytes), (10, 7));
                assert_eq!(d.files[0].path, "a/b.bin");
            }
            assert_eq!(db.pending_cleanups().unwrap().len(), 1);
            assert_eq!(db.download_path().unwrap().as_deref(), Some("/mnt"));
        }
        // The rule about unfinished jobs covers the old jobs too.
        let db = Db::open(&path).unwrap();
        let of = |id: &str, kind| NewJob {
            kind,
            ..job(id, "org/failed", "/mnt")
        };
        assert!(matches!(
            db.insert_job(&of("m", RepoKind::Model)),
            Err(DbError::DuplicateJob)
        ));
        db.insert_job(&of("d", RepoKind::Dataset)).unwrap();
        // Nothing but the two kinds.
        let other = db.lock().execute("UPDATE jobs SET kind = 'space'", []);
        assert!(other.is_err());
    }

    #[test]
    fn a_model_and_a_dataset_can_have_the_same_id() {
        let (_dir, db) = open_temp();
        let dataset = |id: &str| NewJob {
            kind: RepoKind::Dataset,
            ..job(id, "o/m", "/mnt")
        };
        db.insert_job(&job("m", "o/m", "/mnt")).unwrap();
        db.insert_job(&dataset("d")).unwrap();
        assert!(matches!(
            db.insert_job(&dataset("d2")),
            Err(DbError::DuplicateJob)
        ));
        for (kind, id) in [(RepoKind::Model, "m"), (RepoKind::Dataset, "d")] {
            let found = db.find_unfinished(kind, "o/m", "/mnt").unwrap().unwrap();
            assert_eq!((found.id.as_str(), found.kind), (id, kind));
        }
        let change = StateChange::to(JobState::Cancelled);
        assert!(db.set_job_state("d", &[JobState::Queued], &change).unwrap());
        db.insert_job(&dataset("d2")).unwrap();
    }

    #[test]
    fn progress_that_did_not_change_is_not_written() {
        let (_dir, db) = open_temp();
        db.insert_job(&job("j1", "o/m", "/mnt")).unwrap();
        let save = |a, b| {
            let files = [("a.bin".to_owned(), a), ("sub/b.bin".to_owned(), b)];
            let before = db.lock().total_changes();
            db.save_progress("j1", &files).unwrap();
            db.lock().total_changes() - before
        };
        assert_eq!(save(0, 0), 0);
        assert_eq!(save(0, 4), 1);
        assert_eq!(save(0, 4), 0);
        assert_eq!(save(2, 1), 2);
        assert_eq!(db.get_job("j1").unwrap().unwrap().done_bytes, 3);
    }

    #[test]
    fn wal_and_foreign_keys_are_on() {
        let (_dir, db) = open_temp();
        let conn = db.lock();
        let mode: String = conn
            .query_row("PRAGMA journal_mode", [], |r| r.get(0))
            .unwrap();
        let fk: i64 = conn
            .query_row("PRAGMA foreign_keys", [], |r| r.get(0))
            .unwrap();
        assert_eq!(mode, "wal");
        assert_eq!(fk, 1);
        let orphan = conn.execute(
            "INSERT INTO job_files (job_id, path, size, blob_id) VALUES ('nope','x',1,'y')",
            [],
        );
        assert!(orphan.is_err());
    }

    #[test]
    fn newer_schema_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("hgds.db");
        Db::open(&path).unwrap();
        Connection::open(&path)
            .unwrap()
            .pragma_update(None, "user_version", 99)
            .unwrap();
        assert!(matches!(
            Db::open(&path),
            Err(DbError::TooNew { found: 99, .. })
        ));
    }

    #[test]
    fn unfinished_job_is_unique_per_model_and_root() {
        let (_dir, db) = open_temp();
        db.insert_job(&job("j1", "o/m", "/mnt/a")).unwrap();
        assert!(matches!(
            db.insert_job(&job("j2", "o/m", "/mnt/a")),
            Err(DbError::DuplicateJob)
        ));
        // The failed insert must leave nothing behind, not even files.
        assert!(db.get_job("j2").unwrap().is_none());
        // Other root or other model is fine.
        db.insert_job(&job("j3", "o/m", "/mnt/b")).unwrap();
        db.insert_job(&job("j4", "o/other", "/mnt/a")).unwrap();
        assert_eq!(
            db.find_unfinished(RepoKind::Model, "o/m", "/mnt/a")
                .unwrap()
                .unwrap()
                .id,
            "j1"
        );

        // Paused and failed still block; done and cancelled free the slot.
        let all = [
            JobState::Queued,
            JobState::Running,
            JobState::Paused,
            JobState::Failed,
        ];
        db.set_job_state("j1", &all, &StateChange::to(JobState::Paused))
            .unwrap();
        assert!(db.insert_job(&job("j5", "o/m", "/mnt/a")).is_err());
        db.set_job_state(
            "j1",
            &all,
            &StateChange::to(JobState::Failed).with_error("network", "boom"),
        )
        .unwrap();
        assert!(db.insert_job(&job("j5", "o/m", "/mnt/a")).is_err());
        db.set_job_state("j1", &all, &StateChange::to(JobState::Cancelled))
            .unwrap();
        db.insert_job(&job("j5", "o/m", "/mnt/a")).unwrap();
        db.set_job_state("j5", &all, &StateChange::to(JobState::Running))
            .unwrap();
        db.set_job_state("j5", &all, &StateChange::to(JobState::Done))
            .unwrap();
        db.insert_job(&job("j6", "o/m", "/mnt/a")).unwrap();
    }

    #[test]
    fn parquet_count_matches_the_file_names() {
        let (_dir, db) = open_temp();
        let mut data = job("j3", "o/data", "/mnt");
        data.files = vec![
            file("train/part-0.parquet", 1),
            file("TEST.PQ", 1),
            file("notes.parquet.txt", 1),
            file("pq", 1),
        ];
        db.insert_job(&data).unwrap();
        assert_eq!(db.get_job("j3").unwrap().unwrap().parquet_count, 2);
    }

    #[test]
    fn job_shape_totals_and_ordering() {
        let (_dir, db) = open_temp();
        db.insert_job(&job("j1", "o/one", "/mnt")).unwrap();
        db.insert_job(&job("j2", "o/two", "/mnt")).unwrap();

        let j = db.get_job("j1").unwrap().unwrap();
        assert_eq!(j.state, JobState::Queued);
        assert_eq!(
            (j.total_bytes, j.done_bytes, j.file_count, j.files_done),
            (40, 0, 2, 0)
        );
        assert_eq!(j.parquet_count, 0);
        assert_eq!(j.destination, "/mnt/o/one");
        assert!(j.started_at.is_none() && j.finished_at.is_none() && j.error.is_none());

        db.set_file_state("j1", "a.bin", FileState::Done, None)
            .unwrap();
        db.set_file_done_bytes("j1", "a.bin", 10).unwrap();
        db.set_file_done_bytes("j1", "sub/b.bin", 5).unwrap();
        db.set_file_sha256("j1", "a.bin", "ff").unwrap();
        let j = db.get_job("j1").unwrap().unwrap();
        assert_eq!((j.done_bytes, j.files_done), (15, 1));

        let detail = db.get_job_detail("j1").unwrap().unwrap();
        assert_eq!(detail.files.len(), 2);
        assert_eq!(detail.files[0].sha256.as_deref(), Some("ff"));
        let json = serde_json::to_value(&detail).unwrap();
        assert_eq!(json["commit"], "b".repeat(40));
        assert_eq!(json["files"][0]["state"], "done");
        assert!(json["files"][0].get("blob_id").is_none());
        assert!(json["files"][0].get("sha256").is_none());

        let ids: Vec<_> = db.list_jobs().unwrap().into_iter().map(|j| j.id).collect();
        assert_eq!(ids, ["j2", "j1"]);
        assert_eq!(db.next_queued().unwrap().unwrap().id, "j1");
        assert!(db.get_job("missing").unwrap().is_none());
        assert!(db.get_job_detail("missing").unwrap().is_none());
    }

    #[test]
    fn state_changes_are_compare_and_set_with_timestamps() {
        let (_dir, db) = open_temp();
        db.insert_job(&job("j1", "o/m", "/mnt")).unwrap();

        let run = StateChange::to(JobState::Running).with_wait(WaitReason::NetworkRetry);
        assert!(!db.set_job_state("j1", &[JobState::Paused], &run).unwrap());
        assert!(!db.set_job_state("nope", &[JobState::Queued], &run).unwrap());
        assert!(db.set_job_state("j1", &[JobState::Queued], &run).unwrap());
        let j = db.get_job("j1").unwrap().unwrap();
        assert_eq!(j.wait_reason, Some(WaitReason::NetworkRetry));
        let started = j.started_at.clone().unwrap();
        assert!(j.finished_at.is_none());

        db.set_wait_reason("j1", None).unwrap();
        assert!(db.get_job("j1").unwrap().unwrap().wait_reason.is_none());

        let fail = StateChange::to(JobState::Failed).with_error("hash_mismatch", "bad");
        assert!(db.set_job_state("j1", &[JobState::Running], &fail).unwrap());
        let j = db.get_job("j1").unwrap().unwrap();
        assert_eq!(j.error.unwrap().code, "hash_mismatch");
        assert!(j.finished_at.is_some());

        // Retry: back to queued clears error and finish time, keeps started_at.
        assert!(
            db.set_job_state(
                "j1",
                &[JobState::Failed],
                &StateChange::to(JobState::Queued)
            )
            .unwrap()
        );
        let j = db.get_job("j1").unwrap().unwrap();
        assert!(j.error.is_none() && j.finished_at.is_none());
        assert_eq!(j.started_at.unwrap(), started);
    }

    #[test]
    fn reset_running_recovers_after_crash() {
        let (_dir, db) = open_temp();
        db.insert_job(&job("run", "o/a", "/mnt")).unwrap();
        db.insert_job(&job("wait", "o/b", "/mnt")).unwrap();
        db.insert_job(&job("pause", "o/c", "/mnt")).unwrap();
        let any = [JobState::Queued];
        db.set_job_state(
            "run",
            &any,
            &StateChange::to(JobState::Running).with_wait(WaitReason::StorageStalled),
        )
        .unwrap();
        db.set_job_state("pause", &any, &StateChange::to(JobState::Paused))
            .unwrap();
        db.set_file_state("run", "a.bin", FileState::Downloading, None)
            .unwrap();
        db.set_file_state("run", "sub/b.bin", FileState::Done, None)
            .unwrap();

        assert_eq!(db.reset_running_to_queued().unwrap(), 1);
        let j = db.get_job("run").unwrap().unwrap();
        assert_eq!(j.state, JobState::Queued);
        assert!(j.wait_reason.is_none());
        let files = db.job_files("run").unwrap();
        assert_eq!(files[0].state, FileState::Pending);
        assert_eq!(files[1].state, FileState::Done);
        assert_eq!(
            db.get_job("pause").unwrap().unwrap().state,
            JobState::Paused
        );
        // Oldest queued first.
        assert_eq!(db.next_queued().unwrap().unwrap().id, "run");
    }

    #[test]
    fn delete_cascades_to_files() {
        let (_dir, db) = open_temp();
        db.insert_job(&job("j1", "o/m", "/mnt")).unwrap();
        assert!(db.delete_job("j1").unwrap());
        assert!(!db.delete_job("j1").unwrap());
        assert!(db.job_files("j1").unwrap().is_empty());
        let n: i64 = db
            .lock()
            .query_row("SELECT COUNT(*) FROM job_files", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 0);
    }

    #[test]
    fn cleanup_is_scheduled_with_the_state_change() {
        let (_dir, db) = open_temp();
        db.insert_job(&job("j1", "o/m", "/mnt")).unwrap();
        db.insert_job(&job("j2", "o/n", "/mnt")).unwrap();
        // Not finished: nothing is deleted and nothing is scheduled.
        assert!(!db.delete_finished_job("j1").unwrap());
        assert!(!db.delete_finished_job("nope").unwrap());
        assert!(db.pending_cleanups().unwrap().is_empty());

        let queued = [JobState::Queued];
        db.set_job_state("j1", &queued, &StateChange::to(JobState::Cancelled))
            .unwrap();
        db.set_job_state("j2", &queued, &StateChange::to(JobState::Paused))
            .unwrap();
        let expected = vec![("j1".to_owned(), "/mnt".to_owned())];
        assert_eq!(db.pending_cleanups().unwrap(), expected);
        // The entry outlives the job row.
        assert!(db.delete_finished_job("j1").unwrap());
        assert!(db.get_job("j1").unwrap().is_none());
        assert_eq!(db.pending_cleanups().unwrap(), expected);
        db.cleanup_done("j1").unwrap();
        assert!(db.pending_cleanups().unwrap().is_empty());
    }

    #[test]
    fn retry_resets_failed_files_only_for_failed_jobs() {
        let (_dir, db) = open_temp();
        db.insert_job(&job("j1", "o/m", "/mnt")).unwrap();
        assert!(!db.retry_job("j1").unwrap());
        db.set_file_state("j1", "a.bin", FileState::Done, None)
            .unwrap();
        db.set_file_state("j1", "sub/b.bin", FileState::Failed, Some("bad"))
            .unwrap();
        db.save_progress(
            "j1",
            &[("a.bin".to_owned(), 10), ("sub/b.bin".to_owned(), 7)],
        )
        .unwrap();
        db.set_job_state(
            "j1",
            &[JobState::Queued],
            &StateChange::to(JobState::Failed).with_error("network", "x"),
        )
        .unwrap();
        assert!(db.retry_job("j1").unwrap());
        let d = db.get_job_detail("j1").unwrap().unwrap();
        assert_eq!(d.job.state, JobState::Queued);
        assert!(d.job.error.is_none() && d.job.finished_at.is_none());
        assert_eq!(d.job.done_bytes, 17);
        assert_eq!(d.files[0].state, FileState::Done);
        assert_eq!(d.files[1].state, FileState::Pending);
        assert!(d.files[1].error.is_none());
        assert_eq!(db.queued_jobs().unwrap().len(), 1);
    }
}
