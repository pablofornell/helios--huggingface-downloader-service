//! The web UI, its headers and the headers of the API.

use std::borrow::Cow;
use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::Arc;

use hgds_server::web::{Asset, Assets};
use serde_json::json;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

use crate::common::{TestApp, start_app, start_app_with};

const INDEX: &str = "<!doctype html><title>HGDS</title><div id=app></div>";
const JS: &str = "console.log('hi')";

struct Files(HashMap<&'static str, Vec<u8>>);

impl Assets for Files {
    fn get(&self, path: &str) -> Option<Asset> {
        self.0.get(path).map(|d| Asset {
            data: Cow::Owned(d.clone()),
        })
    }
}

fn files(list: &[(&'static str, &[u8])]) -> Arc<Files> {
    Arc::new(Files(list.iter().map(|(p, d)| (*p, d.to_vec())).collect()))
}

async fn ui_app() -> TestApp {
    start_app_with(|state| {
        state.assets = files(&[
            ("index.html", INDEX.as_bytes()),
            ("assets/index-AbC123.js", JS.as_bytes()),
            ("assets/index-AbC123.css", b"body{}"),
            ("assets/font-9f.woff2", b"wOF2"),
            ("favicon.svg", b"<svg/>"),
            ("theme.js", JS.as_bytes()),
            (".gitkeep", b""),
            ("secret.txt", b"not for the web"),
        ]);
    })
    .await
}

fn header<'a>(resp: &'a reqwest::Response, name: &str) -> &'a str {
    resp.headers()
        .get(name)
        .unwrap_or_else(|| panic!("no {name} header"))
        .to_str()
        .unwrap()
}

fn assert_security_headers(resp: &reqwest::Response) {
    assert_eq!(
        header(resp, "content-security-policy"),
        "default-src 'self'; frame-ancestors 'none'; base-uri 'none'; object-src 'none'; form-action 'self'"
    );
    assert_eq!(header(resp, "x-content-type-options"), "nosniff");
    assert_eq!(header(resp, "referrer-policy"), "no-referrer");
    assert_eq!(header(resp, "x-frame-options"), "DENY");
}

/// A request with the path exactly as written (HTTP clients clean `..` up).
async fn raw(addr: SocketAddr, request_line_target: &str) -> (u16, String, String) {
    let mut stream = TcpStream::connect(addr).await.unwrap();
    let request =
        format!("GET {request_line_target} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n");
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut out = Vec::new();
    stream.read_to_end(&mut out).await.unwrap();
    let text = String::from_utf8_lossy(&out).into_owned();
    let (head, body) = text.split_once("\r\n\r\n").unwrap_or((&text, ""));
    let status = head.split(' ').nth(1).unwrap().parse().unwrap();
    (status, head.to_owned(), body.to_owned())
}

#[tokio::test]
async fn root_and_index_serve_the_page() {
    let app = ui_app().await;
    for path in ["/", "/index.html", "/?x=1"] {
        let resp = app.client.get(app.url(path)).send().await.unwrap();
        assert_eq!(resp.status(), 200, "{path}");
        assert_eq!(header(&resp, "content-type"), "text/html; charset=utf-8");
        assert_eq!(header(&resp, "cache-control"), "no-cache");
        assert_security_headers(&resp);
        assert_eq!(resp.text().await.unwrap(), INDEX);
    }
}

#[tokio::test]
async fn files_have_their_type_and_cache_rules() {
    let app = ui_app().await;
    let cases = [
        (
            "/assets/index-AbC123.js",
            "javascript",
            "public, max-age=31536000, immutable",
        ),
        (
            "/assets/index-AbC123.css",
            "text/css; charset=utf-8",
            "public, max-age=31536000, immutable",
        ),
        (
            "/assets/font-9f.woff2",
            "font/woff2",
            "public, max-age=31536000, immutable",
        ),
        ("/favicon.svg", "image/svg+xml", "no-cache"),
        ("/theme.js", "javascript", "no-cache"),
    ];
    for (path, kind, cache) in cases {
        let resp = app.client.get(app.url(path)).send().await.unwrap();
        assert_eq!(resp.status(), 200, "{path}");
        assert!(header(&resp, "content-type").contains(kind), "{path}");
        assert_eq!(header(&resp, "cache-control"), cache, "{path}");
        assert_security_headers(&resp);
        assert!(!resp.bytes().await.unwrap().is_empty());
    }
}

#[tokio::test]
async fn etags_give_304() {
    let app = ui_app().await;
    let resp = app
        .client
        .get(app.url("/assets/index-AbC123.js"))
        .send()
        .await
        .unwrap();
    let etag = header(&resp, "etag").to_owned();
    assert!(etag.starts_with('"') && etag.ends_with('"'));
    for sent in [
        etag.clone(),
        format!("W/{etag}"),
        format!("\"other\", {etag}"),
        "*".to_owned(),
    ] {
        let resp = app
            .client
            .get(app.url("/assets/index-AbC123.js"))
            .header("if-none-match", sent)
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), 304);
        assert_eq!(header(&resp, "etag"), etag);
        assert_eq!(
            header(&resp, "cache-control"),
            "public, max-age=31536000, immutable"
        );
        assert_security_headers(&resp);
        assert!(resp.bytes().await.unwrap().is_empty());
    }
    let resp = app
        .client
        .get(app.url("/assets/index-AbC123.js"))
        .header("if-none-match", "\"nope\"")
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 200);
    // Another file has another tag.
    let other = app
        .client
        .get(app.url("/assets/index-AbC123.css"))
        .send()
        .await
        .unwrap();
    assert_ne!(header(&other, "etag"), etag);
}

