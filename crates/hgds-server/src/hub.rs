//! Hugging Face Hub client: search, pinned info and download URLs of models and
//! datasets ("repository" means either).
//!
//! The access token is attached only to requests whose URL has the same origin
//! as the configured Hub base, and is marked sensitive so it never shows up in
//! debug output. Nothing here logs request headers. The token can change at any
//! time; all clones of the client use the new one for their next request.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError, RwLock};
use std::time::{Duration, Instant};

use futures_util::StreamExt;
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
use reqwest::header::{ACCEPT, AUTHORIZATION, HeaderMap, HeaderValue, LINK, LOCATION, RETRY_AFTER};
use reqwest::{RequestBuilder, Response, StatusCode, redirect};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;
use url::Url;

use crate::access::Json;
use crate::config::Secret;
use crate::db::RepoKind;

/// Results per search page.
pub const SEARCH_PAGE_SIZE: usize = 30;
const MAX_QUERY_LEN: usize = 200;
const MAX_TAG_LEN: usize = 64;
const MAX_CURSOR_LEN: usize = 2048;
const MAX_ID_SEGMENT_LEN: usize = 96;
const MAX_REVISION_LEN: usize = 255;
const WHOAMI_BODY_CAP: u64 = 1024 * 1024;
/// A user overview also lists the organizations of the user.
const AUTHOR_BODY_CAP: u64 = 1024 * 1024;
const MAX_USER_LEN: usize = 200;
const SEARCH_BODY_CAP: u64 = 8 * 1024 * 1024;
const INFO_BODY_CAP: u64 = 64 * 1024 * 1024;
const CACHE_MAX_ENTRIES: usize = 64;
const DEFAULT_RETRY_AFTER_SECS: u64 = 60;
const MAX_RETRY_AFTER_SECS: u64 = 3600;

/// Fields the contract needs from the list endpoint (`expand` limits the
/// answer to exactly these).
const SEARCH_FIELDS: [&str; 7] = [
    "author",
    "downloads",
    "likes",
    "lastModified",
    "tags",
    "gated",
    "private",
];
/// The Hub refuses a list of datasets with these.
const MODEL_SEARCH_FIELDS: [&str; 2] = ["pipeline_tag", "library_name"];

/// Everything except unreserved characters is escaped, so "/" becomes `%2F`.
const SEGMENT: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'.')
    .remove(b'_')
    .remove(b'~');

#[derive(Debug, thiserror::Error)]
pub enum HubError {
    #[error("{0}")]
    Invalid(String),
    #[error(
        "Hugging Face denied access: the repository is gated or private, or a token is needed."
    )]
    Forbidden,
    #[error(
        "Hugging Face refused the request for access. Check the answers, or ask on the page of the repository."
    )]
    Refused,
    #[error("Hugging Face does not know this repository or revision.")]
    NotFound,
    #[error("Hugging Face is rate limiting requests; retry in {retry_after_secs} s.")]
    RateLimited { retry_after_secs: u64 },
    #[error("{0}")]
    Unavailable(String),
    #[error("Hub client setup failed: {0}")]
    Setup(String),
}

impl HubError {
    /// Maps a non-success Hub status to the contract error. Also usable by the
    /// downloader for file requests.
    pub fn from_status(status: StatusCode, headers: &HeaderMap) -> Self {
        match status.as_u16() {
            401 | 403 => Self::Forbidden,
            404 => Self::NotFound,
            429 => Self::RateLimited {
                retry_after_secs: retry_after_secs(headers),
            },
            code => Self::Unavailable(format!("Hugging Face answered with status {code}.")),
        }
    }

    pub fn from_transport(e: &reqwest::Error) -> Self {
        if e.is_timeout() {
            Self::Unavailable("Hugging Face did not answer in time.".to_owned())
        } else {
            Self::Unavailable("Could not reach Hugging Face.".to_owned())
        }
    }
}

fn unexpected() -> HubError {
    HubError::Unavailable("Hugging Face sent an unexpected response.".to_owned())
}

/// Seconds to wait after a 429: `Retry-After`, else `t=` of the `RateLimit`
/// header (seconds until the window resets), else a default.
fn retry_after_secs(headers: &HeaderMap) -> u64 {
    let from_retry_after = headers
        .get(RETRY_AFTER)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.trim().parse::<u64>().ok());
    let from_ratelimit = || {
        headers
            .get("ratelimit")
            .and_then(|v| v.to_str().ok())
            .and_then(|v| {
                v.split(';')
                    .find_map(|part| part.trim().strip_prefix("t=")?.trim().parse::<u64>().ok())
            })
    };
    from_retry_after
        .or_else(from_ratelimit)
        .unwrap_or(DEFAULT_RETRY_AFTER_SECS)
        .clamp(1, MAX_RETRY_AFTER_SECS)
}

impl RepoKind {
    /// The name of its part of the Hub API.
    fn api(self) -> &'static str {
        match self {
            Self::Model => "models",
            Self::Dataset => "datasets",
        }
    }

    /// What comes before the id, on the Hub pages and in the download folder.
    pub(crate) fn folder(self) -> Option<&'static str> {
        match self {
            Self::Model => None,
            Self::Dataset => Some("datasets"),
        }
    }
}

// ---- validation ----

fn is_name_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-')
}

/// The id of a repository. The folder of the datasets is not free for a model; some
/// file systems ignore the case of names.
pub fn validate_id(kind: RepoKind, id: &str) -> Result<(), HubError> {
    validate_model_id(id)?;
    let owner = id.split('/').next().unwrap_or(id);
    let datasets = RepoKind::Dataset.folder();
    if kind == RepoKind::Model && datasets.is_some_and(|d| owner.eq_ignore_ascii_case(d)) {
        return Err(HubError::Invalid(format!(
            "Invalid model id {id:?}: the first part must not be \"datasets\"."
        )));
    }
    Ok(())
}

/// `name` or `owner/name`; segments use `[A-Za-z0-9._-]`, never start with a
/// dot and never contain `..`.
fn validate_model_id(id: &str) -> Result<(), HubError> {
    let bad = || HubError::Invalid(format!("Invalid id {id:?}."));
    let segments: Vec<&str> = id.split('/').collect();
    if segments.len() > 2 || id.contains("..") {
        return Err(bad());
    }
    for s in segments {
        if s.is_empty()
            || s.len() > MAX_ID_SEGMENT_LEN
            || s.starts_with('.')
            || !s.chars().all(is_name_char)
        {
            return Err(bad());
        }
    }
    Ok(())
}

/// The name of a user or an organization: one segment of an id, which does not
/// start with `-` either.
pub fn validate_author(name: &str) -> Result<(), HubError> {
    if name.contains('/') || name.starts_with('-') || validate_model_id(name).is_err() {
        return Err(HubError::Invalid(format!("Invalid author {name:?}.")));
    }
    Ok(())
}

