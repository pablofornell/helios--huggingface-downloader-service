//! No password, token, cookie or signed URL reaches the log or the database.
//!
//! Its own test binary, because the log of a process can be set up only once.

// Shared with the other tests.
#[allow(dead_code)]
#[path = "../it/api_app.rs"]
mod api_app;
#[allow(dead_code)]
#[path = "../engine/support.rs"]
mod support;

use std::io;
use std::sync::{Arc, Mutex};

use serde_json::json;
use tracing_subscriber::EnvFilter;

use api_app::{Api, PASSWORD, expect_error};
use support::{MODEL, Reply, one_file};

const HF_TOKEN: &str = "hf_api_token"; // set by `Api`
const WRONG_PASSWORD: &str = "a-wrong-password";

#[derive(Clone, Default)]
struct Log(Arc<Mutex<Vec<u8>>>);

impl io::Write for Log {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(data);
        Ok(data.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Uses everything that handles a secret, with success and with failure.
async fn use_the_server(api: &Api) -> Vec<String> {
    // Logins: wrong, malformed, and right ones.
    let login = |body: String| {
        api.client
            .post(api.url("/api/login"))
            .header("content-type", "application/json")
            .body(body)
            .send()
    };
    let wrong = login(json!({ "password": WRONG_PASSWORD }).to_string()).await;
    expect_error(wrong.unwrap(), 401, "invalid_password").await;
    for body in [
        format!("{{\"password\": [\"{WRONG_PASSWORD}\"]}}"),
        format!("\"{WRONG_PASSWORD}\""),
        format!("{{\"password\": {{\"{WRONG_PASSWORD}\": 1}}}}"),
    ] {
        expect_error(login(body).await.unwrap(), 400, "invalid_request").await;
    }
    let other = api.login().await;

    api.ready().await;
    api.get("/api/models?q=x").await;
    api.get(&format!("/api/model?id={MODEL}")).await;
    let events = api.get("/api/events").await;
    api.get("/api/settings").await;

    // One good download and downloads that fail in different ways.
    let id = api.create_job(MODEL).await;
    api.wait_state(&id, "done").await;
    for (i, reply) in [Reply::Status(403), Reply::Status(500), Reply::Garbage]
        .into_iter()
        .enumerate()
    {
        let model = format!("org/failing{i}");
        api.net.set_model(&model, &one_file());
        api.net.always("big.bin", reply);
        let id = api.create_job(&model).await;
        api.wait_state(&id, "failed").await;
    }
    api.net.set_model("org/dead", &one_file());
    api.net.always("big.bin", Reply::Normal);
    api.net.script_hub("big.bin", &vec![Reply::DeadCdn; 10]);
    let id = api.create_job("org/dead").await;
    api.wait_state(&id, "failed").await;

    drop(events);
    let logout = api.post("/api/logout", json!({})).await;
    assert_eq!(logout.status(), 204);
    let cookies = [api.cookie.clone(), other];
    let tokens = cookies.map(|c| c.split_once('=').unwrap().1.to_owned());
    [
        PASSWORD,
        WRONG_PASSWORD,
        HF_TOKEN,
        "TOP-SECRET-SIGNATURE", // in the query of the signed URL
    ]
    .map(str::to_owned)
    .into_iter()
    .chain(tokens)
    .collect()
}

fn find(data: &[u8], text: &str) -> bool {
    data.windows(text.len()).any(|w| w == text.as_bytes())
}

#[tokio::test]
async fn secrets_stay_out_of_the_log_and_the_database() {
    let log = Log::default();
    let out = log.clone();
    // The log of the server, with the most that `RUST_LOG` can ask for.
    let filter = EnvFilter::new(
        "trace,reqwest::connect=trace,hyper_util=trace,h2=trace,axum::rejection=trace",
    );
    let subscriber = hgds_server::logging::subscriber(filter, move || out.clone());
    tracing::subscriber::set_global_default(subscriber).unwrap();

    tracing::trace!("the trace level is open");
    let api = Api::start().await;
    let secrets = use_the_server(&api).await;

    let text = log.0.lock().unwrap().clone();
    // The log is really there: requests, job errors, and the trace level.
    for expected in ["/api/login", "job failed", "the trace level is open"] {
        assert!(find(&text, expected), "no {expected:?} in the log");
    }
    for secret in &secrets {
        let lines = String::from_utf8_lossy(&text);
        let line = lines.lines().find(|l| l.contains(secret.as_str()));
        assert!(line.is_none(), "{secret:?} is in the log: {line:?}");
    }

    api.state.queue.shutdown().await;
    let path = api.dir.path().join("hgds.db");
    let wal = api.dir.path().join("hgds.db-wal");
    let check = |what: &str| {
        for file in [&path, &wal] {
            let data = std::fs::read(file).unwrap();
            for secret in &secrets {
                let where_ = file.display();
                assert!(!find(&data, secret), "{secret:?} in {where_} {what}");
            }
        }
    };
    check("before the checkpoint");
    let conn = rusqlite::Connection::open(&path).unwrap();
    let busy: i64 = conn
        .query_row("PRAGMA wal_checkpoint(FULL)", [], |r| r.get(0))
        .unwrap();
    assert_eq!(busy, 0);
    check("after the checkpoint");
    // The scan can find things: the models are in the main file now.
    let data = std::fs::read(&path).unwrap();
    assert!(find(&data, "org/failing0") && find(&data, MODEL));
}