#[tokio::test]
async fn head_has_no_body() {
    let app = ui_app().await;
    let resp = app.client.head(app.url("/")).send().await.unwrap();
    assert_eq!(resp.status(), 200);
    assert_eq!(header(&resp, "content-type"), "text/html; charset=utf-8");
    assert!(resp.bytes().await.unwrap().is_empty());
}

#[tokio::test]
async fn unknown_paths_are_404_without_the_spa_fallback() {
    let app = ui_app().await;
    for path in [
        "/downloads",
        "/library/org/model",
        "/assets",
        "/assets/",
        "/assets/missing.js",
        "/index.html/",
        "/favicon.ico",
        "/.gitkeep",
        "/%2egitkeep",
        "/assets//index-AbC123.js",
        "//",
        "/apix",
    ] {
        let resp = app.client.get(app.url(path)).send().await.unwrap();
        assert_eq!(resp.status(), 404, "{path}");
        assert_security_headers(&resp);
        let ct = header(&resp, "content-type").to_owned();
        let text = resp.text().await.unwrap();
        assert!(ct.starts_with("text/plain"), "{path}: {ct}");
        assert!(!text.contains("<div id=app>"), "{path}");
    }
}

#[tokio::test]
async fn other_methods_are_404() {
    let app = ui_app().await;
    for method in [
        reqwest::Method::POST,
        reqwest::Method::PUT,
        reqwest::Method::DELETE,
    ] {
        let resp = app
            .client
            .request(method.clone(), app.url("/"))
            .json(&json!({}))
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), 404, "{method}");
        assert_security_headers(&resp);
    }
}

#[tokio::test]
async fn path_traversal_never_reaches_a_file() {
    let app = ui_app().await;
    let targets = [
        "/../Cargo.toml",
        "/../../../../etc/passwd",
        "/assets/../index.html",
        "/assets/../../secret.txt",
        "/./index.html",
        "/%2e%2e/Cargo.toml",
        "/%2E%2E/%2E%2E/etc/passwd",
        "/assets/%2e%2e/index.html",
        "/assets/..%2f..%2fCargo.toml",
        "/assets/..%2Findex.html",
        "/..%5cCargo.toml",
        "/assets/..%5cindex.html",
        "/%00",
        "/index.html%00.js",
        "/%2fetc/passwd",
        "/%252e%252e/Cargo.toml",
        "/assets/%ff",
        "/....//....//etc/passwd",
        "/etc/passwd",
    ];
    for target in targets {
        let (status, head, body) = raw(app.addr, target).await;
        assert_eq!(status, 404, "{target}\n{head}");
        assert!(
            !body.contains("[workspace]") && !body.contains("root:"),
            "{target}"
        );
        assert!(
            !body.contains("<div id=app>") && !body.contains("not for the web"),
            "{target}"
        );
        assert!(
            head.to_ascii_lowercase()
                .contains("x-content-type-options: nosniff"),
            "{target}"
        );
    }
    // The same attacks against the real folder: debug builds read it from disk.
    let real = start_app().await;
    for target in [
        "/../../Cargo.toml",
        "/..%2f..%2f..%2fCargo.toml",
        "/%2e%2e/%2e%2e/Cargo.toml",
    ] {
        let (status, _, body) = raw(real.addr, target).await;
        assert_eq!(status, 404, "{target}");
        assert!(!body.contains("[workspace]"), "{target}");
    }
}