/// A branch, tag or commit. May contain `/` (for example `refs/pr/1`).
pub fn validate_revision(rev: &str) -> Result<(), HubError> {
    let bad = || HubError::Invalid(format!("Invalid revision {rev:?}."));
    if rev.is_empty() || rev.len() > MAX_REVISION_LEN || rev.contains("..") {
        return Err(bad());
    }
    for s in rev.split('/') {
        if s.is_empty() || s.starts_with('.') || !s.chars().all(is_name_char) {
            return Err(bad());
        }
    }
    Ok(())
}

/// A full commit hash (40 hex digits), in lower case. The Hub also accepts short
/// hashes, so it cannot do this check.
pub fn parse_commit(commit: &str) -> Result<String, HubError> {
    if !is_hex(commit, 40) {
        return Err(HubError::Invalid(format!("Invalid commit {commit:?}.")));
    }
    Ok(commit.to_ascii_lowercase())
}

/// A repository-relative file path: no empty, `.` or `..` segments, no control characters.
pub fn validate_file_path(path: &str) -> bool {
    !path.is_empty()
        && !path.chars().any(char::is_control)
        && path
            .split('/')
            .all(|s| !s.is_empty() && s != "." && s != "..")
}

fn validate_tag(name: &str, value: &str) -> Result<(), HubError> {
    let ok = !value.is_empty()
        && value.len() <= MAX_TAG_LEN
        && value
            .chars()
            .all(|c| is_name_char(c) || matches!(c, ':' | '+'));
    if ok {
        Ok(())
    } else {
        Err(HubError::Invalid(format!("Invalid {name} filter.")))
    }
}

/// Cursors are opaque Hub tokens (base64 text); anything else is refused.
fn valid_cursor(c: &str) -> bool {
    !c.is_empty()
        && c.len() <= MAX_CURSOR_LEN
        && c.chars().all(|c| {
            c.is_ascii_alphanumeric() || matches!(c, '+' | '/' | '=' | '_' | '-' | '.' | '~')
        })
}

fn is_hex(s: &str, len: usize) -> bool {
    s.len() == len && s.bytes().all(|b| b.is_ascii_hexdigit())
}

fn encode_segment(s: &str) -> String {
    utf8_percent_encode(s, SEGMENT).to_string()
}

fn encode_path(path: &str) -> String {
    path.split('/')
        .map(encode_segment)
        .collect::<Vec<_>>()
        .join("/")
}

// ---- public data types ----

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Sort {
    #[default]
    Trending,
    Downloads,
    Likes,
    Modified,
}

