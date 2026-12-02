//! Hugging Face Hub client: model search, pinned model info and download URLs.
//!
//! The access token is attached only to requests whose URL has the same origin
//! as the configured Hub base, and is marked sensitive so it never shows up in
//! debug output. Nothing here logs request headers.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use futures_util::StreamExt;
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
use reqwest::header::{ACCEPT, AUTHORIZATION, HeaderMap, HeaderValue, LINK, RETRY_AFTER};
use reqwest::{RequestBuilder, StatusCode};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;
use url::Url;

use crate::config::Secret;

/// Results per search page.
pub const SEARCH_PAGE_SIZE: usize = 30;
const MAX_QUERY_LEN: usize = 200;
const MAX_TAG_LEN: usize = 64;
const MAX_CURSOR_LEN: usize = 2048;
const MAX_ID_SEGMENT_LEN: usize = 96;
const MAX_REVISION_LEN: usize = 255;
const SEARCH_BODY_CAP: u64 = 8 * 1024 * 1024;
const INFO_BODY_CAP: u64 = 64 * 1024 * 1024;
const CACHE_MAX_ENTRIES: usize = 64;
const DEFAULT_RETRY_AFTER_SECS: u64 = 60;
const MAX_RETRY_AFTER_SECS: u64 = 3600;

/// Fields the contract needs from the list endpoint (`expand` limits the
/// answer to exactly these).
const SEARCH_FIELDS: [&str; 9] = [
    "author",
    "downloads",
    "likes",
    "lastModified",
    "pipeline_tag",
    "library_name",
    "tags",
    "gated",
    "private",
];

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
    #[error("Hugging Face denied access: the model is gated or private, or a token is needed.")]
    Forbidden,
    #[error("Hugging Face does not know this model or revision.")]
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

// ---- validation ----

fn is_name_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-')
}

