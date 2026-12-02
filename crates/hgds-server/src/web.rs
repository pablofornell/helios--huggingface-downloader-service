//! The web UI (`web/dist`, embedded in the binary) and the headers that every
//! response gets.
//!
//! The UI uses a hash router, so the server serves real files only, plus `/` as
//! `index.html`. Every other path is a 404.

use std::borrow::Cow;

use axum::extract::State;
use axum::http::header::{
    CACHE_CONTROL, CONTENT_TYPE, ETAG, IF_NONE_MATCH, REFERRER_POLICY, X_CONTENT_TYPE_OPTIONS,
    X_FRAME_OPTIONS,
};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use percent_encoding::percent_decode_str;
use rust_embed::RustEmbed;
use sha2::{Digest, Sha256};

use crate::api::AppState;

const CSP: &str = "default-src 'self'; frame-ancestors 'none'; base-uri 'none'; \
                   object-src 'none'; form-action 'self'";
const IMMUTABLE: &str = "public, max-age=31536000, immutable";
const NOT_BUILT: &str = "HGDS is running, but its web interface is not built.\n\
                         Run `pnpm build` in web/ and build the server again.\n";

/// One file of the UI.
pub struct Asset {
    pub data: Cow<'static, [u8]>,
}

/// Where the UI files come from. Paths are relative and use `/`, like `assets/app.js`.
pub trait Assets: Send + Sync + 'static {
    fn get(&self, path: &str) -> Option<Asset>;
}

/// The files of `web/dist`, built into the binary. Debug builds read the folder
/// when they run. `build.rs` makes Cargo build again when the folder changes.
#[derive(RustEmbed)]
#[folder = "../../web/dist"]
struct Dist;

pub struct Embedded;

impl Assets for Embedded {
    fn get(&self, path: &str) -> Option<Asset> {
        Dist::get(path).map(|f| Asset { data: f.data })
    }
}

// ---- headers for all responses ----