impl Sort {
    fn hub_value(self) -> &'static str {
        match self {
            Self::Trending => "trendingScore",
            Self::Downloads => "downloads",
            Self::Likes => "likes",
            Self::Modified => "lastModified",
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct SearchParams {
    pub kind: RepoKind,
    pub q: Option<String>,
    pub sort: Sort,
    pub task: Option<String>,
    pub library: Option<String>,
    /// Only the repositories of this user or organization.
    pub author: Option<String>,
    pub cursor: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ModelSummary {
    pub kind: RepoKind,
    pub id: String,
    pub author: Option<String>,
    pub downloads: u64,
    pub likes: u64,
    pub last_modified: Option<String>,
    pub pipeline_tag: Option<String>,
    pub library_name: Option<String>,
    pub tags: Vec<String>,
    pub gated: bool,
    pub private: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct SearchPage {
    pub items: Vec<ModelSummary>,
    pub next_cursor: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ModelFile {
    pub path: String,
    pub size: u64,
    pub lfs: bool,
    /// Git blob sha1 (`blobId`); internal, for the downloader.
    #[serde(skip_serializing)]
    pub blob_id: String,
    /// LFS sha256, lowercase hex; internal, for the downloader.
    #[serde(skip_serializing)]
    pub sha256: Option<String>,
}

/// Who answers a request for access: the Hub at once, or the authors.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum GateMode {
    Auto,
    Manual,
}

/// What the Hub says about access to a repository.
pub struct AccessInfo {
    pub kind: RepoKind,
    /// The current id; the Hub also answers to the old id of a renamed repository.
    pub id: String,
    pub gated: Option<GateMode>,
    /// The metadata of the card.
    pub card: Json,
    pub files: Vec<String>,
}

/// Whether the token may download a file of a gated repository.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileAccess {
    Granted,
    NotAsked,
    Pending,
    Rejected,
    Unknown,
}

#[derive(Debug, Clone, Serialize)]
pub struct ModelInfo {
    pub kind: RepoKind,
    pub id: String,
    pub author: Option<String>,
    pub commit: String,
    pub revision: String,
    pub downloads: u64,
    pub likes: u64,
    pub last_modified: Option<String>,
    pub pipeline_tag: Option<String>,
    pub library_name: Option<String>,
    pub license: Option<String>,
    pub tags: Vec<String>,
    pub gated: bool,
    pub private: bool,
    pub total_size: u64,
    pub files: Vec<ModelFile>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum AuthorKind {
    Org,
    User,
}

/// The profile of a user or an organization.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AuthorInfo {
    pub name: String,
    pub fullname: Option<String>,
    pub kind: AuthorKind,
    pub num_models: Option<u64>,
    pub num_datasets: Option<u64>,
    pub num_followers: Option<u64>,
    pub verified: bool,
    pub pro: bool,
}

// ---- Hub wire types ----

/// The Hub sends `false`, `"auto"` or `"manual"`.
#[derive(Debug, Default, Deserialize)]
#[serde(untagged)]
enum Gated {
    Flag(bool),
    Mode(String),
    #[default]
    Absent,
}

impl Gated {
    fn is_gated(&self) -> bool {
        match self {
            Self::Flag(b) => *b,
            Self::Mode(m) => m != "false",
            Self::Absent => false,
        }
    }

    fn mode(&self) -> Option<GateMode> {
        match self {
            Self::Mode(m) if m == "auto" => Some(GateMode::Auto),
            other => other.is_gated().then_some(GateMode::Manual),
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawSummary {
    id: String,
    author: Option<String>,
    #[serde(default)]
    downloads: u64,
    #[serde(default)]
    likes: u64,
    last_modified: Option<String>,
    #[serde(rename = "pipeline_tag")]
    pipeline_tag: Option<String>,
    #[serde(rename = "library_name")]
    library_name: Option<String>,
    #[serde(default)]
    tags: Vec<String>,
    #[serde(default)]
    gated: Gated,
    #[serde(default)]
    private: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawInfo {
    id: String,
    sha: String,
    author: Option<String>,
    #[serde(default)]
    downloads: u64,
    #[serde(default)]
    likes: u64,
    last_modified: Option<String>,
    #[serde(rename = "pipeline_tag")]
    pipeline_tag: Option<String>,
    #[serde(rename = "library_name")]
    library_name: Option<String>,
    #[serde(default)]
    tags: Vec<String>,
    #[serde(default)]
    gated: Gated,
    #[serde(default)]
    private: bool,
    #[serde(default)]
    siblings: Vec<RawSibling>,
}

#[derive(Deserialize)]
struct RawSibling {
    rfilename: String,
    #[serde(rename = "blobId")]
    blob_id: String,
    size: u64,
    lfs: Option<RawLfs>,
}

#[derive(Deserialize)]
struct RawLfs {
    sha256: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawAccess {
    id: String,
    #[serde(default)]
    gated: Gated,
    #[serde(default)]
    card_data: Json,
    #[serde(default)]
    siblings: Vec<RawName>,
}

#[derive(Deserialize)]
struct RawName {
    rfilename: String,
}

/// `/api/organizations/{name}/overview` or `/api/users/{name}/overview`. The
/// avatar and the organizations of a user are not read.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawOverview {
    name: Option<String>,
    fullname: Option<String>,
    num_models: Option<u64>,
    num_datasets: Option<u64>,
    num_followers: Option<u64>,
    is_verified: Option<bool>,
    is_pro: Option<bool>,
}

impl RawOverview {
    /// The Hub sends the name with its own case; a user overview has no name.
    fn into_author(self, kind: AuthorKind, asked: &str) -> AuthorInfo {
        let name = self.name.filter(|n| validate_author(n).is_ok());
        AuthorInfo {
            name: name.unwrap_or_else(|| asked.to_owned()),
            fullname: self.fullname,
            kind,
            num_models: self.num_models,
            num_datasets: self.num_datasets,
            num_followers: self.num_followers,
            verified: self.is_verified.unwrap_or(false),
            pro: self.is_pro.unwrap_or(false),
        }
    }
}

/// The name in an overview URL (`…/api/users/<name>/overview`), if it is a valid name.
fn overview_name(url: &Url) -> Option<String> {
    let mut parts = url.path_segments()?.rev();
    if parts.next()? != "overview" {
        return None;
    }
    let name = percent_encoding::percent_decode_str(parts.next()?)
        .decode_utf8()
        .ok()?
        .into_owned();
    validate_author(&name).ok()?;
    Some(name)
}

/// Normalizes a Hub timestamp ("...:37.000Z") to second precision; `None` if unparsable.
fn normalize_time(raw: Option<String>) -> Option<String> {
    let t = OffsetDateTime::parse(raw.as_deref()?, &Rfc3339).ok()?;
    t.replace_nanosecond(0).ok()?.format(&Rfc3339).ok()
}

impl RawSummary {
    fn into_summary(self, kind: RepoKind) -> ModelSummary {
        let model_only = |v: Option<String>| v.filter(|_| kind == RepoKind::Model);
        ModelSummary {
            kind,
            id: self.id,
            author: self.author,
            downloads: self.downloads,
            likes: self.likes,
            last_modified: normalize_time(self.last_modified),
            pipeline_tag: model_only(self.pipeline_tag),
            library_name: model_only(self.library_name),
            tags: self.tags,
            gated: self.gated.is_gated(),
            private: self.private,
        }
    }
}

impl RawInfo {
    fn into_info(self, kind: RepoKind, revision: &str) -> Result<ModelInfo, HubError> {
        let model_only = |v: Option<String>| v.filter(|_| kind == RepoKind::Model);
        validate_id(kind, &self.id).map_err(|_| unexpected())?;
        if !is_hex(&self.sha, 40) {
            return Err(unexpected());
        }
        let mut files = Vec::with_capacity(self.siblings.len());
        let mut total_size = 0u64;
        for s in self.siblings {
            let sha256 = s.lfs.map(|l| l.sha256.to_ascii_lowercase());
            if !validate_file_path(&s.rfilename)
                || !is_hex(&s.blob_id, 40)
                || sha256.as_deref().is_some_and(|h| !is_hex(h, 64))
            {
                return Err(unexpected());
            }
            total_size = total_size.saturating_add(s.size);
            files.push(ModelFile {
                lfs: sha256.is_some(),
                path: s.rfilename,
                size: s.size,
                blob_id: s.blob_id.to_ascii_lowercase(),
                sha256,
            });
        }
        let license = self
            .tags
            .iter()
            .find_map(|t| t.strip_prefix("license:"))
            .map(str::to_owned);
        Ok(ModelInfo {
            kind,
            id: self.id,
            author: self.author,
            commit: self.sha.to_ascii_lowercase(),
            revision: revision.to_owned(),
            downloads: self.downloads,
            likes: self.likes,
            last_modified: normalize_time(self.last_modified),
            pipeline_tag: model_only(self.pipeline_tag),
            library_name: model_only(self.library_name),
            license,
            tags: self.tags,
            gated: self.gated.is_gated(),
            private: self.private,
            total_size,
            files,
        })
    }
}

// ---- cache ----

type InfoKey = (RepoKind, String, String);

/// Small bounded cache of info keyed by (kind, id, revision).
struct InfoCache {
    ttl: Duration,
    /// Counts the changes of the token: info that was asked for before a change
    /// may belong to another account.
    epoch: u64,
    entries: HashMap<InfoKey, (Instant, Arc<ModelInfo>)>,
}

impl InfoCache {
    fn get(&self, key: &InfoKey, now: Instant) -> Option<Arc<ModelInfo>> {
        let (at, info) = self.entries.get(key)?;
        (now.duration_since(*at) < self.ttl).then(|| Arc::clone(info))
    }

    fn put(&mut self, epoch: u64, key: InfoKey, info: Arc<ModelInfo>, now: Instant) {
        if epoch != self.epoch {
            return;
        }
        let ttl = self.ttl;
        self.entries
            .retain(|_, (at, _)| now.duration_since(*at) < ttl);
        if self.entries.len() >= CACHE_MAX_ENTRIES && !self.entries.contains_key(&key) {
            let oldest = self
                .entries
                .iter()
                .min_by_key(|(_, (at, _))| *at)
                .map(|(k, _)| k.clone());
            if let Some(k) = oldest {
                self.entries.remove(&k);
            }
        }
        self.entries.insert(key, (now, info));
    }

    fn forget(&mut self) {
        self.epoch += 1;
        self.entries.clear();
    }
}

// ---- client ----

#[derive(Debug, Clone)]
pub struct HubOptions {
    /// Total time allowed for one API call.
    pub api_timeout: Duration,
    /// How long model info stays cached.
    pub cache_ttl: Duration,
}

impl Default for HubOptions {
    fn default() -> Self {
        Self {
            api_timeout: Duration::from_secs(30),
            cache_ttl: Duration::from_secs(60),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum TokenSource {
    Ui,
    Env,
}

/// Where the current token comes from, and whose it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Account {
    pub source: TokenSource,
    pub user: Option<String>,
}

/// A token that is ready to be sent.
#[derive(Debug)]
pub struct Credential {
    header: HeaderValue,
    account: Account,
}

impl Credential {
    pub fn set_user(&mut self, user: String) {
        self.account.user = Some(user);
    }

    pub fn new(
        token: &Secret,
        source: TokenSource,
        user: Option<String>,
    ) -> Result<Self, HubError> {
        let mut header = HeaderValue::from_str(&format!("Bearer {}", token.expose()))
            .map_err(|_| HubError::Setup("the token has invalid characters".to_owned()))?;
        header.set_sensitive(true);
        Ok(Self {
            header,
            account: Account { source, user },
        })
    }
}

struct Inner {
    base: Url,
    credential: RwLock<Option<Credential>>,
    api: reqwest::Client,
    /// Like `api`, but does not follow redirects.
    direct: reqwest::Client,
    download: reqwest::Client,
    cache: Mutex<InfoCache>,
}

/// Cheap to clone; clones share connections and the cache.
#[derive(Clone)]
pub struct HubClient {
    inner: Arc<Inner>,
}

impl HubClient {
    pub fn new(base: Url, token: Option<&Secret>) -> Result<Self, HubError> {
        Self::with_options(base, token, HubOptions::default())
    }

    pub fn with_options(
        base: Url,
        token: Option<&Secret>,
        options: HubOptions,
    ) -> Result<Self, HubError> {
        let credential = token
            .map(|t| Credential::new(t, TokenSource::Env, None))
            .transpose()
            .map_err(|_| HubError::Setup("HF_TOKEN has invalid characters".to_owned()))?;
        let user_agent = concat!("hgds/", env!("CARGO_PKG_VERSION"));
        let setup = |e: reqwest::Error| HubError::Setup(e.without_url().to_string());
        let api = || {
            reqwest::Client::builder()
                .user_agent(user_agent)
                .connect_timeout(Duration::from_secs(10))
                .timeout(options.api_timeout)
        };
        let direct = api()
            .redirect(redirect::Policy::none())
            .build()
            .map_err(setup)?;
        let api = api().build().map_err(setup)?;
        // No total timeout: file bodies are streamed for a long time. A stalled
        // connection still fails through the read timeout.
        let download = reqwest::Client::builder()
            .user_agent(user_agent)
            .connect_timeout(Duration::from_secs(15))
            .read_timeout(Duration::from_secs(60))
            .build()
            .map_err(setup)?;
        Ok(Self {
            inner: Arc::new(Inner {
                base,
                credential: RwLock::new(credential),
                api,
                direct,
                download,
                cache: Mutex::new(InfoCache {
                    ttl: options.cache_ttl,
                    epoch: 0,
                    entries: HashMap::new(),
                }),
            }),
        })
    }

    /// Uses another token from now on, in all clones of this client. Requests that
    /// are already sent keep the old one.
    pub fn set_credential(&self, credential: Option<Credential>) {
        *self
            .inner
            .credential
            .write()
            .unwrap_or_else(PoisonError::into_inner) = credential;
        // After the change: info with the old token always has an old epoch.
        self.cache().forget();
    }

    /// The account of the current token; `None` without a token.
    pub fn account(&self) -> Option<Account> {
        self.credential().as_ref().map(|c| c.account.clone())
    }

    fn credential(&self) -> std::sync::RwLockReadGuard<'_, Option<Credential>> {
        self.inner
            .credential
            .read()
            .unwrap_or_else(PoisonError::into_inner)
    }

    fn base_str(&self) -> &str {
        self.inner.base.as_str().trim_end_matches('/')
    }

    /// The page of a repository on the Hub.
    pub fn page_url(&self, kind: RepoKind, id: &str) -> String {
        let folder = kind.folder().map(|f| format!("/{f}")).unwrap_or_default();
        format!("{}{folder}/{}", self.base_str(), encode_path(id))
    }

    /// `{base}/api/models/{id}` or `{base}/api/datasets/{id}`, and what follows.
    fn api_url(&self, kind: RepoKind, id: &str, rest: &str) -> Result<Url, HubError> {
        let (base, api, id) = (self.base_str(), kind.api(), encode_path(id));
        Url::parse(&format!("{base}/api/{api}/{id}{rest}"))
            .map_err(|_| HubError::Invalid("Invalid URL of a repository.".to_owned()))
    }

    fn same_origin_as_base(&self, url: &Url) -> bool {
        let base = &self.inner.base;
        url.scheme() == base.scheme()
            && url.host_str() == base.host_str()
            && url.port_or_known_default() == base.port_or_known_default()
    }

    /// A GET request for a file download (no total timeout, no compression),
    /// carrying the token only when `url` is on the Hub host. Redirects to
    /// other hosts (the CDN) drop the token.
    pub fn download_request(&self, url: &Url) -> RequestBuilder {
        let rb = self.inner.download.get(url.clone());
        self.with_token(rb, url)
    }

    fn with_token(&self, rb: RequestBuilder, url: &Url) -> RequestBuilder {
        match &*self.credential() {
            Some(c) if self.same_origin_as_base(url) => rb.header(AUTHORIZATION, c.header.clone()),
            _ => rb,
        }
    }

    /// URL of a file at a revision (use the pinned commit): `{page}/resolve/{rev}/{path}`.
    /// The revision is one segment (`/` becomes `%2F`); the path is encoded per segment.
    /// Only the shape of the id is checked, so that stored jobs always work.
    pub fn resolve_url(
        &self,
        kind: RepoKind,
        id: &str,
        revision: &str,
        path: &str,
    ) -> Result<Url, HubError> {
        validate_model_id(id)?;
        validate_revision(revision)?;
        if !validate_file_path(path) {
            return Err(HubError::Invalid(format!("Invalid file path {path:?}.")));
        }
        let url = format!(
            "{}/resolve/{}/{}",
            self.page_url(kind, id),
            encode_segment(revision),
            encode_path(path)
        );
        Url::parse(&url).map_err(|_| HubError::Invalid("Invalid download URL.".to_owned()))
    }

    async fn get(&self, url: Url, body_cap: u64) -> Result<(bytes::Bytes, HeaderMap), HubError> {
        let (body, headers, _) = self.get_final(url, body_cap).await?;
        Ok((body, headers))
    }

    /// Like [`get`](Self::get), and also gives the URL after the redirects.
    async fn get_final(
        &self,
        url: Url,
        body_cap: u64,
    ) -> Result<(bytes::Bytes, HeaderMap, Url), HubError> {
        let rb = self
            .inner
            .api
            .get(url.clone())
            .header(ACCEPT, "application/json");
        let resp = self
            .with_token(rb, &url)
            .send()
            .await
            .map_err(|e| HubError::from_transport(&e))?;
        let status = resp.status();
        if !status.is_success() {
            return Err(HubError::from_status(status, resp.headers()));
        }
        let headers = resp.headers().clone();
        let last = resp.url().clone();
        Ok((read_body(resp, body_cap).await?, headers, last))
    }

    /// The user name of a token that is not in use yet; `None` when the Hub
    /// refuses the token.
    pub async fn whoami(&self, candidate: &Credential) -> Result<Option<String>, HubError> {
        #[derive(Deserialize)]
        struct Raw {
            name: String,
        }
        // Built from the base and without redirects: the token stays on the Hub.
        let resp = self
            .inner
            .direct
            .get(format!("{}/api/whoami-v2", self.base_str()))
            .header(ACCEPT, "application/json")
            .header(AUTHORIZATION, candidate.header.clone())
            .send()
            .await
            .map_err(|e| HubError::from_transport(&e))?;
        let status = resp.status();
        match status.as_u16() {
            200..=299 => {}
            400 | 401 | 403 => return Ok(None),
            429 => return Err(HubError::from_status(status, resp.headers())),
            code => {
                return Err(HubError::Unavailable(format!(
                    "Hugging Face answered with status {code}."
                )));
            }
        }
        let body = read_body(resp, WHOAMI_BODY_CAP).await?;
        let raw: Raw = serde_json::from_slice(&body).map_err(|_| unexpected())?;
        if raw.name.is_empty()
            || raw.name.len() > MAX_USER_LEN
            || raw.name.chars().any(char::is_control)
        {
            return Err(unexpected());
        }
        Ok(Some(raw.name))
    }

    /// The gate and the card; always asks the Hub.
    pub async fn access_info(&self, kind: RepoKind, id: &str) -> Result<AccessInfo, HubError> {
        validate_id(kind, id)?;
        let url = self.api_url(kind, id, "")?;
        let (body, _) = self.get(url, INFO_BODY_CAP).await?;
        let raw: RawAccess = serde_json::from_slice(&body).map_err(|_| unexpected())?;
        validate_id(kind, &raw.id).map_err(|_| unexpected())?;
        Ok(AccessInfo {
            kind,
            gated: raw.gated.mode(),
            id: raw.id,
            card: raw.card_data,
            files: raw.siblings.into_iter().map(|s| s.rfilename).collect(),
        })
    }

    /// Asks the Hub for a file, without its body and without going to the CDN.
    pub async fn file_access(&self, kind: RepoKind, id: &str, path: &str) -> FileAccess {
        let Ok(url) = self.resolve_url(kind, id, "main", path) else {
            return FileAccess::Unknown;
        };
        let rb = self.inner.direct.head(url.clone());
        let Ok(resp) = self.with_token(rb, &url).send().await else {
            return FileAccess::Unknown;
        };
        match resp.status().as_u16() {
            200..=299 => FileAccess::Granted,
            300..=399 if !self.leads_to_login(&url, resp.headers()) => FileAccess::Granted,
            401 | 403 => refused_access(resp.headers()),
            _ => FileAccess::Unknown,
        }
    }

    /// Sends the answers of an access form. The Hub takes them with a redirect to the
    /// page of the repository. No other redirect counts, and 307 and 308 ask to send
    /// the answers once more.
    pub async fn ask_access<T: Serialize>(
        &self,
        kind: RepoKind,
        id: &str,
        answers: &T,
    ) -> Result<(), HubError> {
        validate_id(kind, id)?;
        let url = Url::parse(&format!("{}/ask-access", self.page_url(kind, id)))
            .map_err(|_| HubError::Invalid("Invalid URL of a repository.".to_owned()))?;
        let rb = self
            .inner
            .direct
            .post(url.clone())
            .header(ACCEPT, "application/json")
            .json(answers);
        let resp = self
            .with_token(rb, &url)
            .send()
            .await
            .map_err(|e| HubError::from_transport(&e))?;
        let status = resp.status();
        match status.as_u16() {
            200..=299 => Ok(()),
            300..=399 if self.leads_to_login(&url, resp.headers()) => Err(HubError::Refused),
            301..=303 if self.leads_to_page(kind, id, &url, resp.headers()) => Ok(()),
            300..=399 => Err(unexpected()),
            404 | 408 | 429 => Err(HubError::from_status(status, resp.headers())),
            400..=499 => Err(HubError::Refused),
            _ => Err(HubError::from_status(status, resp.headers())),
        }
    }

    fn leads_to_page(&self, kind: RepoKind, id: &str, from: &Url, headers: &HeaderMap) -> bool {
        let page = Url::parse(&self.page_url(kind, id));
        location(from, headers)
            .zip(page.ok())
            .is_some_and(|(target, page)| {
                self.same_origin_as_base(&target)
                    && target.path().trim_end_matches('/') == page.path()
            })
    }

    /// The Hub sends clients that it does not know to its login page.
    fn leads_to_login(&self, from: &Url, headers: &HeaderMap) -> bool {
        location(from, headers).is_some_and(|target| {
            let base = self.inner.base.path().trim_end_matches('/');
            let page = target.path().strip_prefix(base).unwrap_or(target.path());
            self.same_origin_as_base(&target)
                && matches!(page.trim_end_matches('/'), "/login" | "/join")
        })
    }

    /// Lists repositories. Paging is by the Hub's opaque cursor.
    pub async fn search(&self, p: &SearchParams) -> Result<SearchPage, HubError> {
        let q = p.q.as_deref().map(str::trim).filter(|q| !q.is_empty());
        if let Some(q) = q
            && (q.len() > MAX_QUERY_LEN || q.chars().any(char::is_control))
        {
            return Err(HubError::Invalid("The search text is too long.".to_owned()));
        }
        if let Some(t) = &p.task {
            validate_tag("task", t)?;
        }
        if let Some(l) = &p.library {
            validate_tag("library", l)?;
        }
        if let Some(a) = &p.author {
            validate_author(a)?;
        }
        if let Some(c) = &p.cursor
            && !valid_cursor(c)
        {
            return Err(HubError::Invalid("Invalid cursor.".to_owned()));
        }

        let is_model = p.kind == RepoKind::Model;
        let mut url = Url::parse(&format!("{}/api/{}", self.base_str(), p.kind.api()))
            .map_err(|_| HubError::Setup("invalid Hub base URL".to_owned()))?;
        {
            let mut qp = url.query_pairs_mut();
            if let Some(q) = q {
                qp.append_pair("search", q);
            }
            qp.append_pair("sort", p.sort.hub_value());
            qp.append_pair("direction", "-1");
            qp.append_pair("limit", &SEARCH_PAGE_SIZE.to_string());
            match &p.task {
                Some(t) if is_model => qp.append_pair("pipeline_tag", t),
                Some(t) => qp.append_pair("filter", &format!("task_categories:{t}")),
                None => &mut qp,
            };
            match &p.library {
                Some(l) if is_model => qp.append_pair("filter", l),
                Some(l) => qp.append_pair("filter", &format!("format:{l}")),
                None => &mut qp,
            };
            if let Some(a) = &p.author {
                qp.append_pair("author", a);
            }
            let more = MODEL_SEARCH_FIELDS.iter().filter(|_| is_model);
            for field in SEARCH_FIELDS.iter().chain(more) {
                qp.append_pair("expand", field);
            }
            if let Some(c) = &p.cursor {
                qp.append_pair("cursor", c);
            }
        }

        let (body, headers) = self.get(url, SEARCH_BODY_CAP).await?;
        let raw: Vec<RawSummary> = serde_json::from_slice(&body).map_err(|_| unexpected())?;
        let next_cursor = next_cursor(&headers)?;
        Ok(SearchPage {
            items: raw.into_iter().map(|r| r.into_summary(p.kind)).collect(),
            next_cursor,
        })
    }

    /// The profile of a user or an organization. The Hub answers 404 for a user at
    /// the organization path, and 401 for anything that it does not know when no
    /// token is set: both lead to the user path, and to `NotFound` there.
    pub async fn author_info(&self, name: &str) -> Result<AuthorInfo, HubError> {
        let missing = |e: &HubError| matches!(e, HubError::NotFound | HubError::Forbidden);
        let (kind, (body, canonical)) = match self.overview(name, AuthorKind::Org).await {
            Ok(found) => (AuthorKind::Org, found),
            Err(e) if missing(&e) => match self.overview(name, AuthorKind::User).await {
                Ok(found) => (AuthorKind::User, found),
                Err(e) if missing(&e) => return Err(HubError::NotFound),
                Err(e) => return Err(e),
            },
            Err(e) => return Err(e),
        };
        let raw: RawOverview = serde_json::from_slice(&body).map_err(|_| unexpected())?;
        Ok(raw.into_author(kind, canonical.as_deref().unwrap_or(name)))
    }

    /// The overview, and the name in the URL after the redirects. The Hub finds a
    /// name in any case and redirects a user to the right case (`Julien-C` to
    /// `julien-c`), but its `author=` search needs the right case.
    async fn overview(
        &self,
        name: &str,
        kind: AuthorKind,
    ) -> Result<(bytes::Bytes, Option<String>), HubError> {
        let (body, _, last) = self
            .get_final(self.overview_url(name, kind)?, AUTHOR_BODY_CAP)
            .await?;
        Ok((body, overview_name(&last)))
    }

    /// `{base}/api/organizations/{name}/overview` or `{base}/api/users/{name}/overview`;
    /// `name` is checked, then is one encoded path segment.
    fn overview_url(&self, name: &str, kind: AuthorKind) -> Result<Url, HubError> {
        validate_author(name)?;
        let group = match kind {
            AuthorKind::Org => "organizations",
            AuthorKind::User => "users",
        };
        let mut url = self.inner.base.clone();
        url.set_query(None);
        url.set_fragment(None);
        url.path_segments_mut()
            .map_err(|()| HubError::Setup("invalid Hub base URL".to_owned()))?
            .pop_if_empty()
            .extend(["api", group, name, "overview"]);
        Ok(url)
    }

    /// Info pinned to the commit of `revision`, cached for the configured TTL.
    pub async fn model_info(
        &self,
        kind: RepoKind,
        id: &str,
        revision: &str,
    ) -> Result<Arc<ModelInfo>, HubError> {
        validate_id(kind, id)?;
        validate_revision(revision)?;
        let key = (kind, id.to_owned(), revision.to_owned());
        if let Some(hit) = self.cache().get(&key, Instant::now()) {
            return Ok(hit);
        }
        self.fetch_info(key).await
    }

    /// Like [`model_info`](Self::model_info) but always asks the Hub (use when
    /// pinning a job to a commit) and refreshes the cache.
    pub async fn model_info_fresh(
        &self,
        kind: RepoKind,
        id: &str,
        revision: &str,
    ) -> Result<Arc<ModelInfo>, HubError> {
        validate_id(kind, id)?;
        validate_revision(revision)?;
        self.fetch_info((kind, id.to_owned(), revision.to_owned()))
            .await
    }

    async fn fetch_info(&self, key: InfoKey) -> Result<Arc<ModelInfo>, HubError> {
        let (kind, id, revision) = &key;
        let rest = format!("/revision/{}?blobs=true", encode_segment(revision));
        let url = self.api_url(*kind, id, &rest)?;
        // Read before the token is.
        let epoch = self.cache().epoch;
        let (body, _) = self.get(url, INFO_BODY_CAP).await?;
        let raw: RawInfo = serde_json::from_slice(&body).map_err(|_| unexpected())?;
        let info = Arc::new(raw.into_info(*kind, revision)?);
        self.cache()
            .put(epoch, key, Arc::clone(&info), Instant::now());
        Ok(info)
    }

    fn cache(&self) -> std::sync::MutexGuard<'_, InfoCache> {
        self.inner
            .cache
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }
}

async fn read_body(resp: Response, cap: u64) -> Result<bytes::Bytes, HubError> {
    if resp.content_length().is_some_and(|l| l > cap) {
        return Err(unexpected());
    }
    let mut body = Vec::new();
    let mut stream = resp.bytes_stream();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|e| HubError::from_transport(&e))?;
        if (body.len() + chunk.len()) as u64 > cap {
            return Err(unexpected());
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body.into())
}

/// The target of a redirect.
fn location(from: &Url, headers: &HeaderMap) -> Option<Url> {
    from.join(headers.get(LOCATION)?.to_str().ok()?).ok()
}

/// Why the Hub refuses a file, from its error headers. The message names the
/// repository: every phrase has a space, which no id has.
fn refused_access(headers: &HeaderMap) -> FileAccess {
    let text = |name: &str| headers.get(name).and_then(|v| v.to_str().ok());
    if text("x-error-code") != Some("GatedRepo") {
        return FileAccess::Unknown;
    }
    let message = text("x-error-message").unwrap_or("").to_ascii_lowercase();
    if message.contains("awaiting a review") {
        FileAccess::Pending
    } else if message.contains("has been rejected") {
        FileAccess::Rejected
    } else if message.contains("is restricted") || message.contains("not in the authorized list") {
        FileAccess::NotAsked
    } else {
        FileAccess::Unknown
    }
}

/// Finds `rel="next"` in the `Link` headers and returns its `cursor` value.
fn next_cursor(headers: &HeaderMap) -> Result<Option<String>, HubError> {
    for value in headers.get_all(LINK) {
        let Ok(text) = value.to_str() else { continue };
        for link in text.split("<").skip(1) {
            let Some((target, params)) = link.split_once('>') else {
                continue;
            };
            let is_next = params.split(';').any(|p| {
                matches!(
                    p.trim().trim_end_matches(',').trim(),
                    "rel=\"next\"" | "rel=next"
                )
            });
            if !is_next {
                continue;
            }
            let Ok(url) = Url::parse(target) else {
                return Err(unexpected());
            };
            return match url.query_pairs().find(|(k, _)| k == "cursor") {
                Some((_, c)) if valid_cursor(&c) => Ok(Some(c.into_owned())),
                _ => Err(unexpected()),
            };
        }
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn model_id_rules() {
        for ok in ["gpt2", "openai-community/gpt2", "a/b.c_d-e", "x1/Y-2.5"] {
            assert!(validate_model_id(ok).is_ok(), "{ok}");
        }
        for bad in [
            "",
            "/",
            "a/",
            "/a",
            "a/b/c",
            "..",
            "a/..",
            "../a",
            "a..b",
            ".hidden",
            "a/.hidden",
            "a b",
            "a/b?x",
            "a%2Fb",
            "a\\b",
            "über/x",
            &"x".repeat(97),
        ] {
            assert!(validate_model_id(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn the_folder_of_the_datasets_is_not_free_for_a_model() {
        for id in ["datasets/x", "Datasets/x", "DATASETS/x", "datasets"] {
            assert!(validate_id(RepoKind::Model, id).is_err(), "{id}");
            assert!(validate_id(RepoKind::Dataset, id).is_ok(), "{id}");
        }
        for id in ["datasets-org/x", "x/datasets", "dataset/x"] {
            assert!(validate_id(RepoKind::Model, id).is_ok(), "{id}");
        }
        for kind in [RepoKind::Model, RepoKind::Dataset] {
            for bad in ["", "..", "../x", "x/..", "a/b/c", "datasets/a/b"] {
                assert!(validate_id(kind, bad).is_err(), "{bad}");
            }
        }
    }

    #[test]
    fn author_rules() {
        for ok in ["Qwen", "julien-c", "a", "x1_Y-2.5", "a.b", &"x".repeat(96)] {
            assert!(validate_author(ok).is_ok(), "{ok}");
        }
        for bad in [
            "",
            "a/b",
            "/a",
            "a/",
            "..",
            "a..b",
            ".a",
            "-a",
            "a b",
            " a",
            "a\nb",
            "a\tb",
            "a\0b",
            "a?b",
            "a#b",
            "a%2Fb",
            "a\\b",
            "über",
            &"x".repeat(97),
        ] {
            assert!(validate_author(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn overview_url_keeps_the_base_path() {
        let c = client("https://proxy.example/hf/");
        assert_eq!(
            c.overview_url("Qwen", AuthorKind::Org).unwrap().as_str(),
            "https://proxy.example/hf/api/organizations/Qwen/overview"
        );
        let c = client("https://hub.example");
        assert_eq!(
            c.overview_url("julien-c", AuthorKind::User)
                .unwrap()
                .as_str(),
            "https://hub.example/api/users/julien-c/overview"
        );
        for bad in ["..", "a/b", "a%2Fb", "."] {
            assert!(c.overview_url(bad, AuthorKind::User).is_err(), "{bad}");
        }
    }

    #[test]
    fn overview_name_from_the_final_url() {
        let name = |u: &str| overview_name(&Url::parse(u).unwrap());
        assert_eq!(
            name("https://hub.example/api/users/julien-c/overview").as_deref(),
            Some("julien-c")
        );
        assert_eq!(
            name("https://p.example/hf/api/organizations/Qwen/overview").as_deref(),
            Some("Qwen")
        );
        assert_eq!(name("https://hub.example/api/users/a%2Fb/overview"), None);
        assert_eq!(name("https://hub.example/api/users/julien-c"), None);
        assert_eq!(name("https://hub.example/overview"), None);
    }

    #[test]
    fn overview_fields_and_their_defaults() {
        let full: RawOverview = serde_json::from_str(
            r#"{"_id":"x","avatarUrl":"https://a/b.png","fullname":"Qwen","name":"Qwen",
                "isVerified":true,"plan":"team","numUsers":193,"numModels":471,"numSpaces":34,
                "numDatasets":13,"numFollowers":124125}"#,
        )
        .unwrap();
        assert_eq!(
            full.into_author(AuthorKind::Org, "qwen"),
            AuthorInfo {
                name: "Qwen".to_owned(),
                fullname: Some("Qwen".to_owned()),
                kind: AuthorKind::Org,
                num_models: Some(471),
                num_datasets: Some(13),
                num_followers: Some(124125),
                verified: true,
                pro: false,
            }
        );
        let sparse: RawOverview =
            serde_json::from_str(r#"{"name":"../x","isPro":null,"numModels":null}"#).unwrap();
        assert_eq!(
            sparse.into_author(AuthorKind::User, "asked"),
            AuthorInfo {
                name: "asked".to_owned(),
                fullname: None,
                kind: AuthorKind::User,
                num_models: None,
                num_datasets: None,
                num_followers: None,
                verified: false,
                pro: false,
            }
        );
    }

    #[test]
    fn revision_rules() {
        for ok in [
            "main",
            "refs/pr/1",
            "v1.0",
            "refs/convert/parquet",
            &"a".repeat(40),
        ] {
            assert!(validate_revision(ok).is_ok(), "{ok}");
        }
        for bad in [
            "", "/main", "main/", "a//b", "a/../b", "a..b", ".x", "a/.x", "a b", "a?b", "a#b",
        ] {
            assert!(validate_revision(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn commit_rules() {
        assert_eq!(parse_commit(&"aB".repeat(20)).unwrap(), "ab".repeat(20));
        for bad in [
            "",
            "main",
            "abcdef12",
            &"a".repeat(39),
            &"a".repeat(41),
            &"g".repeat(40),
            &format!(" {}", "a".repeat(39)),
            // 40 bytes, 20 characters.
            &"é".repeat(20),
        ] {
            assert!(parse_commit(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn file_paths() {
        assert!(validate_file_path("a/b/model.safetensors"));
        assert!(validate_file_path(".gitattributes"));
        for bad in ["", "/a", "a/", "a//b", "a/../b", "..", ".", "a\0b", "a\nb"] {
            assert!(!validate_file_path(bad), "{bad:?}");
        }
    }

    fn client(base: &str) -> HubClient {
        HubClient::new(Url::parse(base).unwrap(), None).unwrap()
    }

    #[test]
    fn resolve_url_encodes_each_segment() {
        let c = client("https://hub.example/");
        let u = c
            .resolve_url(
                RepoKind::Model,
                "org/name",
                "refs/pr/1",
                "dir/my file#1?.bin",
            )
            .unwrap();
        assert_eq!(
            u.as_str(),
            "https://hub.example/org/name/resolve/refs%2Fpr%2F1/dir/my%20file%231%3F.bin"
        );
        let u = c
            .resolve_url(RepoKind::Model, "name", "main", "é/ü.txt")
            .unwrap();
        assert_eq!(
            u.as_str(),
            "https://hub.example/name/resolve/main/%C3%A9/%C3%BC.txt"
        );
        let u = c
            .resolve_url(RepoKind::Dataset, "org/name", "main", "year=2007/a.parquet")
            .unwrap();
        assert_eq!(
            u.as_str(),
            "https://hub.example/datasets/org/name/resolve/main/year%3D2007/a.parquet"
        );
        for kind in [RepoKind::Model, RepoKind::Dataset] {
            assert!(c.resolve_url(kind, "../x", "main", "a").is_err());
            assert!(c.resolve_url(kind, "a/b", "../main", "a").is_err());
            assert!(c.resolve_url(kind, "a/b", "main", "../a").is_err());
        }
    }

    #[test]
    fn base_with_path_prefix() {
        let c = client("https://proxy.example/hf/");
        assert_eq!(
            c.resolve_url(RepoKind::Model, "a/b", "main", "f")
                .unwrap()
                .as_str(),
            "https://proxy.example/hf/a/b/resolve/main/f"
        );
        assert_eq!(
            c.page_url(RepoKind::Dataset, "a/b"),
            "https://proxy.example/hf/datasets/a/b"
        );
    }

    #[test]
    fn retry_after_parsing() {
        let mut h = HeaderMap::new();
        assert_eq!(retry_after_secs(&h), DEFAULT_RETRY_AFTER_SECS);
        h.insert("ratelimit", HeaderValue::from_static("\"api\";r=0;t=42"));
        assert_eq!(retry_after_secs(&h), 42);
        h.insert(RETRY_AFTER, HeaderValue::from_static("7"));
        assert_eq!(retry_after_secs(&h), 7);
        h.insert(RETRY_AFTER, HeaderValue::from_static("0"));
        assert_eq!(retry_after_secs(&h), 1);
        h.insert(RETRY_AFTER, HeaderValue::from_static("999999"));
        assert_eq!(retry_after_secs(&h), MAX_RETRY_AFTER_SECS);
        h.insert(
            RETRY_AFTER,
            HeaderValue::from_static("Wed, 21 Oct 2026 07:28:00 GMT"),
        );
        assert_eq!(retry_after_secs(&h), 42);
    }

    #[test]
    fn link_header_cursor() {
        let mut h = HeaderMap::new();
        h.insert(
            LINK,
            HeaderValue::from_static(
                "<https://huggingface.co/api/models?limit=2&cursor=eyJh%3D%3D>; rel=\"next\"",
            ),
        );
        assert_eq!(next_cursor(&h).unwrap().as_deref(), Some("eyJh=="));

        h.insert(
            LINK,
            HeaderValue::from_static(
                "<https://x/a?cursor=1>; rel=\"prev\", <https://x/b?cursor=Zm9v>; rel=\"next\"",
            ),
        );
        assert_eq!(next_cursor(&h).unwrap().as_deref(), Some("Zm9v"));

        h.insert(
            LINK,
            HeaderValue::from_static("<https://x/a?cursor=bad%20one>; rel=\"next\""),
        );
        assert!(next_cursor(&h).is_err());
        h.insert(
            LINK,
            HeaderValue::from_static("<https://x/a?limit=1>; rel=\"next\""),
        );
        assert!(next_cursor(&h).is_err());
        assert_eq!(next_cursor(&HeaderMap::new()).unwrap(), None);
    }

    #[test]
    fn gated_variants() {
        for (json, expect) in [
            (r#"{"gated":false}"#, false),
            (r#"{"gated":true}"#, true),
            (r#"{"gated":"auto"}"#, true),
            (r#"{"gated":"manual"}"#, true),
            (r#"{}"#, false),
        ] {
            #[derive(Deserialize)]
            struct W {
                #[serde(default)]
                gated: Gated,
            }
            let w: W = serde_json::from_str(json).unwrap();
            assert_eq!(w.gated.is_gated(), expect, "{json}");
        }
    }

    #[test]
    fn time_normalized_to_seconds() {
        assert_eq!(
            normalize_time(Some("2024-04-08T18:00:37.123Z".to_owned())).as_deref(),
            Some("2024-04-08T18:00:37Z")
        );
        assert_eq!(normalize_time(Some("garbage".to_owned())), None);
        assert_eq!(normalize_time(None), None);
    }

    #[test]
    fn cache_expires_and_stays_bounded() {
        let info = Arc::new(
            serde_json::from_str::<RawInfo>(&format!(
                r#"{{"id":"a/b","sha":"{}"}}"#,
                "c".repeat(40)
            ))
            .unwrap()
            .into_info(RepoKind::Model, "main")
            .unwrap(),
        );
        let mut cache = InfoCache {
            ttl: Duration::from_secs(60),
            epoch: 0,
            entries: HashMap::new(),
        };
        let t0 = Instant::now();
        let of = |id: &str| (RepoKind::Model, id.to_owned(), "main".to_owned());
        let key = of("a/b");
        cache.put(0, key.clone(), Arc::clone(&info), t0);
        assert!(cache.get(&key, t0 + Duration::from_secs(59)).is_some());
        assert!(cache.get(&key, t0 + Duration::from_secs(60)).is_none());
        let dataset = (RepoKind::Dataset, "a/b".to_owned(), "main".to_owned());
        assert!(cache.get(&dataset, t0).is_none());

        for i in 0..(CACHE_MAX_ENTRIES * 3) {
            cache.put(
                0,
                of(&format!("a/m{i}")),
                Arc::clone(&info),
                t0 + Duration::from_millis(i as u64),
            );
            assert!(cache.entries.len() <= CACHE_MAX_ENTRIES);
        }
        // The oldest entries were evicted, the newest kept.
        let newest = of(&format!("a/m{}", CACHE_MAX_ENTRIES * 3 - 1));
        assert!(cache.entries.contains_key(&newest));
        assert!(!cache.entries.contains_key(&of("a/m0")));

        // A new token: the old entries go, and late answers stay out.
        cache.forget();
        assert!(cache.entries.is_empty());
        cache.put(0, key.clone(), Arc::clone(&info), t0);
        assert!(cache.get(&key, t0).is_none());
        cache.put(1, key.clone(), info, t0);
        assert!(cache.get(&key, t0).is_some());
    }
}
