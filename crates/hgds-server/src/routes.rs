//! Handlers of the jobs, settings and storage routes. They only translate
//! between HTTP and the [`Queue`] and [`Storage`](crate::storage::Storage).

use std::path::Path;

use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use serde::{Deserialize, Serialize};

use crate::api::{ApiError, ApiJson, ApiPath, ApiQuery, AppState, ErrorCode, VERSION};
use crate::db::RepoKind;
use crate::hub::TokenSource;
use crate::queue::{CreateJob, Job, MAX_PARALLEL_FILES, MoveReport, Queue, StorageStatus};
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

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeleteQuery {
    /// Deletes the downloaded files too.
    #[serde(default)]
    files: bool,
}

pub async fn delete_job(
    State(state): State<AppState>,
    ApiPath(id): ApiPath,
    ApiQuery(query): ApiQuery<DeleteQuery>,
) -> Result<Response, ApiError> {
    if query.files {
        // NFS keeps an open file, and so its folder: downloads of these files end first.
        state.links.close(&id).await;
        let report = state.queue.delete_with_files(id).await?;
        return Ok(Json(report).into_response());
    }
    state.queue.run(move |q| q.delete(&id)).await?;
    Ok(StatusCode::NO_CONTENT.into_response())
}

// ---- settings ----

#[derive(Serialize)]
pub struct Settings {
    download_path: Option<String>,
    /// `None`: datasets go to `<download_path>/datasets`.
    datasets_path: Option<String>,
    /// Folders that `POST /api/storage/move-datasets` would move now.
    datasets_elsewhere: usize,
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
        datasets_path: state.db.datasets_path()?,
        datasets_elsewhere: state.queue.datasets_elsewhere()?,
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
    /// `""` removes the dataset folder.
    datasets_path: Option<String>,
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
    // Held to the end: a move of the datasets must not run while the folders change.
    let _turn = match (&body.download_path, &body.datasets_path) {
        (None, None) => None,
        _ => Some(state.queue.folder_turn()?),
    };
    let storage = state.queue.storage_ops();
    let path = match &body.download_path {
        None => None,
        Some(raw) => Some(storage.check_root(raw).await?),
    };
    let datasets = match body.datasets_path.as_deref() {
        None => None,
        Some("") => Some(None),
        Some(raw) => Some(Some(storage.check_root(raw).await?)),
    };
    if path.is_some() || datasets.is_some() {
        check_folders(
            &state,
            path.as_deref(),
            datasets.as_ref().map(Option::as_deref),
        )
        .await?;
    }
    let (db, new_path) = (state.db.clone(), path.is_some());
    state
        .queue
        .run(move |_| {
            let datasets = datasets.as_ref().map(Option::as_deref);
            Ok(db.set_settings(path.as_deref(), datasets, parallel)?)
        })
        .await?;
    if new_path {
        state.queue.refresh_storage().await?;
    }
    Ok(Json(current_settings(state).await?))
}

/// The folders of a request (already checked one by one) against each other and
/// against the jobs. A dataset folder has the same layout as a model folder
/// (`<owner>/<name>`), so the two must never meet.
async fn check_folders(
    state: &AppState,
    new_download: Option<&str>,
    new_datasets: Option<Option<&str>>,
) -> Result<(), ApiError> {
    let invalid = |m: &str| Err(ApiError::new(ErrorCode::InvalidRequest, m));
    let db = state.db.clone();
    let (saved_download, saved_datasets) = state
        .queue
        .run(move |_| Ok((db.download_path()?, db.datasets_path()?)))
        .await?;
    let download = new_download.map(str::to_owned).or(saved_download);
    let datasets = match new_datasets {
        Some(d) => d.map(str::to_owned),
        None => saved_datasets,
    };
    // The path as written and the path without symlinks, so that a link is no way around.
    let storage = state.queue.storage_ops();
    let names = async |path: &Option<String>| match path {
        None => Vec::new(),
        Some(p) => {
            let real = storage.real_path(p).await.ok();
            let real = real.map(|r| r.to_string_lossy().into_owned());
            std::iter::once(p.clone()).chain(real).collect()
        }
    };
    let (download, datasets) = (names(&download).await, names(&datasets).await);
    let nested =
        |a: &String, b: &String| Path::new(a).starts_with(b) || Path::new(b).starts_with(a);
    if download
        .iter()
        .any(|a| datasets.iter().any(|b| nested(a, b)))
    {
        return invalid(
            "The dataset folder must not be the download folder, be inside it or contain it.",
        );
    }
    let db = state.db.clone();
    let (check_datasets, check_download) =
        (new_datasets.flatten().is_some(), new_download.is_some());
    let (models_there, datasets_there) = state
        .queue
        .run(move |_| {
            let models = check_datasets && db.model_root_in(&datasets)?;
            Ok((models, check_download && db.own_dataset_root_in(&download)?))
        })
        .await?;
    if models_there {
        return invalid(
            "Models were downloaded to this folder. Choose another folder for datasets.",
        );
    }
    if datasets_there {
        return invalid(
            "Datasets were downloaded to this folder as a dataset folder. Choose another download folder.",
        );
    }
    Ok(())
}

// ---- storage ----

pub async fn get_storage(State(state): State<AppState>) -> Result<Json<StorageStatus>, ApiError> {
    Ok(Json(state.queue.run(|q| Ok(q.storage())).await?))
}

/// Measures the space now, without the wait for the next regular check.
pub async fn refresh_storage(
    State(state): State<AppState>,
) -> Result<Json<StorageStatus>, ApiError> {
    Ok(Json(state.queue.refresh_storage().await?))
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

pub async fn move_datasets(State(state): State<AppState>) -> Result<Json<MoveReport>, ApiError> {
    Ok(Json(state.queue.move_datasets().await?))
}
