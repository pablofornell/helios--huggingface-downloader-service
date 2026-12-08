//! Test harness: a fake Hugging Face server and a running HGDS app.

use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::Router;
use axum::extract::State;
use axum::http::header::{AUTHORIZATION, LOCATION};
use axum::http::{HeaderMap, HeaderValue, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use hgds_server::api::{self, AppState};
use hgds_server::config::Config;
use hgds_server::db::Db;
use serde_json::{Value, json};
use tokio::net::TcpListener;

pub const PASSWORD: &str = "test-password";
pub const HF_TOKEN: &str = "hf_test_token";

#[derive(Debug, Clone)]
pub struct Recorded {
    pub path_and_query: String,
    pub authorization: Option<String>,
}

#[derive(Clone)]
pub struct FakeHub {
    pub addr: SocketAddr,
    requests: Arc<Mutex<Vec<Recorded>>>,
    /// Where `/{id}/resolve/...` redirects to (another fake hub acting as CDN).
    redirect: Arc<Mutex<Option<String>>>,
}

impl FakeHub {
    pub async fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let hub = Self {
            addr: listener.local_addr().unwrap(),
            requests: Arc::default(),
            redirect: Arc::default(),
        };
        let app = Router::new().fallback(handle).with_state(hub.clone());
        tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        hub
    }

    pub fn url(&self) -> String {
        format!("http://{}", self.addr)
    }

    pub fn requests(&self) -> Vec<Recorded> {
        self.requests.lock().unwrap().clone()
    }

    pub fn set_redirect(&self, target: String) {
        *self.redirect.lock().unwrap() = Some(target);
    }
}

fn info_json(id: &str, gated: Value, tags: &[&str]) -> Value {
    json!({
        "_id": "abc", "id": id, "modelId": id, "author": id.split('/').next().unwrap(),
        "sha": "1".repeat(40), "private": false, "gated": gated, "disabled": false,
        "downloads": 12, "likes": 3, "lastModified": "2024-04-08T18:00:37.000Z",
        "library_name": "transformers", "pipeline_tag": "text-generation",
        "tags": tags,
        "siblings": [
            {"rfilename": ".gitattributes", "blobId": "8".repeat(40), "size": 791},
            {"rfilename": "a/model.safetensors", "blobId": "c".repeat(40), "size": 1000,
             "lfs": {"sha256": "E".repeat(64), "size": 1000, "pointerSize": 131}}
        ]
    })
}

fn search_item(i: usize) -> Value {
    json!({
        "_id": format!("id{i}"), "id": format!("org/model-{i}"), "author": "org",
        "gated": false, "lastModified": "2026-01-01T00:00:00.000Z", "likes": i, "private": false,
        "downloads": 1000 - i, "tags": ["gguf"],
        "pipeline_tag": "text-generation", "library_name": "transformers"
    })
}

const CURSOR_RAW: &str = "Y3Vyc29yOjMw==";
const CURSOR_ENCODED: &str = "Y3Vyc29yOjMw%3D%3D";

fn query_param(uri: &Uri, name: &str) -> Option<String> {
    url::form_urlencoded::parse(uri.query()?.as_bytes())
        .find(|(k, _)| k == name)
        .map(|(_, v)| v.into_owned())
}

fn json_response(status: StatusCode, body: Value) -> Response {
    (
        status,
        [("content-type", "application/json")],
        body.to_string(),
    )
        .into_response()
}

async fn handle(State(hub): State<FakeHub>, uri: Uri, headers: HeaderMap) -> Response {
    hub.requests.lock().unwrap().push(Recorded {
        path_and_query: uri
            .path_and_query()
            .map(ToString::to_string)
            .unwrap_or_default(),
        authorization: headers
            .get(AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned),
    });
    let path = uri.path();

    if path == "/api/models" {
        return search(&uri);
    }
    if path == "/api/datasets" {
        // Like the real Hub.
        let query = uri.query().unwrap_or("");
        if query.contains("expand=pipeline_tag") || query.contains("expand=library_name") {
            return StatusCode::BAD_REQUEST.into_response();
        }
        return search(&uri);
    }
    let overview = |group: &str| {
        path.strip_prefix(group)?
            .strip_suffix("/overview")
            .map(str::to_owned)
    };
    if let Some(name) = overview("/api/organizations/") {
        return org_overview(&name);
    }
    if let Some(name) = overview("/api/users/") {
        return user_overview(&name);
    }
    let info = path.strip_prefix("/api/models/");
    if let Some(rest) = info.or_else(|| path.strip_prefix("/api/datasets/"))
        && let Some((id, _revision)) = rest.split_once("/revision/")
    {
        return model(id).await;
    }
    if path.contains("/resolve/") {
        let target = hub.redirect.lock().unwrap().clone();
        return match target {
            Some(t) => (
                StatusCode::FOUND,
                [(
                    LOCATION,
                    HeaderValue::from_str(&format!("{t}/cdn/file")).unwrap(),
                )],
            )
                .into_response(),
            None => StatusCode::NOT_FOUND.into_response(),
        };
    }
    if path == "/cdn/file" {
        return "cdn-bytes".into_response();
    }
    StatusCode::NOT_FOUND.into_response()
}

