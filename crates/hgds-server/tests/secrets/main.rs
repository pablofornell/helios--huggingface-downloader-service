//! No password, token, cookie or signed URL reaches the log or the database. No
//! answer of an access form reaches the log.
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
use std::time::Duration;

use serde_json::json;
use tracing_subscriber::EnvFilter;

use api_app::{Api, PASSWORD, expect_error, status_json};
use support::{GatedModel, MODEL, Reply, one_file};

const HF_TOKEN: &str = "hf_api_token"; // set by `Api`
const WRONG_PASSWORD: &str = "a-wrong-password";
const SAVED_TOKEN: &str = "hf_saved_token";
const REFUSED_TOKEN: &str = "hf_refused_token";
/// In the profile and in the form: not in the log.
const PERSONAL: [&str; 3] = ["Adelheid", "1987-06-05", "a-secret-phone"];
/// Only in the form: not in the database either.
const ANSWER: &str = "a-secret-answer";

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

async fn use_a_saved_token(api: &Api) {
    api.net.set_user(SAVED_TOKEN, "ada", Duration::ZERO);
    let put = |token: &str| api.put("/api/token", json!({ "token": token }));
    expect_error(put(REFUSED_TOKEN).await, 400, "invalid_token").await;
    let bad = json!({"token": [SAVED_TOKEN]});
    expect_error(api.put("/api/token", bad).await, 400, "invalid_request").await;
    assert_eq!(put(SAVED_TOKEN).await.status(), 200);
    assert_eq!(api.delete("/api/token").await.status(), 200);
    // A file that cannot be replaced: the error is logged.
    let file = api.dir.path().join("hf_token");
    std::fs::create_dir(&file).unwrap();
    expect_error(put(SAVED_TOKEN).await, 500, "internal").await;
    std::fs::remove_dir(&file).unwrap();
    // A bad file at the start: the warning does not show it.
    std::fs::write(&file, format!("{SAVED_TOKEN} {SAVED_TOKEN}")).unwrap();
    assert!(api.state.token_file.load().is_none());
    // The downloads below use it.
    assert_eq!(put(SAVED_TOKEN).await.status(), 200);
}

async fn use_an_access_form(api: &Api) {
    const ID: &str = "org/gated";
    let restricted = |message: &str| {
        let headers = vec![
            ("x-error-code", "GatedRepo".to_owned()),
            ("x-error-message", message.to_owned()),
        ];
        (403, headers)
    };
    let mut model = GatedModel {
        info: json!({"id": ID, "gated": "auto", "siblings": [{"rfilename": "a.bin"}],
            "cardData": {"extra_gated_fields": {"First name": "text", "Why": "text"}}})
        .to_string(),
        file: restricted("Access is restricted."),
        ask: (500, None),
        file_after: Some(restricted("awaiting a review")),
    };
    let profile = json!({"first_name": PERSONAL[0], "last_name": "", "email": "",
        "date_of_birth": PERSONAL[1], "country": "", "affiliation": "", "job_title": "",
        "website": "", "intended_use": "", "accept_terms": true,
        "custom": [{"label": "Phone", "value": PERSONAL[2]}]});
    let put = api.put("/api/access-profile", profile.clone()).await;
    assert_eq!(put.status(), 200);
    let mut bad = profile;
    bad["custom"][0] = json!(PERSONAL[2]);
    let put = api.put("/api/access-profile", bad).await;
    expect_error(put, 400, "invalid_request").await;

    let answers = json!({"First name": PERSONAL[0], "Why": ANSWER});
    api.net.set_gated(ID, model.clone());
    let (_, form) = status_json(api.get(&format!("/api/access?id={ID}")).await).await;
    let form_id = &form["form_id"];
    let ask = |answers| {
        let body = json!({"id": ID, "form_id": form_id, "answers": answers});
        api.post("/api/access", body)
    };
    for (status, location, want) in [
        (500, None, 502),
        (403, None, 403),
        (303, Some("/login".to_owned()), 403),
        (303, Some(format!("/{ID}")), 200),
    ] {
        model.ask = (status, location);
        api.net.set_gated(ID, model.clone());
        assert_eq!(ask(answers.clone()).await.status(), want);
    }
    let wrong = json!({"First name": [PERSONAL[0]], "Why": {"x": ANSWER}});
    expect_error(ask(wrong).await, 400, "invalid_request").await;
    api.get(&format!("/api/access?id={ID}")).await;
    assert_eq!(api.net.asked().len(), 4);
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

    use_a_saved_token(api).await;
    use_an_access_form(api).await;

    // One good download and downloads that fail in different ways.
    let id = api.create_job(MODEL).await;
    api.wait_state(&id, "done").await;
    // A download link: its token is the permission.
    let (_, link) = status_json(api.post(&format!("/api/jobs/{id}/link"), json!({})).await).await;
    let link = link["path"].as_str().unwrap().to_owned();
    assert_eq!(api.get(&link).await.status(), 200);
    assert_eq!(api.get(&format!("{link}x")).await.status(), 200);
    assert_eq!(api.get(&format!("{link}/more")).await.status(), 404);
    let link = link.split('/').nth(3).unwrap().to_owned();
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
        SAVED_TOKEN,
        REFUSED_TOKEN,
        ANSWER,
        "TOP-SECRET-SIGNATURE", // in the query of the signed URL
    ]
    .map(str::to_owned)
    .into_iter()
    .chain(tokens)
    .chain([link])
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
    for expected in [
        "/api/login",
        "/api/access",
        "cannot save the token",
        "has no valid token",
        "job failed",
        "the trace level is open",
    ] {
        assert!(find(&text, expected), "no {expected:?} in the log");
    }
    let personal = PERSONAL.map(str::to_owned);
    for secret in secrets.iter().chain(&personal) {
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
