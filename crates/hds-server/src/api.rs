//! HTTP API: error type, shared state, extractors and the router.
//!
//! Later route groups (jobs, settings, storage, events) add their routes to
//! `protected` in [`router`]; everything there needs a session.

use std::sync::Arc;

use axum::extract::rejection::{JsonRejection, QueryRejection};
use axum::extract::{FromRequest, FromRequestParts, Query, Request, State};
use axum::http::request::Parts;
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router, middleware};
use serde::Serialize;
use serde::de::DeserializeOwned;
use tower_http::trace::{DefaultMakeSpan, DefaultOnResponse, TraceLayer};
use tracing::Level;

use crate::auth::{self, Auth};
use crate::config::Config;
use crate::db::{Db, DbError};
use crate::hub::{HubClient, HubError, SearchPage, SearchParams, Sort};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

// ---- errors ----

/// Error codes of the API contract (`docs/api.md`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorCode {
    InvalidRequest,
    InvalidPath,
    PathNotAllowed,
    Unauthorized,
    InvalidPassword,
    ForbiddenOrigin,
    HfForbidden,
    NotFound,
    HfNotFound,
    DuplicateJob,
    InvalidState,
    NotInitialized,
    UnsupportedMediaType,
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
            Self::Unauthorized => "unauthorized",
            Self::InvalidPassword => "invalid_password",
            Self::ForbiddenOrigin => "forbidden_origin",
            Self::HfForbidden => "hf_forbidden",
            Self::NotFound => "not_found",
            Self::HfNotFound => "hf_not_found",
            Self::DuplicateJob => "duplicate_job",
            Self::InvalidState => "invalid_state",
            Self::NotInitialized => "not_initialized",
            Self::UnsupportedMediaType => "unsupported_media_type",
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
            Self::InvalidRequest | Self::InvalidPath | Self::PathNotAllowed => {
                StatusCode::BAD_REQUEST
            }
            Self::Unauthorized | Self::InvalidPassword => StatusCode::UNAUTHORIZED,
            Self::ForbiddenOrigin | Self::HfForbidden => StatusCode::FORBIDDEN,
            Self::NotFound | Self::HfNotFound => StatusCode::NOT_FOUND,
            Self::DuplicateJob | Self::InvalidState | Self::NotInitialized => StatusCode::CONFLICT,
            Self::UnsupportedMediaType => StatusCode::UNSUPPORTED_MEDIA_TYPE,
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
            HubError::Forbidden => Self::new(ErrorCode::HfForbidden, message),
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
                "An unfinished job for this model already exists.",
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

/// `axum::Json` as a request extractor whose rejection is an [`ApiError`].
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
                let code = if e.status() == StatusCode::UNSUPPORTED_MEDIA_TYPE {
                    ErrorCode::UnsupportedMediaType
                } else {
                    ErrorCode::InvalidRequest
                };
                ApiError::new(code, e.body_text())
            })
    }
}

// ---- state and router ----

#[derive(Clone)]
pub struct AppState {
    pub config: Arc<Config>,
    pub db: Db,
    pub hub: HubClient,
    pub auth: Arc<Auth>,
}

impl AppState {
    pub fn new(config: Config, db: Db) -> Result<Self, HubError> {
        let hub = HubClient::new(config.hf_base.clone(), config.hf_token.as_ref())?;
        let auth = Arc::new(Auth::new(&config.password));
        Ok(Self {
            config: Arc::new(config),
            db,
            hub,
            auth,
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
        .fallback(not_found)
        .layer(middleware::from_fn_with_state(
            state.clone(),
            auth::require_session,
        ));

    let api = Router::new()
        .route("/health", get(health))
        .route("/login", post(auth::login))
        .merge(protected)
        .method_not_allowed_fallback(not_found)
        .layer(middleware::from_fn(auth::guard));

    Router::new()
        .nest("/api", api)
        .layer(
            // Method and URI only; headers (cookies, tokens) are never logged.
            TraceLayer::new_for_http()
                .make_span_with(DefaultMakeSpan::new().level(Level::INFO))
                .on_response(DefaultOnResponse::new().level(Level::INFO)),
        )
        .with_state(state)
}

async fn not_found() -> ApiError {
    ApiError::not_found()
}

async fn health() -> Json<serde_json::Value> {
    Json(serde_json::json!({ "status": "ok", "version": VERSION }))
}

#[derive(serde::Deserialize)]
struct ModelsQuery {
    q: Option<String>,
    #[serde(default)]
    sort: Sort,
    task: Option<String>,
    library: Option<String>,
    cursor: Option<String>,
}

async fn models(
    State(state): State<AppState>,
    ApiQuery(query): ApiQuery<ModelsQuery>,
) -> Result<Json<SearchPage>, ApiError> {
    let non_empty = |v: Option<String>| v.filter(|s| !s.is_empty());
    let params = SearchParams {
        q: query.q,
        sort: query.sort,
        task: non_empty(query.task),
        library: non_empty(query.library),
        cursor: non_empty(query.cursor),
    };
    Ok(Json(state.hub.search(&params).await?))
}

#[derive(serde::Deserialize)]
struct ModelQuery {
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
    let info = state.hub.model_info(&query.id, &revision).await?;
    Ok(Json(&*info).into_response())
}