/// Headers of every response, the API's and the UI's.
pub async fn security_headers(mut response: Response) -> Response {
    let headers = response.headers_mut();
    headers.insert("content-security-policy", HeaderValue::from_static(CSP));
    headers.insert(X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    headers.insert(REFERRER_POLICY, HeaderValue::from_static("no-referrer"));
    headers.insert(X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
    response
}

/// No answer of the API is stored by a browser or a proxy.
pub async fn no_store(mut response: Response) -> Response {
    response
        .headers_mut()
        .insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

// ---- serving files ----

fn plain(status: StatusCode, text: &'static str) -> Response {
    (
        status,
        [
            (CONTENT_TYPE, "text/plain; charset=utf-8"),
            (CACHE_CONTROL, "no-cache"),
        ],
        text,
    )
        .into_response()
}

/// The asset path of a request path: `/` is `index.html`. `None` for anything
/// that is not a plain relative path: `..`, empty segments, hidden files,
/// backslashes, control characters or text that is not UTF-8. The check runs
/// after percent-decoding, so `%2e%2e` and `%2f` do not slip through.
fn asset_path(request_path: &str) -> Option<String> {
    let decoded = percent_decode_str(request_path).decode_utf8().ok()?;
    let relative = decoded.strip_prefix('/')?;
    if relative.is_empty() {
        return Some("index.html".to_owned());
    }
    let plain_segment = |s: &str| {
        !s.is_empty()
            && !s.starts_with('.')
            && !s.contains('\\')
            && !s.chars().any(char::is_control)
    };
    relative
        .split('/')
        .all(plain_segment)
        .then(|| relative.to_owned())
}

fn content_type(path: &str) -> String {
    let mime = mime_guess::from_path(path).first_or_octet_stream();
    let text = mime.type_() == mime_guess::mime::TEXT
        || matches!(
            mime.essence_str(),
            "application/javascript" | "application/json"
        );
    if text {
        format!("{mime}; charset=utf-8")
    } else {
        mime.to_string()
    }
}

fn etag(data: &[u8]) -> String {
    format!("\"{}\"", hex::encode(&Sha256::digest(data)[..16]))
}

fn matches_etag(headers: &HeaderMap, etag: &str) -> bool {
    headers
        .get_all(IF_NONE_MATCH)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(','))
        .map(str::trim)
        .any(|candidate| candidate == "*" || candidate.trim_start_matches("W/") == etag)
}

/// Fallback of the router: files of the UI.
pub async fn serve(
    State(state): State<AppState>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
) -> Response {
    let not_found = || plain(StatusCode::NOT_FOUND, "Not found.\n");
    if !matches!(method, Method::GET | Method::HEAD) {
        return not_found();
    }
    let Some(path) = asset_path(uri.path()) else {
        return not_found();
    };
    let Some(asset) = state.assets.get(&path) else {
        return if uri.path() == "/" {
            plain(StatusCode::OK, NOT_BUILT)
        } else {
            not_found()
        };
    };

    let etag = etag(&asset.data);
    let cache = if path.starts_with("assets/") {
        IMMUTABLE
    } else {
        "no-cache"
    };
    let mut response = if matches_etag(&headers, &etag) {
        StatusCode::NOT_MODIFIED.into_response()
    } else {
        let mut ok = Response::new(axum::body::Body::from(asset.data.into_owned()));
        if let Ok(value) = HeaderValue::from_str(&content_type(&path)) {
            ok.headers_mut().insert(CONTENT_TYPE, value);
        }
        ok
    };
    if let Ok(value) = HeaderValue::from_str(&etag) {
        response.headers_mut().insert(ETAG, value);
    }
    response
        .headers_mut()
        .insert(CACHE_CONTROL, HeaderValue::from_static(cache));
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_paths() {
        let ok = |p: &str| asset_path(p);
        assert_eq!(ok("/").as_deref(), Some("index.html"));
        assert_eq!(ok("/index.html").as_deref(), Some("index.html"));
        assert_eq!(ok("/assets/a-1.js").as_deref(), Some("assets/a-1.js"));
        assert_eq!(ok("/a%20b.txt").as_deref(), Some("a b.txt"));
        for bad in [
            "",
            "index.html",
            "//",
            "/assets/",
            "/assets//a.js",
            "/..",
            "/../etc/passwd",
            "/assets/../index.html",
            "/./index.html",
            "/%2e%2e/etc/passwd",
            "/%2E%2E%2Fetc",
            "/assets/..%2findex.html",
            "/assets/%2e%2e/index.html",
            "/.gitkeep",
            "/assets/.hidden",
            "/a%5cb",
            "/a\\b",
            "/a%00b",
            "/a%0ab",
            "/%ff",
        ] {
            assert_eq!(ok(bad), None, "{bad}");
        }
    }

    #[test]
    fn content_types() {
        assert_eq!(content_type("index.html"), "text/html; charset=utf-8");
        assert_eq!(content_type("a.css"), "text/css; charset=utf-8");
        assert!(content_type("a.js").ends_with("javascript; charset=utf-8"));
        assert_eq!(content_type("a.svg"), "image/svg+xml");
        assert_eq!(content_type("a.woff2"), "font/woff2");
        assert_eq!(content_type("a.unknown-ext"), "application/octet-stream");
    }

    #[test]
    fn etag_matching() {
        let mut h = HeaderMap::new();
        h.insert(IF_NONE_MATCH, HeaderValue::from_static("\"x\", W/\"abc\""));
        assert!(matches_etag(&h, "\"abc\""));
        assert!(!matches_etag(&h, "\"abd\""));
        h.insert(IF_NONE_MATCH, HeaderValue::from_static("*"));
        assert!(matches_etag(&h, "\"abd\""));
        assert!(!matches_etag(&HeaderMap::new(), "\"abd\""));
    }
}
