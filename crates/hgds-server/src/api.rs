//! HTTP API: error type, shared state, extractors and the router.
//!
//! Every route of `docs/api.md` is added to `protected` in [`router`]; everything
//! there needs a session. The handlers of jobs, settings and storage live in
//! [`crate::routes`], the event stream in [`crate::events`] and the web UI in
//! [`crate::web`].

use std::sync::Arc;
use std::time::Duration;

use axum::extract::rejection::{JsonRejection, PathRejection, QueryRejection};
use axum::extract::{FromRequest, FromRequestParts, Path, Query, Request, State};
use axum::http::request::Parts;
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::{Json, Router, middleware};
use serde::Serialize;
use serde::de::DeserializeOwned;
use tokio::runtime::Handle;
use tokio_util::sync::CancellationToken;
use tower_http::trace::{DefaultOnResponse, TraceLayer};
use tracing::Level;

use crate::archive::Links;
use crate::auth::{self, Auth};
use crate::config::Config;
use crate::db::{Db, DbError, RepoKind};
use crate::hub::{
    AuthorInfo, Credential, HubClient, HubError, SearchPage, SearchParams, Sort, TokenSource,
};
use crate::preview::{self, Previews};
use crate::queue::{self, Queue};
use crate::storage::{Limits, Storage, StorageError};
use crate::token::{self, TokenFile};
use crate::web::{self, Assets};
use crate::{access, archive, events, routes};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

// ---- errors ----

/// Error codes of the API contract (`docs/api.md`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorCode {
    InvalidRequest,
    InvalidPath,
    PathNotAllowed,
    InvalidToken,
    Unauthorized,
    InvalidPassword,
    ForbiddenOrigin,
    HfForbidden,
    NotFound,
    HfNotFound,
    DuplicateJob,
    InvalidState,
    NotInitialized,
    FormChanged,
    UnsupportedMediaType,
    UnreadableFile,
    RateLimited,
    HfUnavailable,
    StorageUnavailable,
    HfRateLimited,
    InsufficientSpace,
    Internal,
}

impl ErrorCode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::InvalidRequest => "invalid_request",
            Self::InvalidPath => "invalid_path",
            Self::PathNotAllowed => "path_not_allowed",
            Self::InvalidToken => "invalid_token",
            Self::Unauthorized => "unauthorized",
            Self::InvalidPassword => "invalid_password",
            Self::ForbiddenOrigin => "forbidden_origin",
            Self::HfForbidden => "hf_forbidden",
            Self::NotFound => "not_found",
            Self::HfNotFound => "hf_not_found",
            Self::DuplicateJob => "duplicate_job",
            Self::InvalidState => "invalid_state",
            Self::NotInitialized => "not_initialized",
            Self::FormChanged => "form_changed",
            Self::UnsupportedMediaType => "unsupported_media_type",
            Self::UnreadableFile => "unreadable_file",
            Self::RateLimited => "rate_limited",
            Self::HfUnavailable => "hf_unavailable",
            Self::StorageUnavailable => "storage_unavailable",
            Self::HfRateLimited => "hf_rate_limited",
            Self::InsufficientSpace => "insufficient_space",
            Self::Internal => "internal",
        }
    }

    pub fn status(self) -> StatusCode {
        match self {
            Self::InvalidRequest
            | Self::InvalidPath
            | Self::PathNotAllowed
            | Self::InvalidToken => StatusCode::BAD_REQUEST,
            Self::Unauthorized | Self::InvalidPassword => StatusCode::UNAUTHORIZED,
            Self::ForbiddenOrigin | Self::HfForbidden => StatusCode::FORBIDDEN,
            Self::NotFound | Self::HfNotFound => StatusCode::NOT_FOUND,
            Self::DuplicateJob | Self::InvalidState | Self::NotInitialized | Self::FormChanged => {
                StatusCode::CONFLICT
            }
            Self::UnsupportedMediaType => StatusCode::UNSUPPORTED_MEDIA_TYPE,
            Self::UnreadableFile => StatusCode::UNPROCESSABLE_ENTITY,
            Self::RateLimited => StatusCode::TOO_MANY_REQUESTS,
            Self::HfUnavailable => StatusCode::BAD_GATEWAY,
            Self::StorageUnavailable | Self::HfRateLimited => StatusCode::SERVICE_UNAVAILABLE,
            Self::InsufficientSpace => StatusCode::INSUFFICIENT_STORAGE,
            Self::Internal => StatusCode::INTERNAL_SERVER_ERROR,
        }
    }
}

