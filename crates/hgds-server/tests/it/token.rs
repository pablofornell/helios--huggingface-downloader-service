//! The token that is saved in the interface.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::time::Duration;

use hgds_server::api::AppState;
use hgds_server::config::Config;
use hgds_server::db::Db;
use reqwest::Method;
use serde_json::{Value, json};
use tokio::runtime::Handle;

use crate::api_app::{Api, Options, PASSWORD, eventually_async, expect_error, status_json};
use crate::support::{MODEL, Reply};

const ENV_TOKEN: &str = "hf_api_token"; // set by `Api`
const NOW: Duration = Duration::ZERO;

fn file(api: &Api) -> PathBuf {
    api.dir.path().join("hf_token")
}

/// Source and user of the token in the settings.
fn account(settings: &Value) -> (&Value, &Value, &Value) {
    (
        &settings["hf_token_set"],
        &settings["hf_token_source"],
        &settings["hf_user"],
    )
}

async fn settings(api: &Api) -> Value {
    status_json(api.get("/api/settings").await).await.1
}

async fn save(api: &Api, token: &str) -> (u16, Value) {
    status_json(api.put("/api/token", json!({ "token": token })).await).await
}

/// The token that the server really sends to the Hub.
async fn token_in_use(api: &Api) -> Option<String> {
    let id = "org/probe";
    api.net.set_gated(
        id,
        crate::support::GatedModel {
            info: json!({"id": id, "gated": false}).to_string(),
            ..Default::default()
        },
    );
    let resp = api.get(&format!("/api/access?id={id}")).await;
    assert_eq!(resp.status(), 200);
    let (_, _, authorization) = api.net.gated_seen().pop().unwrap();
    authorization.map(|a| a.strip_prefix("Bearer ").unwrap().to_owned())
}

/// What a new start of the server would use.
fn after_restart(api: &Api) -> Option<(String, Option<String>)> {
    let dir = api.dir.path().to_str().unwrap().to_owned();
    let config = Config::from_lookup(|k| match k {
        "HGDS_PASSWORD" => Some(PASSWORD.to_owned()),
        "HGDS_DATA_DIR" => Some(dir.clone()),
        "HF_TOKEN" => Some(ENV_TOKEN.to_owned()),
        _ => None,
    })
    .unwrap();
    let db = Db::open(&api.dir.path().join("hgds.db")).unwrap();
    let state = AppState::new(config, db, &Handle::current()).unwrap();
    let account = state.hub.account()?;
    let source = serde_json::to_value(account.source).unwrap();
    Some((source.as_str().unwrap().to_owned(), account.user))
}

#[tokio::test]
async fn the_token_routes_need_a_session() {
    let api = Api::start().await;
    api.net.set_user("hf_new", "ada", NOW);
    for method in [Method::PUT, Method::DELETE] {
        let body = Some(json!({"token": "hf_new"}));
        let resp = api.send(method, "/api/token", body, None).await;
        expect_error(resp, 401, "unauthorized").await;
    }
    assert!(!file(&api).exists());
    assert_eq!(api.net.whoami_seen(), 0);
}

#[tokio::test]
async fn save_a_token_and_remove_it() {
    let api = Api::start().await;
    api.net.set_user("hf_new", "ada", NOW);
    assert_eq!(token_in_use(&api).await.as_deref(), Some(ENV_TOKEN));

    let (status, body) = save(&api, " hf_new\n").await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(account(&body), (&json!(true), &json!("ui"), &json!("ada")));
    assert_eq!(settings(&api).await, body);
    assert!(!body.to_string().contains("hf_new"));
    // It wins over HF_TOKEN, at once and after a restart.
    assert_eq!(token_in_use(&api).await.as_deref(), Some("hf_new"));
    let ui = Some(("ui".to_owned(), Some("ada".to_owned())));
    assert_eq!(after_restart(&api), ui);
    let mode = fs::metadata(file(&api)).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600);
    assert!(
        fs::read_to_string(file(&api))
            .unwrap()
            .starts_with("hf_new\n")
    );

    let (status, body) = status_json(api.delete("/api/token").await).await;
    assert_eq!(status, 200);
    let env = (&json!(true), &json!("env"), &Value::Null);
    assert_eq!(account(&body), env);
    assert_eq!(token_in_use(&api).await.as_deref(), Some(ENV_TOKEN));
    assert!(!file(&api).exists());
    assert_eq!(after_restart(&api), Some(("env".to_owned(), None)));
    // Once more: nothing to remove.
    let (status, body) = status_json(api.delete("/api/token").await).await;
    assert_eq!((status, account(&body)), (200, env));
}