fn search(uri: &Uri) -> Response {
    match query_param(uri, "search").as_deref() {
        Some("error-401") => return StatusCode::UNAUTHORIZED.into_response(),
        Some("error-500") => return StatusCode::INTERNAL_SERVER_ERROR.into_response(),
        Some("error-429") => {
            return (StatusCode::TOO_MANY_REQUESTS, [("retry-after", "9")]).into_response();
        }
        Some("minimal") => {
            let body = json!([
                {"id": "gpt2", "gated": "manual"},
                {"id": "org/auto", "gated": "auto", "private": true, "author": "org"}
            ]);
            return json_response(StatusCode::OK, body);
        }
        _ => {}
    }
    let start = match query_param(uri, "cursor") {
        None => 0,
        Some(c) if c == CURSOR_RAW => 30,
        Some(_) => return StatusCode::BAD_REQUEST.into_response(),
    };
    let end = (start + 30).min(45);
    let items: Vec<Value> = (start..end).map(search_item).collect();
    let mut response = json_response(StatusCode::OK, Value::Array(items));
    if end < 45 {
        let link = format!(
            "<https://huggingface.co/api/models?limit=30&expand=author&cursor={CURSOR_ENCODED}>; rel=\"next\""
        );
        response
            .headers_mut()
            .insert("link", HeaderValue::from_str(&link).unwrap());
    }
    response
}

/// Like the Hub: a user is not at the organization path, and without a token
/// some names give 401 instead of 404.
fn org_overview(name: &str) -> Response {
    match name {
        "Qwen" => json_response(
            StatusCode::OK,
            json!({
                "_id": "abc", "avatarUrl": "https://cdn.example/qwen.png", "fullname": "Qwen",
                "name": "Qwen", "isVerified": false, "plan": "team", "numUsers": 193,
                "numModels": 471, "numSpaces": 34, "numDatasets": 13, "numFollowers": 124125
            }),
        ),
        "sparse-org" => json_response(StatusCode::OK, json!({"_id": "abc", "isVerified": true})),
        "ghost-401" | "user-401" => StatusCode::UNAUTHORIZED.into_response(),
        "limited" => (StatusCode::TOO_MANY_REQUESTS, [("retry-after", "11")]).into_response(),
        "boom" => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
        "garbage" => "this is not json".into_response(),
        _ => StatusCode::NOT_FOUND.into_response(),
    }
}

fn user_overview(name: &str) -> Response {
    match name {
        // No `name` field.
        "julien-c" => json_response(
            StatusCode::OK,
            json!({
                "_id": "abc", "avatarUrl": "https://cdn.example/j.png", "isPro": true,
                "fullname": "Julien Chaumond", "numModels": 53, "numDatasets": 27,
                "numFollowers": 5441, "orgs": [{"name": "huggingface"}]
            }),
        ),
        "user-401" => json_response(StatusCode::OK, json!({"fullname": null, "isPro": null})),
        // Like the Hub: a name in another case redirects to the right one.
        "Julien-C" => (
            StatusCode::TEMPORARY_REDIRECT,
            [(LOCATION, "/api/users/julien-c/overview")],
        )
            .into_response(),
        "ghost-401" => StatusCode::UNAUTHORIZED.into_response(),
        "user-limited" => (StatusCode::TOO_MANY_REQUESTS, [("retry-after", "13")]).into_response(),
        _ => StatusCode::NOT_FOUND.into_response(),
    }
}