/// An API error; renders as `{"error":{"code":"...","message":"..."}}`.
#[derive(Debug)]
pub struct ApiError {
    pub code: ErrorCode,
    pub message: String,
    /// Seconds for the `Retry-After` header (429 and `hf_rate_limited`).
    pub retry_after: Option<u64>,
}

impl ApiError {
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            retry_after: None,
        }
    }

    pub fn with_retry_after(mut self, seconds: u64) -> Self {
        self.retry_after = Some(seconds);
        self
    }

    /// Logs the cause and answers with a generic 500 that leaks nothing.
    pub fn internal(cause: impl std::fmt::Display) -> Self {
        tracing::error!(%cause, "internal error");
        Self::new(ErrorCode::Internal, "Internal error.")
    }

    /// A storage error of a request for files that are there already.
    pub(crate) fn reading(e: StorageError) -> Self {
        match e {
            // The share is not mounted: for these files that is the same as not there.
            StorageError::NotInitialized => Self::new(ErrorCode::StorageUnavailable, e.to_string()),
            other => other.into(),
        }
    }

    pub fn not_found() -> Self {
        Self::new(ErrorCode::NotFound, "Not found.")
    }
}

#[derive(Serialize)]
struct ErrorBody<'a> {
    error: ErrorDetail<'a>,
}

#[derive(Serialize)]
struct ErrorDetail<'a> {
    code: &'a str,
    message: &'a str,
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let body = ErrorBody {
            error: ErrorDetail {
                code: self.code.as_str(),
                message: &self.message,
            },
        };
        let mut response = (self.code.status(), Json(body)).into_response();
        if let Some(secs) = self.retry_after {
            response
                .headers_mut()
                .insert(header::RETRY_AFTER, HeaderValue::from(secs));
        }
        response
    }
}

impl From<HubError> for ApiError {
    fn from(e: HubError) -> Self {
        let message = e.to_string();
        match e {
            HubError::Invalid(_) => Self::new(ErrorCode::InvalidRequest, message),
            HubError::Forbidden | HubError::Refused => Self::new(ErrorCode::HfForbidden, message),
            HubError::NotFound => Self::new(ErrorCode::HfNotFound, message),
            HubError::RateLimited { retry_after_secs } => {
                Self::new(ErrorCode::HfRateLimited, message).with_retry_after(retry_after_secs)
            }
            HubError::Unavailable(_) => Self::new(ErrorCode::HfUnavailable, message),
            HubError::Setup(_) => Self::internal(message),
        }
    }
}

impl From<DbError> for ApiError {
    fn from(e: DbError) -> Self {
        match e {
            DbError::DuplicateJob => Self::new(
                ErrorCode::DuplicateJob,
                "An unfinished job for this repository already exists.",
            ),
            other => Self::internal(other),
        }
    }
}

// ---- extractors that fail with contract errors ----

/// `axum::extract::Query` whose rejection is an [`ApiError`].
pub struct ApiQuery<T>(pub T);

impl<S, T> FromRequestParts<S> for ApiQuery<T>
where
    S: Send + Sync,
    T: DeserializeOwned,
{
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, ApiError> {
        Query::<T>::from_request_parts(parts, state)
            .await
            .map(|Query(v)| Self(v))
            .map_err(|e: QueryRejection| ApiError::new(ErrorCode::InvalidRequest, e.body_text()))
    }
}

/// `axum::Json` as a request extractor whose rejection is an [`ApiError`]. The messages
/// are fixed: those of `serde` quote the body, which can hold a token or personal data.
pub struct ApiJson<T>(pub T);

