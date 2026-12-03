//! A running HGDS server with the real queue, a fake Hub with CDN and a temporary
//! storage, for the job, settings, storage and event routes.

use std::net::SocketAddr;
use std::time::{Duration, Instant};

use hgds_server::api::{self, AppState};
use hgds_server::auth::Auth;
use hgds_server::config::Config;
use hgds_server::db::Db;
use hgds_server::storage::{MARKER, Storage};
use reqwest::Method;
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio::runtime::Handle;
use tokio::task::JoinHandle;

use crate::support::{DbGate, Faults, MODEL, Net, limits, one_file};

pub const PASSWORD: &str = "api-password";

#[derive(Default)]
pub struct Options {
    pub no_token: bool,
    /// The file of the saved token at the start.
    pub token_file: Option<String>,
    pub session_ttl: Option<Duration>,
    pub ping_interval: Option<Duration>,
    /// Runs the engine on another runtime than the server.
    pub engine: Option<Handle>,
}

pub struct Api {
    pub net: Net,
    pub faults: Faults,
    pub gate: DbGate,
    pub state: AppState,
    pub addr: SocketAddr,
    pub client: reqwest::Client,
    pub cookie: String,
    /// Allowed root; holds `models` (the download root) after [`Api::ready`].
    pub dir: tempfile::TempDir,
    server: Option<JoinHandle<std::io::Result<()>>>,
}

impl Api {
    pub async fn start() -> Self {
        Self::start_with(Options::default()).await
    }

    pub async fn start_with(options: Options) -> Self {
        let net = Net::start().await;
        net.set_model(MODEL, &one_file());
        let dir = tempfile::tempdir().unwrap();
        let hub = format!("http://{}", net.hub);
        let roots = dir.path().to_str().unwrap().to_owned();
        if let Some(text) = &options.token_file {
            std::fs::write(dir.path().join("hf_token"), text).unwrap();
        }
        let config = Config::from_lookup(|k| match k {
            "HGDS_PASSWORD" => Some(PASSWORD.to_owned()),
            "HGDS_HF_BASE" => Some(hub.clone()),
            "HGDS_DATA_DIR" | "HGDS_ALLOWED_ROOTS" => Some(roots.clone()),
            "HF_TOKEN" if !options.no_token => Some("hf_api_token".to_owned()),
            _ => None,
        })
        .unwrap();
        let gate = DbGate::default();
        let db = Db::open_with(&dir.path().join("hgds.db"), Some(gate.hook())).unwrap();
        let faults = Faults::default();
        let storage = Storage::new(config.allowed_roots.clone(), limits(), Some(faults.hook()));
        let mut state = AppState::with_storage(
            config,
            db,
            storage,
            &options.engine.unwrap_or_else(Handle::current),
        )
        .unwrap();
        if let Some(interval) = options.ping_interval {
            state.ping_interval = interval;
        }
        if let Some(ttl) = options.session_ttl {
            state.auth =
                std::sync::Arc::new(Auth::new(&state.config.password).with_session_ttl(ttl));
        }

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let app = api::router(state.clone()).into_make_service_with_connect_info::<SocketAddr>();
        let stop = state.shutdown.clone();
        let server = tokio::spawn(async move {
            axum::serve(listener, app)
                .with_graceful_shutdown(stop.cancelled_owned())
                .await
        });
        let mut api = Self {
            net,
            faults,
            gate,
            state,
            addr,
            client: reqwest::Client::builder()
                .redirect(reqwest::redirect::Policy::none())
                .build()
                .unwrap(),
            cookie: String::new(),
            dir,
            server: Some(server),
        };
        api.cookie = api.login().await;
        api
    }

    pub fn url(&self, path: &str) -> String {
        format!("http://{}{path}", self.addr)
    }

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