async fn model(id: &str) -> Response {
    // `id` arrives percent-encoded; ids contain no characters that need it.
    match id {
        "fake/ok" => json_response(
            StatusCode::OK,
            info_json(id, json!(false), &["license:mit", "gguf"]),
        ),
        "fake/gated-auto" => json_response(StatusCode::OK, info_json(id, json!("auto"), &[])),
        "fake/gated-manual" => json_response(StatusCode::OK, info_json(id, json!("manual"), &[])),
        "fake/gated-true" => json_response(StatusCode::OK, info_json(id, json!(true), &[])),
        "fake/private" => StatusCode::UNAUTHORIZED.into_response(),
        "fake/forbidden" => StatusCode::FORBIDDEN.into_response(),
        "fake/missing" => StatusCode::NOT_FOUND.into_response(),
        "fake/limited" => (StatusCode::TOO_MANY_REQUESTS, [("retry-after", "17")]).into_response(),
        "fake/limited-rl" => (
            StatusCode::TOO_MANY_REQUESTS,
            [
                ("ratelimit", "\"api\";r=0;t=42"),
                ("ratelimit-policy", "\"fixed window\";\"api\";q=500;w=300"),
            ],
        )
            .into_response(),
        "fake/boom" => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
        "fake/unavailable" => StatusCode::SERVICE_UNAVAILABLE.into_response(),
        "fake/teapot" => StatusCode::IM_A_TEAPOT.into_response(),
        "fake/garbage" => "this is not json".into_response(),
        "fake/badsha" => {
            let mut v = info_json(id, json!(false), &[]);
            v["sha"] = json!("xyz");
            json_response(StatusCode::OK, v)
        }
        "fake/evilpath" => {
            let mut v = info_json(id, json!(false), &[]);
            v["siblings"][0]["rfilename"] = json!("../../etc/passwd");
            json_response(StatusCode::OK, v)
        }
        "fake/slow" => {
            tokio::time::sleep(Duration::from_secs(3)).await;
            json_response(StatusCode::OK, info_json(id, json!(false), &[]))
        }
        _ => StatusCode::NOT_FOUND.into_response(),
    }
}

/// A running HGDS server on an ephemeral port.
pub struct TestApp {
    pub base: String,
    pub addr: SocketAddr,
    pub hub: FakeHub,
    pub client: reqwest::Client,
    _data: tempfile::TempDir,
}

pub async fn start_app() -> TestApp {
    start_app_with(|_| {}).await
}

/// Starts the app after letting the caller swap parts of the state (auth TTL, hub options).
pub async fn start_app_with(customize: impl FnOnce(&mut AppState)) -> TestApp {
    let hub = FakeHub::start().await;
    let data = tempfile::tempdir().unwrap();
    let hub_url = hub.url();
    let data_dir = data.path().to_str().unwrap().to_owned();
    let config = Config::from_lookup(|k| match k {
        "HGDS_PASSWORD" => Some(PASSWORD.to_owned()),
        "HGDS_HF_BASE" => Some(hub_url.clone()),
        "HGDS_DATA_DIR" => Some(data_dir.clone()),
        "HF_TOKEN" => Some(HF_TOKEN.to_owned()),
        _ => None,
    })
    .unwrap();
    let db = Db::open(&data.path().join("hgds.db")).unwrap();
    let mut state = AppState::new(config, db, &tokio::runtime::Handle::current()).unwrap();
    customize(&mut state);

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let app = api::router(state).into_make_service_with_connect_info::<SocketAddr>();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    TestApp {
        base: format!("http://{addr}"),
        addr,
        hub,
        client: reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .unwrap(),
        _data: data,
    }
}

impl TestApp {
    pub fn url(&self, path: &str) -> String {
        format!("{}{path}", self.base)
    }

    /// POST /api/login with the right password; returns the `Cookie` header value.
    pub async fn login(&self) -> String {
        let resp = self
            .client
            .post(self.url("/api/login"))
            .json(&json!({ "password": PASSWORD }))
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), 204);
        let set = resp.headers()["set-cookie"].to_str().unwrap().to_owned();
        set.split(';').next().unwrap().to_owned()
    }

    pub async fn get(&self, path: &str, cookie: &str) -> reqwest::Response {
        self.client
            .get(self.url(path))
            .header("cookie", cookie)
            .send()
            .await
            .unwrap()
    }
}

/// Asserts the body is the contract error `{"error":{"code","message"}}` and returns the code.
pub async fn error_code(resp: reqwest::Response) -> String {
    let ct = resp.headers()["content-type"].to_str().unwrap().to_owned();
    assert!(ct.starts_with("application/json"), "{ct}");
    let body: Value = resp.json().await.unwrap();
    let err = body["error"].as_object().expect("error object");
    assert_eq!(err.len(), 2, "{body}");
    assert!(err["message"].as_str().is_some_and(|m| !m.is_empty()));
    err["code"].as_str().unwrap().to_owned()
}