impl<S, T> FromRequest<S> for ApiJson<T>
where
    S: Send + Sync,
    T: DeserializeOwned,
{
    type Rejection = ApiError;

    async fn from_request(req: Request, state: &S) -> Result<Self, ApiError> {
        Json::<T>::from_request(req, state)
            .await
            .map(|Json(v)| Self(v))
            .map_err(|e: JsonRejection| {
                if e.status() == StatusCode::UNSUPPORTED_MEDIA_TYPE {
                    let message = "The body must have the type application/json.";
                    ApiError::new(ErrorCode::UnsupportedMediaType, message)
                } else {
                    let message = "The body of the request is not valid.";
                    ApiError::new(ErrorCode::InvalidRequest, message)
                }
            })
    }
}

/// A single path segment (a job id) whose rejection is an [`ApiError`].
pub struct ApiPath(pub String);

impl<S: Send + Sync> FromRequestParts<S> for ApiPath {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, ApiError> {
        Path::<String>::from_request_parts(parts, state)
            .await
            .map(|Path(v)| Self(v))
            .map_err(|_: PathRejection| ApiError::not_found())
    }
}

// ---- state and router ----

#[derive(Clone)]
pub struct AppState {
    pub config: Arc<Config>,
    pub db: Db,
    pub hub: HubClient,
    pub auth: Arc<Auth>,
    pub queue: Queue,
    /// Cancelled when the server starts to stop: event streams end at once, so
    /// that the graceful shutdown of the HTTP server does not wait for them.
    pub shutdown: CancellationToken,
    /// Time between two `ping` events of a stream (tests shorten it).
    pub ping_interval: Duration,
    /// The web UI files.
    pub assets: Arc<dyn Assets>,
    /// The token saved in the interface.
    pub token_file: TokenFile,
    /// The threads that read file previews.
    pub previews: Previews,
    /// The download links.
    pub links: Links,
}