#[tokio::test]
async fn a_missing_build_gives_a_short_text() {
    let app = start_app_with(|state| state.assets = files(&[(".gitkeep", b"")])).await;
    let resp = app.client.get(app.url("/")).send().await.unwrap();
    assert_eq!(resp.status(), 200);
    assert!(header(&resp, "content-type").starts_with("text/plain"));
    assert_security_headers(&resp);
    let text = resp.text().await.unwrap();
    assert!(text.len() < 300 && text.contains("not built"), "{text}");
    for path in ["/index.html", "/.gitkeep", "/downloads"] {
        let resp = app.client.get(app.url(path)).send().await.unwrap();
        assert_eq!(resp.status(), 404, "{path}");
    }
    // The API does not care.
    let resp = app.client.get(app.url("/api/health")).send().await.unwrap();
    assert_eq!(resp.status(), 200);
}

#[tokio::test]
async fn the_embedded_files_are_served() {
    // Whatever `web/dist` holds when the tests are built: nothing, or the real UI.
    let app = start_app().await;
    let dist = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../web/dist");
    let resp = app.client.get(app.url("/")).send().await.unwrap();
    assert_eq!(resp.status(), 200);
    assert_security_headers(&resp);
    let ct = header(&resp, "content-type").to_owned();
    let body = resp.text().await.unwrap();
    if dist.join("index.html").is_file() {
        assert_eq!(ct, "text/html; charset=utf-8");
        assert_eq!(
            body,
            std::fs::read_to_string(dist.join("index.html")).unwrap()
        );
        // Every asset that index.html names is served, with the right type.
        let mut checked = 0;
        for part in body.split('"') {
            if let Some(path) = part.strip_prefix("/assets/") {
                let resp = app
                    .client
                    .get(app.url(&format!("/assets/{path}")))
                    .send()
                    .await
                    .unwrap();
                assert_eq!(resp.status(), 200, "{path}");
                assert_eq!(
                    header(&resp, "cache-control"),
                    "public, max-age=31536000, immutable"
                );
                let expect = if path.ends_with(".js") {
                    "javascript"
                } else {
                    "text/css"
                };
                assert!(header(&resp, "content-type").contains(expect), "{path}");
                assert_eq!(
                    resp.bytes().await.unwrap().as_ref(),
                    std::fs::read(dist.join("assets").join(path))
                        .unwrap()
                        .as_slice()
                );
                checked += 1;
            }
        }
        assert!(checked >= 2, "index.html names {checked} assets");
    } else {
        assert!(
            ct.starts_with("text/plain") && body.contains("not built"),
            "{body}"
        );
    }
}

#[tokio::test]
async fn api_answers_carry_the_headers_too() {
    let app = start_app().await;
    let cookie = app.login().await;
    let health = app.client.get(app.url("/api/health")).send().await.unwrap();
    let models = app.get("/api/models", &cookie).await;
    let unauthorized = app.client.get(app.url("/api/models")).send().await.unwrap();
    let missing = app.get("/api/nothing", &cookie).await;
    let wrong_method = app.get("/api/logout", &cookie).await;
    let forbidden = app
        .client
        .post(app.url("/api/login"))
        .header("origin", "http://evil.test")
        .json(&json!({"password": "x"}))
        .send()
        .await
        .unwrap();
    let unsupported = app
        .client
        .post(app.url("/api/login"))
        .body("x")
        .send()
        .await
        .unwrap();
    let jobs = app.get("/api/jobs", &cookie).await;
    let settings = app.get("/api/settings", &cookie).await;
    let login = app
        .client
        .post(app.url("/api/login"))
        .json(&json!({"password": "wrong"}))
        .send()
        .await
        .unwrap();
    let statuses = [
        (&health, 200),
        (&models, 200),
        (&unauthorized, 401),
        (&missing, 404),
        (&wrong_method, 404),
        (&forbidden, 403),
        (&unsupported, 415),
        (&jobs, 200),
        (&settings, 200),
        (&login, 401),
    ];
    for (resp, status) in statuses {
        assert_eq!(resp.status(), status, "{}", resp.url());
        assert_eq!(header(resp, "cache-control"), "no-store", "{}", resp.url());
        assert_security_headers(resp);
    }
}