/// `name` or `owner/name`; segments use `[A-Za-z0-9._-]`, never start with a
/// dot and never contain `..`.
pub fn validate_model_id(id: &str) -> Result<(), HubError> {
    let bad = || HubError::Invalid(format!("Invalid model id {id:?}."));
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
    pub q: Option<String>,
    pub sort: Sort,
    pub task: Option<String>,
    pub library: Option<String>,
    pub cursor: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ModelSummary {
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

#[derive(Debug, Clone, Serialize)]
pub struct ModelInfo {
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

/// Normalizes a Hub timestamp ("...:37.000Z") to second precision; `None` if unparsable.
fn normalize_time(raw: Option<String>) -> Option<String> {
    let t = OffsetDateTime::parse(raw.as_deref()?, &Rfc3339).ok()?;
    t.replace_nanosecond(0).ok()?.format(&Rfc3339).ok()
}

impl RawSummary {
    fn into_summary(self) -> ModelSummary {
        ModelSummary {
            id: self.id,
            author: self.author,
            downloads: self.downloads,
            likes: self.likes,
            last_modified: normalize_time(self.last_modified),
            pipeline_tag: self.pipeline_tag,
            library_name: self.library_name,
            tags: self.tags,
            gated: self.gated.is_gated(),
            private: self.private,
        }
    }
}

impl RawInfo {
    fn into_info(self, revision: &str) -> Result<ModelInfo, HubError> {
        validate_model_id(&self.id).map_err(|_| unexpected())?;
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
            id: self.id,
            author: self.author,
            commit: self.sha.to_ascii_lowercase(),
            revision: revision.to_owned(),
            downloads: self.downloads,
            likes: self.likes,
            last_modified: normalize_time(self.last_modified),
            pipeline_tag: self.pipeline_tag,
            library_name: self.library_name,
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

/// Small bounded cache of model info keyed by (id, revision).
struct InfoCache {
    ttl: Duration,
    entries: HashMap<(String, String), (Instant, Arc<ModelInfo>)>,
}

impl InfoCache {
    fn get(&self, key: &(String, String), now: Instant) -> Option<Arc<ModelInfo>> {
        let (at, info) = self.entries.get(key)?;
        (now.duration_since(*at) < self.ttl).then(|| Arc::clone(info))
    }

    fn put(&mut self, key: (String, String), info: Arc<ModelInfo>, now: Instant) {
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

struct Inner {
    base: Url,
    token: Option<HeaderValue>,
    api: reqwest::Client,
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
        let token = token
            .map(|t| {
                let mut v = HeaderValue::from_str(&format!("Bearer {}", t.expose()))
                    .map_err(|_| HubError::Setup("HF_TOKEN has invalid characters".to_owned()))?;
                v.set_sensitive(true);
                Ok::<_, HubError>(v)
            })
            .transpose()?;
        let user_agent = concat!("hgds/", env!("CARGO_PKG_VERSION"));
        let setup = |e: reqwest::Error| HubError::Setup(e.without_url().to_string());
        let api = reqwest::Client::builder()
            .user_agent(user_agent)
            .connect_timeout(Duration::from_secs(10))
            .timeout(options.api_timeout)
            .build()
            .map_err(setup)?;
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
                token,
                api,
                download,
                cache: Mutex::new(InfoCache {
                    ttl: options.cache_ttl,
                    entries: HashMap::new(),
                }),
            }),
        })
    }

    fn base_str(&self) -> &str {
        self.inner.base.as_str().trim_end_matches('/')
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
        match &self.inner.token {
            Some(t) if self.same_origin_as_base(url) => rb.header(AUTHORIZATION, t.clone()),
            _ => rb,
        }
    }

    /// URL of a file at a revision (use the pinned commit): `{base}/{id}/resolve/{rev}/{path}`.
    /// The revision is one segment (`/` becomes `%2F`); the path is encoded per segment.
    pub fn resolve_url(&self, model_id: &str, revision: &str, path: &str) -> Result<Url, HubError> {
        validate_model_id(model_id)?;
        validate_revision(revision)?;
        if !validate_file_path(path) {
            return Err(HubError::Invalid(format!("Invalid file path {path:?}.")));
        }
        let url = format!(
            "{}/{}/resolve/{}/{}",
            self.base_str(),
            encode_path(model_id),
            encode_segment(revision),
            encode_path(path)
        );
        Url::parse(&url).map_err(|_| HubError::Invalid("Invalid download URL.".to_owned()))
    }

    async fn get(&self, url: Url, body_cap: u64) -> Result<(bytes::Bytes, HeaderMap), HubError> {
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
        if resp.content_length().is_some_and(|l| l > body_cap) {
            return Err(unexpected());
        }
        let mut body = Vec::new();
        let mut stream = resp.bytes_stream();
        while let Some(chunk) = stream.next().await {
            let chunk = chunk.map_err(|e| HubError::from_transport(&e))?;
            if (body.len() + chunk.len()) as u64 > body_cap {
                return Err(unexpected());
            }
            body.extend_from_slice(&chunk);
        }
        Ok((body.into(), headers))
    }

    /// Lists models. Paging is by the Hub's opaque cursor.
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
        if let Some(c) = &p.cursor
            && !valid_cursor(c)
        {
            return Err(HubError::Invalid("Invalid cursor.".to_owned()));
        }

        let mut url = Url::parse(&format!("{}/api/models", self.base_str()))
            .map_err(|_| HubError::Setup("invalid Hub base URL".to_owned()))?;
        {
            let mut qp = url.query_pairs_mut();
            if let Some(q) = q {
                qp.append_pair("search", q);
            }
            qp.append_pair("sort", p.sort.hub_value());
            qp.append_pair("direction", "-1");
            qp.append_pair("limit", &SEARCH_PAGE_SIZE.to_string());
            if let Some(t) = &p.task {
                qp.append_pair("pipeline_tag", t);
            }
            if let Some(l) = &p.library {
                qp.append_pair("filter", l);
            }
            for field in SEARCH_FIELDS {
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
            items: raw.into_iter().map(RawSummary::into_summary).collect(),
            next_cursor,
        })
    }

    /// Model info pinned to the commit of `revision`, cached for the configured TTL.
    pub async fn model_info(&self, id: &str, revision: &str) -> Result<Arc<ModelInfo>, HubError> {
        validate_model_id(id)?;
        validate_revision(revision)?;
        let key = (id.to_owned(), revision.to_owned());
        if let Some(hit) = self.cache().get(&key, Instant::now()) {
            return Ok(hit);
        }
        self.fetch_info(key).await
    }

    /// Like [`model_info`](Self::model_info) but always asks the Hub (use when
    /// pinning a job to a commit) and refreshes the cache.
    pub async fn model_info_fresh(
        &self,
        id: &str,
        revision: &str,
    ) -> Result<Arc<ModelInfo>, HubError> {
        validate_model_id(id)?;
        validate_revision(revision)?;
        self.fetch_info((id.to_owned(), revision.to_owned())).await
    }

    async fn fetch_info(&self, key: (String, String)) -> Result<Arc<ModelInfo>, HubError> {
        let url = Url::parse(&format!(
            "{}/api/models/{}/revision/{}?blobs=true",
            self.base_str(),
            encode_path(&key.0),
            encode_segment(&key.1)
        ))
        .map_err(|_| HubError::Invalid("Invalid model URL.".to_owned()))?;
        let (body, _) = self.get(url, INFO_BODY_CAP).await?;
        let raw: RawInfo = serde_json::from_slice(&body).map_err(|_| unexpected())?;
        let info = Arc::new(raw.into_info(&key.1)?);
        self.cache().put(key, Arc::clone(&info), Instant::now());
        Ok(info)
    }

    fn cache(&self) -> std::sync::MutexGuard<'_, InfoCache> {
        self.inner
            .cache
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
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
            .resolve_url("org/name", "refs/pr/1", "dir/my file#1?.bin")
            .unwrap();
        assert_eq!(
            u.as_str(),
            "https://hub.example/org/name/resolve/refs%2Fpr%2F1/dir/my%20file%231%3F.bin"
        );
        let u = c.resolve_url("name", "main", "é/ü.txt").unwrap();
        assert_eq!(
            u.as_str(),
            "https://hub.example/name/resolve/main/%C3%A9/%C3%BC.txt"
        );
        assert!(c.resolve_url("../x", "main", "a").is_err());
        assert!(c.resolve_url("a/b", "../main", "a").is_err());
        assert!(c.resolve_url("a/b", "main", "../a").is_err());
    }

    #[test]
    fn base_with_path_prefix() {
        let c = client("https://proxy.example/hf/");
        assert_eq!(
            c.resolve_url("a/b", "main", "f").unwrap().as_str(),
            "https://proxy.example/hf/a/b/resolve/main/f"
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
            .into_info("main")
            .unwrap(),
        );
        let mut cache = InfoCache {
            ttl: Duration::from_secs(60),
            entries: HashMap::new(),
        };
        let t0 = Instant::now();
        let key = ("a/b".to_owned(), "main".to_owned());
        cache.put(key.clone(), Arc::clone(&info), t0);
        assert!(cache.get(&key, t0 + Duration::from_secs(59)).is_some());
        assert!(cache.get(&key, t0 + Duration::from_secs(60)).is_none());

        for i in 0..(CACHE_MAX_ENTRIES * 3) {
            cache.put(
                (format!("a/m{i}"), "main".to_owned()),
                Arc::clone(&info),
                t0 + Duration::from_millis(i as u64),
            );
            assert!(cache.entries.len() <= CACHE_MAX_ENTRIES);
        }
        // The oldest entries were evicted, the newest kept.
        let newest = (
            format!("a/m{}", CACHE_MAX_ENTRIES * 3 - 1),
            "main".to_owned(),
        );
        assert!(cache.entries.contains_key(&newest));
        assert!(
            !cache
                .entries
                .contains_key(&("a/m0".to_owned(), "main".to_owned()))
        );
    }
}