#[tokio::test]
async fn without_hf_token_the_saved_one_is_the_only_one() {
    let api = Api::start_with(Options {
        no_token: true,
        ..Options::default()
    })
    .await;
    api.net.set_user("hf_new", "ada", NOW);
    assert_eq!(token_in_use(&api).await, None);
    save(&api, "hf_new").await;
    assert_eq!(token_in_use(&api).await.as_deref(), Some("hf_new"));
    let (_, body) = status_json(api.delete("/api/token").await).await;
    assert_eq!(account(&body), (&json!(false), &Value::Null, &Value::Null));
    assert_eq!(token_in_use(&api).await, None);
}

#[tokio::test]
async fn a_token_that_fails_the_check_changes_nothing() {
    let api = Api::start().await;
    api.net.set_user("hf_good", "ada", NOW);
    save(&api, "hf_good").await;
    let before = fs::read(file(&api)).unwrap();
    let seen = api.net.whoami_seen();
    let put = |body: Value| api.put("/api/token", body);

    // Malformed: the Hub is not even asked.
    for bad in ["", "  ", "two words", "a\nb", "é", &"x".repeat(1001)] {
        expect_error(put(json!({ "token": bad })).await, 400, "invalid_token").await;
    }
    for bad in [
        json!({}),
        json!({"token": 1}),
        json!({"token": "x", "a": 1}),
    ] {
        expect_error(put(bad).await, 400, "invalid_request").await;
    }
    assert_eq!(api.net.whoami_seen(), seen);

    // The Hub does not know it.
    expect_error(put(json!({"token": "hf_bad"})).await, 400, "invalid_token").await;
    for (status, reply, want, code) in [
        (403, "", 400, "invalid_token"),
        (429, "", 503, "hf_rate_limited"),
        (404, "", 502, "hf_unavailable"),
        (500, "", 502, "hf_unavailable"),
        (302, "", 502, "hf_unavailable"),
        (200, "<html>", 502, "hf_unavailable"),
        (200, "{}", 502, "hf_unavailable"),
        (200, r#"{"name":""}"#, 502, "hf_unavailable"),
        (200, r#"{"name":"a\nb"}"#, 502, "hf_unavailable"),
    ] {
        api.net.set_whoami(Some((status, reply)));
        expect_error(put(json!({"token": "hf_other"})).await, want, code).await;
    }
    api.net.set_whoami(None);

    assert_eq!(fs::read(file(&api)).unwrap(), before);
    assert_eq!(settings(&api).await["hf_user"], "ada");
    assert_eq!(token_in_use(&api).await.as_deref(), Some("hf_good"));
}

#[tokio::test]
async fn an_unreachable_hub_saves_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().to_str().unwrap().to_owned();
    let config = Config::from_lookup(|k| match k {
        "HGDS_PASSWORD" => Some(PASSWORD.to_owned()),
        "HGDS_DATA_DIR" => Some(path.clone()),
        "HGDS_HF_BASE" => Some("http://127.0.0.1:1".to_owned()),
        _ => None,
    })
    .unwrap();
    let db = Db::open(&dir.path().join("hgds.db")).unwrap();
    let state = AppState::new(config, db, &Handle::current()).unwrap();
    let body = axum::extract::State(state.clone());
    let sent = serde_json::from_value(json!({"token": "hf_x"})).unwrap();
    let result = hgds_server::token::put_token(body, hgds_server::api::ApiJson(sent)).await;
    assert_eq!(result.err().unwrap().code.as_str(), "hf_unavailable");
    assert!(state.hub.account().is_none());
    assert!(!dir.path().join("hf_token").exists());
}

#[tokio::test]
async fn a_full_disk_keeps_the_old_token() {
    let api = Api::start().await;
    api.net.set_user("hf_new", "ada", NOW);
    // Like a full disk: the file cannot be put in place.
    fs::create_dir(file(&api)).unwrap();
    let resp = api.put("/api/token", json!({"token": "hf_new"})).await;
    expect_error(resp, 500, "internal").await;
    assert_eq!(settings(&api).await["hf_token_source"], "env");
    assert_eq!(token_in_use(&api).await.as_deref(), Some(ENV_TOKEN));
    expect_error(api.delete("/api/token").await, 500, "internal").await;
}

#[tokio::test]
async fn a_bad_file_does_not_stop_the_server() {
    for text in ["", "not a token", "\0\0"] {
        let api = Api::start_with(Options {
            token_file: Some(text.to_owned()),
            ..Options::default()
        })
        .await;
        assert_eq!(settings(&api).await["hf_token_source"], "env");
        assert_eq!(token_in_use(&api).await.as_deref(), Some(ENV_TOKEN));
    }
    // A file made by hand works; nobody knows its user.
    let api = Api::start_with(Options {
        token_file: Some("hf_by_hand\n".to_owned()),
        ..Options::default()
    })
    .await;
    let body = settings(&api).await;
    assert_eq!(account(&body), (&json!(true), &json!("ui"), &Value::Null));
    assert_eq!(token_in_use(&api).await.as_deref(), Some("hf_by_hand"));
}

#[tokio::test]
async fn changes_at_the_same_time_leave_one_token_everywhere() {
    let api = Api::start().await;
    for i in 0..8u64 {
        let delay = Duration::from_millis(5 * (i % 3));
        api.net
            .set_user(&format!("hf_t{i}"), &format!("user{i}"), delay);
    }
    for round in 0..5 {
        let puts = (0..8).map(|i| {
            let (api, token) = (&api, format!("hf_t{i}"));
            async move {
                if i == round {
                    assert_eq!(api.delete("/api/token").await.status(), 200);
                }
                assert_eq!(save(api, &token).await.0, 200);
            }
        });
        futures_util::future::join_all(puts).await;
        let in_use = token_in_use(&api).await.unwrap();
        let user = in_use.replace("hf_t", "user");
        assert_eq!(settings(&api).await["hf_user"], user);
        let text = fs::read_to_string(file(&api)).unwrap();
        assert!(text.starts_with(&format!("{in_use}\n")), "{in_use}");
        assert_eq!(after_restart(&api), Some(("ui".to_owned(), Some(user))));
    }
}

#[tokio::test]
async fn a_client_that_goes_away_leaves_everything_or_nothing() {
    let api = Api::start().await;
    api.net
        .set_user("hf_slow", "slow", Duration::from_millis(300));
    api.net.set_user("hf_new", "ada", NOW);
    let put = |token: &str| {
        api.client
            .put(api.url("/api/token"))
            .header("cookie", &api.cookie)
            .json(&json!({ "token": token }))
            .timeout(Duration::from_millis(100))
            .send()
    };
    // Gone during the check: nothing is saved.
    assert!(put("hf_slow").await.is_err());
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert!(!file(&api).exists());
    assert_eq!(settings(&api).await["hf_token_source"], "env");

    // Gone while the change waits for its turn: file and memory still agree.
    api.gate.hang();
    let db = api.state.db.clone();
    let busy = {
        let queue = api.state.queue.clone();
        tokio::spawn(async move { queue.run(move |_| Ok(db.download_path()?)).await })
    };
    let gate = &api.gate;
    eventually_async("the thread is busy", || async { gate.waiting() > 0 }).await;
    assert!(put("hf_new").await.is_err());
    api.gate.release();
    busy.await.unwrap().ok().unwrap();
    let saved = settings(&api).await["hf_user"] == "ada";
    assert_eq!(file(&api).exists(), saved);
    let want = if saved { "hf_new" } else { ENV_TOKEN };
    assert_eq!(token_in_use(&api).await.as_deref(), Some(want));
}

#[tokio::test]
async fn a_running_job_uses_the_new_token() {
    let api = Api::start().await;
    api.ready().await;
    api.net.set_user("hf_new", "ada", NOW);
    api.net.script_hub("big.bin", &[Reply::Limited(2)]);
    let id = api.create_job(MODEL).await;
    let net = &api.net;
    eventually_async("the first request", || async {
        net.resolves("big.bin").len() == 1
    })
    .await;
    assert_eq!(save(&api, "hf_new").await.0, 200);
    // The server asks again by itself after the pause.
    let job = api.wait_state(&id, "done").await;
    assert_eq!(job["state"], "done");
    let sent: Vec<_> = api
        .net
        .resolves("big.bin")
        .into_iter()
        .map(|r| r.authorization.unwrap())
        .collect();
    assert_eq!(sent.first().unwrap(), &format!("Bearer {ENV_TOKEN}"));
    assert_eq!(sent.last().unwrap(), "Bearer hf_new");
    // The CDN never gets a token.
    assert!(
        api.net
            .all_cdn_seen()
            .iter()
            .all(|r| r.authorization.is_none())
    );
}

#[tokio::test]
async fn a_new_token_forgets_the_model_info() {
    let api = Api::start().await;
    api.net.set_user("hf_new", "ada", NOW);
    let path = format!("/api/model?id={MODEL}");
    api.get(&path).await;
    api.get(&path).await;
    assert_eq!(api.net.info_seen().len(), 1);
    save(&api, "hf_new").await;
    api.get(&path).await;
    assert_eq!(api.net.info_seen().len(), 2);
    api.delete("/api/token").await;
    api.get(&path).await;
    assert_eq!(api.net.info_seen().len(), 3);
}