#[derive(Debug, thiserror::Error)]
pub enum StartError {
    #[error("cannot set up the Hub client: {0}")]
    Hub(#[from] HubError),
    #[error("cannot start the download queue: {0}")]
    Queue(#[from] queue::StartError),
}

impl AppState {
    /// Starts the download queue with the default limits on the allowed roots of
    /// the configuration. The queue works on the runtime `engine`.
    pub fn new(config: Config, db: Db, engine: &Handle) -> Result<Self, StartError> {
        let storage = Storage::new(config.allowed_roots.clone(), Limits::default(), None);
        Self::with_storage(config, db, storage, engine)
    }

    /// Like [`AppState::new`] with another storage (tests shorten its limits).
    pub fn with_storage(
        config: Config,
        db: Db,
        storage: Storage,
        engine: &Handle,
    ) -> Result<Self, StartError> {
        let hub = HubClient::new(config.hf_base.clone(), config.hf_token.as_ref())?;
        let token_file = TokenFile::new(&config.data_dir);
        if let Some((token, user)) = token_file.load()
            && let Ok(saved) = Credential::new(&token, TokenSource::Ui, user)
        {
            hub.set_credential(Some(saved));
        }
        let auth = Arc::new(Auth::new(&config.password));
        let previews = Previews::new(storage.limits().probe_timeout);
        let queue = Queue::start(db.clone(), hub.clone(), storage, engine)?;
        Ok(Self {
            config: Arc::new(config),
            db,
            hub,
            auth,
            queue,
            shutdown: CancellationToken::new(),
            ping_interval: events::PING_INTERVAL,
            assets: Arc::new(web::Embedded),
            token_file,
            previews,
            links: Links::default(),
        })
    }
}

pub fn router(state: AppState) -> Router {
    // Routes that need a session. The layer also covers the fallback, so an
    // unknown path without a session answers 401, with one 404.
    let protected = Router::new()
        .route("/logout", post(auth::logout))
        .route("/models", get(models))
        .route("/model", get(model))
        .route("/author", get(author))
        .route("/jobs", get(routes::list_jobs).post(routes::create_job))
        .route(
            "/jobs/{id}",
            get(routes::get_job).delete(routes::delete_job),
        )
        .route("/jobs/{id}/pause", post(routes::pause_job))
        .route("/jobs/{id}/resume", post(routes::resume_job))
        .route("/jobs/{id}/retry", post(routes::retry_job))
        .route("/jobs/{id}/cancel", post(routes::cancel_job))
        .route("/jobs/{id}/preview", get(preview::preview))
        .route("/jobs/{id}/link", post(archive::create_link))
        .route(
            "/settings",
            get(routes::get_settings).put(routes::put_settings),
        )
        .route("/token", put(token::put_token).delete(token::delete_token))
        .route(
            "/access-profile",
            get(access::get_profile).put(access::put_profile),
        )
        .route("/access", get(access::get_access).post(access::post_access))
        .route("/storage", get(routes::get_storage))
        .route("/storage/refresh", post(routes::refresh_storage))
        .route("/storage/test", post(routes::test_storage))
        .route("/storage/initialize", post(routes::initialize_storage))
        .route("/storage/move-datasets", post(routes::move_datasets))
        .route("/events", get(events::events))
        .fallback(not_found)
        .layer(middleware::from_fn_with_state(
            state.clone(),
            auth::require_session,
        ));

    let api = Router::new()
        .route("/health", get(health))
        .route("/login", post(auth::login))
        // The token in the path is the permission.
        .route("/download/{token}/{name}", get(archive::download))
        .merge(protected)
        .method_not_allowed_fallback(not_found)
        .layer(middleware::from_fn(auth::guard))
        // Outermost, so that errors of the guard and the session check get it too.
        .layer(middleware::map_response(web::no_store));

    Router::new()
        .nest("/api", api)
        .fallback(web::serve)
        .layer(middleware::map_response(web::security_headers))
        .layer(
            // Method and URI only; headers (cookies, tokens) are never logged.
            TraceLayer::new_for_http()
                .make_span_with(request_span)
                .on_response(DefaultOnResponse::new().level(Level::INFO)),
        )
        .with_state(state)
}

/// Whoever has a download link can use it: its token never reaches the log.
fn request_span(request: &Request) -> tracing::Span {
    let uri = if request.uri().path().starts_with(archive::DOWNLOAD_PATH) {
        format!("{}...", archive::DOWNLOAD_PATH)
    } else {
        request.uri().to_string()
    };
    tracing::info_span!("request", method = %request.method(), %uri, version = ?request.version())
}

async fn not_found() -> ApiError {
    ApiError::not_found()
}

async fn health() -> Json<serde_json::Value> {
    Json(serde_json::json!({ "status": "ok", "version": VERSION }))
}

#[derive(serde::Deserialize)]
struct ModelsQuery {
    kind: Option<RepoKind>,
    q: Option<String>,
    #[serde(default)]
    sort: Sort,
    task: Option<String>,
    library: Option<String>,
    author: Option<String>,
    cursor: Option<String>,
}

async fn models(
    State(state): State<AppState>,
    ApiQuery(query): ApiQuery<ModelsQuery>,
) -> Result<Json<SearchPage>, ApiError> {
    let non_empty = |v: Option<String>| v.filter(|s| !s.is_empty());
    let params = SearchParams {
        kind: query.kind.unwrap_or_default(),
        q: query.q,
        sort: query.sort,
        task: non_empty(query.task),
        library: non_empty(query.library),
        author: non_empty(query.author),
        cursor: non_empty(query.cursor),
    };
    Ok(Json(state.hub.search(&params).await?))
}

#[derive(serde::Deserialize)]
struct ModelQuery {
    kind: Option<RepoKind>,
    id: String,
    revision: Option<String>,
}

async fn model(
    State(state): State<AppState>,
    ApiQuery(query): ApiQuery<ModelQuery>,
) -> Result<Response, ApiError> {
    let revision = query
        .revision
        .filter(|r| !r.is_empty())
        .unwrap_or_else(|| "main".to_owned());
    let kind = query.kind.unwrap_or_default();
    let info = state.hub.model_info(kind, &query.id, &revision).await?;
    Ok(Json(&*info).into_response())
}

#[derive(serde::Deserialize)]
struct AuthorQuery {
    name: String,
}

async fn author(
    State(state): State<AppState>,
    ApiQuery(query): ApiQuery<AuthorQuery>,
) -> Result<Json<AuthorInfo>, ApiError> {
    match state.hub.author_info(&query.name).await {
        Ok(info) => Ok(Json(info)),
        Err(HubError::NotFound) => Err(ApiError::new(
            ErrorCode::HfNotFound,
            "Hugging Face does not know this user or organization.",
        )),
        Err(e) => Err(e.into()),
    }
}
