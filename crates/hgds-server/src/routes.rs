//! Handlers of the jobs, settings and storage routes. They only translate
//! between HTTP and the [`Queue`] and [`Storage`](crate::storage::Storage).

use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use serde::{Deserialize, Serialize};

use crate::api::{ApiError, ApiJson, ApiPath, AppState, ErrorCode, VERSION};
use crate::db::RepoKind;
use crate::hub::TokenSource;
use crate::queue::{CreateJob, Job, MAX_PARALLEL_FILES, Queue, StorageStatus};
use crate::storage::StorageTest;

// ---- jobs ----

#[derive(Serialize)]
pub struct JobList {
    jobs: Vec<Job>,
}

pub async fn list_jobs(State(state): State<AppState>) -> Result<Json<JobList>, ApiError> {
    Ok(Json(JobList {
        jobs: state.queue.run(Queue::list).await?,
    }))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CreateJobBody {
    kind: Option<RepoKind>,
    model_id: String,
    revision: Option<String>,
    /// `null` or absent means the current commit of the revision.
    commit: Option<String>,
    /// `null` or absent means all files.
    files: Option<Vec<String>>,
}

pub async fn create_job(
    State(state): State<AppState>,
    ApiJson(body): ApiJson<CreateJobBody>,
) -> Result<Response, ApiError> {
    let request = CreateJob {
        kind: body.kind.unwrap_or_default(),
        model_id: body.model_id,
        revision: body
            .revision
            .filter(|r| !r.is_empty())
            .unwrap_or_else(|| "main".to_owned()),
        commit: body.commit,
        files: body.files,
    };
    let detail = state.queue.create(request).await?;
    Ok((StatusCode::CREATED, Json(detail)).into_response())
}

pub async fn get_job(
    State(state): State<AppState>,
    ApiPath(id): ApiPath,
) -> Result<Response, ApiError> {
    let detail = state.queue.run(move |q| q.get(&id)).await?;
    Ok(Json(detail).into_response())
}

pub async fn pause_job(
    State(state): State<AppState>,
    ApiPath(id): ApiPath,
) -> Result<Json<Job>, ApiError> {
    let job = state.queue.run(move |q| q.pause(&id)).await?;
    Ok(Json(job))
}

pub async fn resume_job(
    State(state): State<AppState>,
    ApiPath(id): ApiPath,
) -> Result<Json<Job>, ApiError> {
    let job = state.queue.run(move |q| q.resume(&id)).await?;
    Ok(Json(job))
}

pub async fn retry_job(
    State(state): State<AppState>,
    ApiPath(id): ApiPath,
) -> Result<Json<Job>, ApiError> {
    let job = state.queue.run(move |q| q.retry(&id)).await?;
    Ok(Json(job))
}

pub async fn cancel_job(
    State(state): State<AppState>,
    ApiPath(id): ApiPath,
) -> Result<Json<Job>, ApiError> {
    let job = state.queue.run(move |q| q.cancel(&id)).await?;
    Ok(Json(job))
}

pub async fn delete_job(
    State(state): State<AppState>,
    ApiPath(id): ApiPath,
) -> Result<StatusCode, ApiError> {
    state.queue.run(move |q| q.delete(&id)).await?;
    Ok(StatusCode::NO_CONTENT)
}

// ---- settings ----

#[derive(Serialize)]
pub struct Settings {
    download_path: Option<String>,
    parallel_files: u32,
    hf_token_set: bool,
    hf_token_source: Option<TokenSource>,
    hf_user: Option<String>,
    allowed_roots: Vec<String>,
    version: &'static str,
}

fn settings(state: &AppState) -> Result<Settings, ApiError> {
    // One read: the source and the user belong to the same token.
    let account = state.hub.account();
    Ok(Settings {
        download_path: state.db.download_path()?,
        parallel_files: state.db.parallel_files()?.clamp(1, MAX_PARALLEL_FILES),
        hf_token_set: account.is_some(),
        hf_token_source: account.as_ref().map(|a| a.source),
        hf_user: account.and_then(|a| a.user),
        allowed_roots: state
            .config
            .allowed_roots
            .iter()
            .map(|p| p.to_string_lossy().into_owned())
            .collect(),
        version: VERSION,
    })
}

pub(crate) async fn current_settings(state: AppState) -> Result<Settings, ApiError> {
    let queue = state.queue.clone();
    queue.run(move |_| settings(&state)).await
}

pub async fn get_settings(State(state): State<AppState>) -> Result<Json<Settings>, ApiError> {
    Ok(Json(current_settings(state).await?))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SettingsBody {
    download_path: Option<String>,
    /// Wide on purpose: -1 and 99 get the range message, not a type error.
    parallel_files: Option<i64>,
}

/// Everything is checked before anything is saved.
pub async fn put_settings(
    State(state): State<AppState>,
    ApiJson(body): ApiJson<SettingsBody>,
) -> Result<Json<Settings>, ApiError> {
    let parallel = match body.parallel_files {
        None => None,
        Some(n) => match u32::try_from(n) {
            Ok(n) if (1..=MAX_PARALLEL_FILES).contains(&n) => Some(n),
            _ => {
                return Err(ApiError::new(
                    ErrorCode::InvalidRequest,
                    format!("parallel_files must be between 1 and {MAX_PARALLEL_FILES}."),
                ));
            }
        },
    };
    let path = match &body.download_path {
        None => None,
        Some(raw) => Some(state.queue.storage_ops().check_root(raw).await?),
    };
    let (db, new_path) = (state.db.clone(), path.is_some());
    state
        .queue
        .run(move |_| Ok(db.set_settings(path.as_deref(), parallel)?))
        .await?;
    if new_path {
        state.queue.refresh_storage().await?;
    }
    Ok(Json(current_settings(state).await?))
}

// ---- storage ----

pub async fn get_storage(State(state): State<AppState>) -> Result<Json<StorageStatus>, ApiError> {
    Ok(Json(state.queue.run(|q| Ok(q.storage())).await?))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PathBody {
    path: String,
}

pub async fn test_storage(
    State(state): State<AppState>,
    ApiJson(body): ApiJson<PathBody>,
) -> Result<Json<StorageTest>, ApiError> {
    Ok(Json(state.queue.storage_ops().test(&body.path).await?))
}

pub async fn initialize_storage(
    State(state): State<AppState>,
    ApiJson(body): ApiJson<PathBody>,
) -> Result<Json<StorageTest>, ApiError> {
    let result = state.queue.storage_ops().initialize(&body.path).await?;
    // The configured folder may be this one: show its new state at once.
    state.queue.refresh_storage().await?;
    Ok(Json(result))
}