    /// The download folder, initialized and set in the settings (through the API).
    pub async fn ready(&self) -> String {
        let root = self.root();
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(std::path::Path::new(&root).join(MARKER), "x").unwrap();
        let resp = self
            .put("/api/settings", json!({ "download_path": root }))
            .await;
        assert_eq!(resp.status(), 200);
        root
    }

    pub fn root(&self) -> String {
        self.dir.path().join("models").to_str().unwrap().to_owned()
    }

    pub async fn send(
        &self,
        method: Method,
        path: &str,
        body: Option<Value>,
        cookie: Option<&str>,
    ) -> reqwest::Response {
        let mut req = self.client.request(method.clone(), self.url(path));
        if let Some(cookie) = cookie {
            req = req.header("cookie", cookie);
        }
        if method != Method::GET {
            req = req.json(&body.unwrap_or_else(|| json!({})));
        }
        req.send().await.unwrap()
    }

    pub async fn get(&self, path: &str) -> reqwest::Response {
        self.send(Method::GET, path, None, Some(&self.cookie)).await
    }

    pub async fn post(&self, path: &str, body: Value) -> reqwest::Response {
        self.send(Method::POST, path, Some(body), Some(&self.cookie))
            .await
    }

    pub async fn put(&self, path: &str, body: Value) -> reqwest::Response {
        self.send(Method::PUT, path, Some(body), Some(&self.cookie))
            .await
    }

    pub async fn delete(&self, path: &str) -> reqwest::Response {
        self.send(Method::DELETE, path, None, Some(&self.cookie))
            .await
    }

    /// Creates a job for a model with the one 100 000 byte file; returns the id.
    pub async fn create_job(&self, model: &str) -> String {
        let resp = self.post("/api/jobs", json!({ "model_id": model })).await;
        let (status, body) = status_json(resp).await;
        assert_eq!(status, 201, "{body}");
        body["id"].as_str().unwrap().to_owned()
    }

    pub async fn job(&self, id: &str) -> Value {
        let (status, body) = status_json(self.get(&format!("/api/jobs/{id}")).await).await;
        assert_eq!(status, 200, "{body}");
        body
    }

    pub async fn wait_state(&self, id: &str, state: &str) -> Value {
        let end = Instant::now() + Duration::from_secs(15);
        loop {
            let job = self.job(id).await;
            if job["state"] == state {
                return job;
            }
            assert!(Instant::now() < end, "never {state}: {job}");
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    /// Stops the server like a stop signal does; returns how long it took.
    pub async fn stop_server(&mut self) -> Duration {
        let start = Instant::now();
        self.state.shutdown.cancel();
        let server = self.server.take().unwrap();
        tokio::time::timeout(Duration::from_secs(10), server)
            .await
            .expect("the server did not stop")
            .unwrap()
            .unwrap();
        start.elapsed()
    }
}

pub async fn status_json(resp: reqwest::Response) -> (u16, Value) {
    let status = resp.status().as_u16();
    let text = resp.text().await.unwrap();
    let body = if text.is_empty() {
        Value::Null
    } else {
        serde_json::from_str(&text).unwrap_or_else(|_| panic!("not JSON: {text:?}"))
    };
    (status, body)
}

/// Asserts the status and the contract error code.
pub async fn expect_error(resp: reqwest::Response, status: u16, code: &str) {
    assert_eq!(
        resp.headers()["cache-control"].to_str().unwrap(),
        "no-store"
    );
    let (got, body) = status_json(resp).await;
    assert_eq!(got, status, "{body}");
    assert_eq!(body["error"]["code"], code, "{body}");
    assert!(
        body["error"]["message"]
            .as_str()
            .is_some_and(|m| !m.is_empty())
    );
}

/// Waits for a condition on the files, up to 15 seconds.
pub async fn eventually_async<F, Fut>(what: &str, mut ok: F)
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = bool>,
{
    let end = Instant::now() + Duration::from_secs(15);
    while !ok().await {
        assert!(Instant::now() < end, "never happened: {what}");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}
