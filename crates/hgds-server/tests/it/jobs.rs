//! The job routes: every action in every state, errors and the shapes.

use std::collections::BTreeSet;
use std::path::Path;

use reqwest::Method;
use serde_json::{Value, json};

use crate::api_app::{Api, eventually_async, expect_error, status_json};
use crate::support::{COMMIT, MODEL, Reply, data, eventually, file, one_file};

const JOB_KEYS: [&str; 20] = [
    "commit",
    "created_at",
    "destination",
    "done_bytes",
    "error",
    "eta_seconds",
    "file_count",
    "files_done",
    "finished_at",
    "id",
    "kind",
    "model_id",
    "parquet_count",
    "revision",
    "root",
    "speed_bps",
    "started_at",
    "state",
    "total_bytes",
    "wait_reason",
];

fn keys(v: &Value) -> BTreeSet<&str> {
    v.as_object().unwrap().keys().map(String::as_str).collect()
}

/// A started app with a configured download folder and a second model.
async fn ready_api() -> Api {
    let api = Api::start().await;
    api.net.set_model("org/second", &one_file());
    api.ready().await;
    api
}

#[tokio::test]
async fn jobs_need_a_session() {
    let api = Api::start().await;
    let id = "00000000-0000-0000-0000-000000000000";
    let routes = [
        (Method::GET, "/api/jobs".to_owned()),
        (Method::POST, "/api/jobs".to_owned()),
        (Method::GET, format!("/api/jobs/{id}")),
        (Method::POST, format!("/api/jobs/{id}/pause")),
        (Method::POST, format!("/api/jobs/{id}/resume")),
        (Method::POST, format!("/api/jobs/{id}/retry")),
        (Method::POST, format!("/api/jobs/{id}/cancel")),
        (Method::DELETE, format!("/api/jobs/{id}")),
    ];
    for (method, path) in routes {
        let resp = api.send(method.clone(), &path, None, None).await;
        expect_error(resp, 401, "unauthorized").await;
        let resp = api
            .send(method, &path, None, Some("hgds_session=deadbeef"))
            .await;
        expect_error(resp, 401, "unauthorized").await;
    }
}

#[tokio::test]
async fn wrong_methods_and_unknown_paths_are_404() {
    let api = ready_api().await;
    let id = "00000000-0000-0000-0000-000000000000";
    let routes = [
        (Method::PUT, "/api/jobs".to_owned()),
        (Method::DELETE, "/api/jobs".to_owned()),
        (Method::POST, format!("/api/jobs/{id}")),
        (Method::PUT, format!("/api/jobs/{id}")),
        (Method::GET, format!("/api/jobs/{id}/pause")),
        (Method::DELETE, format!("/api/jobs/{id}/cancel")),
        (Method::POST, "/api/settings".to_owned()),
        (Method::DELETE, "/api/settings".to_owned()),
        (Method::POST, "/api/storage".to_owned()),
        (Method::GET, "/api/storage/test".to_owned()),
        (Method::GET, "/api/storage/initialize".to_owned()),
        (Method::POST, "/api/events".to_owned()),
        (Method::GET, format!("/api/jobs/{id}/pause/more")),
        (Method::GET, "/api/nothing-here".to_owned()),
    ];
    for (method, path) in routes {
        let resp = api.send(method, &path, None, Some(&api.cookie)).await;
        expect_error(resp, 404, "not_found").await;
    }
}

#[tokio::test]
async fn create_and_read_a_job() {
    let api = ready_api().await;
    let resp = api
        .post(
            "/api/jobs",
            json!({"model_id": MODEL, "revision": "main", "files": null}),
        )
        .await;
    assert_eq!(resp.status(), 201);
    assert_eq!(resp.headers()["cache-control"], "no-store");
    let created: Value = resp.json().await.unwrap();
    let id = created["id"].as_str().unwrap().to_owned();
    let mut expected = BTreeSet::from(JOB_KEYS);
    expected.insert("files");
    assert_eq!(keys(&created), expected);
    assert_eq!(created["model_id"], MODEL);
    assert_eq!(created["revision"], "main");
    assert_eq!(created["commit"], COMMIT);
    assert_eq!(created["root"], api.root());
    assert_eq!(created["destination"], format!("{}/{MODEL}", api.root()));
    assert_eq!(created["total_bytes"], 100_000);
    assert_eq!(created["file_count"], 1);
    assert!(matches!(
        created["state"].as_str(),
        Some("queued" | "running")
    ));
    let file = &created["files"][0];
    assert_eq!(
        keys(file),
        BTreeSet::from(["done_bytes", "error", "path", "size", "state"])
    );
    assert_eq!(file["path"], "big.bin");
    assert_eq!(file["size"], 100_000);

    let done = api.wait_state(&id, "done").await;
    assert_eq!(done["done_bytes"], 100_000);
    assert_eq!(done["files_done"], 1);
    assert_eq!(done["files"][0]["state"], "done");
    assert!(done["finished_at"].is_string());
    assert_eq!(
        std::fs::read(Path::new(&api.root()).join(MODEL).join("big.bin")).unwrap(),
        data(100_000, 1)
    );

    let (status, list) = status_json(api.get("/api/jobs").await).await;
    assert_eq!(status, 200);
    assert_eq!(keys(&list), BTreeSet::from(["jobs"]));
    let jobs = list["jobs"].as_array().unwrap();
    assert_eq!(jobs.len(), 1);
    assert_eq!(keys(&jobs[0]), BTreeSet::from(JOB_KEYS));
    assert_eq!(jobs[0]["id"], id);
}

#[tokio::test]
async fn list_is_newest_first() {
    let api = ready_api().await;
    api.net.always("big.bin", Reply::HangAfter(5000));
    let a = api.create_job(MODEL).await;
    let b = api.create_job("org/second").await;
    let (_, list) = status_json(api.get("/api/jobs").await).await;
    let ids: Vec<_> = list["jobs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|j| j["id"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(ids, [b, a]);
}

#[tokio::test]
async fn create_with_a_selection_of_files() {
    let api = ready_api().await;
    api.net.set_model(
        MODEL,
        &[
            file("a.bin", data(3000, 2), true),
            file("sub/b.txt", data(10, 3), false),
            file("c.bin", data(5000, 4), true),
        ],
    );
    let resp = api
        .post(
            "/api/jobs",
            json!({"model_id": MODEL, "files": ["c.bin", "a.bin"]}),
        )
        .await;
    let (status, body) = status_json(resp).await;
    assert_eq!(status, 201, "{body}");
    assert_eq!(body["file_count"], 2);
    assert_eq!(body["total_bytes"], 8000);
    assert_eq!(body["revision"], "main");
    let paths: Vec<_> = body["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["path"].as_str().unwrap())
        .collect();
    assert_eq!(paths, ["a.bin", "c.bin"]);
    let id = body["id"].as_str().unwrap();
    api.wait_state(id, "done").await;
    let dest = Path::new(&api.root()).join(MODEL);
    assert!(dest.join("a.bin").exists() && dest.join("c.bin").exists());
    assert!(!dest.join("sub").exists());
}

#[tokio::test]
async fn create_errors() {
    let api = Api::start().await;
    // Nothing is configured yet.
    let resp = api.post("/api/jobs", json!({"model_id": MODEL})).await;
    expect_error(resp, 409, "not_initialized").await;
    api.ready().await;

    for (body, code, status) in [
        (
            json!({"model_id": MODEL, "files": []}),
            "invalid_request",
            400,
        ),
        (
            json!({"model_id": MODEL, "files": ["nope.bin"]}),
            "invalid_request",
            400,
        ),
        (
            json!({"model_id": MODEL, "files": ["big.bin", "../x"]}),
            "invalid_request",
            400,
        ),
        (json!({}), "invalid_request", 400),
        (json!({"model_id": 7}), "invalid_request", 400),
        (
            json!({"model_id": MODEL, "files": "big.bin"}),
            "invalid_request",
            400,
        ),
        (
            json!({"model_id": MODEL, "extra": 1}),
            "invalid_request",
            400,
        ),
        (json!({"model_id": ""}), "invalid_request", 400),
        (json!({"model_id": "../../etc"}), "invalid_request", 400),
        (json!({"model_id": "org/unknown"}), "hf_not_found", 404),
    ] {
        let resp = api.post("/api/jobs", body.clone()).await;
        let (got, text) = status_json(resp).await;
        assert_eq!(
            (got, text["error"]["code"].as_str()),
            (status, Some(code)),
            "{body}"
        );
    }
    // Not JSON at all.
    let resp = api
        .client
        .post(api.url("/api/jobs"))
        .header("cookie", &api.cookie)
        .header("content-type", "application/json")
        .body("{nope")
        .send()
        .await
        .unwrap();
    expect_error(resp, 400, "invalid_request").await;
    // The wrong content type.
    let resp = api
        .client
        .post(api.url("/api/jobs"))
        .header("cookie", &api.cookie)
        .header("content-type", "text/plain")
        .body(r#"{"model_id":"org/model"}"#)
        .send()
        .await
        .unwrap();
    expect_error(resp, 415, "unsupported_media_type").await;
    // Nothing was created by all of that.
    let (_, list) = status_json(api.get("/api/jobs").await).await;
    assert!(list["jobs"].as_array().unwrap().is_empty());
}

// ---- jobs for one commit ----

const NEW_COMMIT: &str = "abcdefabcdefabcdefabcdefabcdefabcdefabcd";

/// The old commit has `big.bin` and `old.txt`, the new one a changed `big.bin` and `new.txt`.
fn move_main(api: &Api) {
    let old = [
        file("big.bin", data(3000, 1), true),
        file("old.txt", data(20, 2), false),
    ];
    let new = [
        file("big.bin", data(4000, 5), true),
        file("new.txt", data(30, 6), false),
    ];
    api.net.set_model(MODEL, &old);
    api.net.push_commit(MODEL, NEW_COMMIT, &new);
}

async fn no_jobs(api: &Api) {
    let (_, list) = status_json(api.get("/api/jobs").await).await;
    assert!(list["jobs"].as_array().unwrap().is_empty(), "{list}");
}

#[tokio::test]
async fn a_job_takes_the_commit_that_the_user_saw() {
    let api = ready_api().await;
    let old = [
        file("big.bin", data(3000, 1), true),
        file("old.txt", data(20, 2), false),
    ];
    api.net.set_model(MODEL, &old);
    let page = format!("/api/model?id={MODEL}&revision=main");
    let (_, seen) = status_json(api.get(&page).await).await;
    assert_eq!(seen["commit"], COMMIT);
    // `main` moves while the user looks at the page.
    move_main(&api);
    let before = api.net.info_seen().len();
    let resp = api
        .post(
            "/api/jobs",
            json!({"model_id": MODEL, "revision": "main", "commit": seen["commit"],
                   "files": ["big.bin", "old.txt"]}),
        )
        .await;
    let (status, job) = status_json(resp).await;
    assert_eq!(status, 201, "{job}");
    assert_eq!(api.net.info_seen()[before..], [COMMIT.to_owned()]);
    assert_eq!(job["commit"], COMMIT);
    assert_eq!(job["revision"], "main");
    assert_eq!(job["total_bytes"], 3020);

    api.wait_state(job["id"].as_str().unwrap(), "done").await;
    let dest = Path::new(&api.root()).join(MODEL);
    for f in &old {
        assert!(std::fs::read(dest.join(&f.path)).unwrap() == f.data);
    }
    assert!(!dest.join("new.txt").exists());
}

#[tokio::test]
async fn all_files_means_all_files_of_the_commit() {
    let api = ready_api().await;
    move_main(&api);
    let resp = api
        .post("/api/jobs", json!({"model_id": MODEL, "commit": COMMIT}))
        .await;
    let (status, job) = status_json(resp).await;
    assert_eq!(status, 201, "{job}");
    let paths: Vec<_> = job["files"].as_array().unwrap().iter().collect();
    assert_eq!(paths.len(), 2);
    assert_eq!(paths[0]["path"], "big.bin");
    assert_eq!(paths[0]["size"], 3000);
    assert_eq!(paths[1]["path"], "old.txt");
}

#[tokio::test]
async fn without_a_commit_a_job_takes_the_current_one() {
    for body in [
        json!({"model_id": MODEL}),
        json!({"model_id": MODEL, "revision": "main", "commit": null}),
    ] {
        let api = ready_api().await;
        // The page is cached with the old commit; the job must not use that.
        let page = format!("/api/model?id={MODEL}&revision=main");
        assert_eq!(api.get(&page).await.status(), 200);
        move_main(&api);
        let (status, job) = status_json(api.post("/api/jobs", body).await).await;
        assert_eq!(status, 201, "{job}");
        assert_eq!(job["commit"], NEW_COMMIT);
        assert_eq!(job["total_bytes"], 4030);
        api.wait_state(job["id"].as_str().unwrap(), "done").await;
        let dest = Path::new(&api.root()).join(MODEL);
        assert!(std::fs::read(dest.join("big.bin")).unwrap() == data(4000, 5));
    }
}

#[tokio::test]
async fn a_commit_in_upper_case_is_stored_in_lower_case() {
    let api = ready_api().await;
    move_main(&api);
    let resp = api
        .post(
            "/api/jobs",
            json!({"model_id": MODEL, "revision": "refs/pr/1",
                   "commit": NEW_COMMIT.to_uppercase()}),
        )
        .await;
    let (status, job) = status_json(resp).await;
    assert_eq!(status, 201, "{job}");
    assert_eq!(job["commit"], NEW_COMMIT);
    // A label only: the Hub was never asked for it.
    assert_eq!(job["revision"], "refs/pr/1");
    assert_eq!(api.net.info_seen(), [NEW_COMMIT]);
    api.wait_state(job["id"].as_str().unwrap(), "done").await;
}

#[tokio::test]
async fn commit_errors() {
    let api = ready_api().await;
    move_main(&api);
    for (body, status, code) in [
        // Not 40 hex digits.
        (json!({"commit": ""}), 400, "invalid_request"),
        (json!({"commit": "main"}), 400, "invalid_request"),
        (json!({"commit": "1111111"}), 400, "invalid_request"),
        (json!({"commit": "g".repeat(40)}), 400, "invalid_request"),
        (json!({"commit": "a".repeat(41)}), 400, "invalid_request"),
        (json!({"commit": 7}), 400, "invalid_request"),
        // The label must be valid too.
        (
            json!({"commit": COMMIT, "revision": "a/../b"}),
            400,
            "invalid_request",
        ),
        // Files of the other commit.
        (
            json!({"commit": COMMIT, "files": ["new.txt"]}),
            400,
            "invalid_request",
        ),
        (
            json!({"commit": NEW_COMMIT, "files": ["old.txt"]}),
            400,
            "invalid_request",
        ),
        // Nobody knows this commit.
        (json!({"commit": "0".repeat(40)}), 404, "hf_not_found"),
        // Other fields are still refused.
        (
            json!({"commit": COMMIT, "commit_hash": COMMIT}),
            400,
            "invalid_request",
        ),
    ] {
        let mut body = body;
        body["model_id"] = json!(MODEL);
        let (got, answer) = status_json(api.post("/api/jobs", body.clone()).await).await;
        assert_eq!(
            (got, answer["error"]["code"].as_str()),
            (status, Some(code)),
            "{body}"
        );
    }
    no_jobs(&api).await;
}

#[tokio::test]
async fn a_hub_that_answers_with_another_commit_makes_no_job() {
    let api = ready_api().await;
    move_main(&api);
    api.net.claim_commit(NEW_COMMIT);
    let resp = api
        .post("/api/jobs", json!({"model_id": MODEL, "commit": COMMIT}))
        .await;
    expect_error(resp, 502, "hf_unavailable").await;
    no_jobs(&api).await;
}

#[tokio::test]
async fn unfinished_jobs_block_a_second_one_and_failed_ones_count() {
    let api = ready_api().await;
    api.net.always("big.bin", Reply::Garbage);
    let id = api.create_job(MODEL).await;
    let failed = api.wait_state(&id, "failed").await;
    assert_eq!(failed["error"]["code"], "hash_mismatch");
    // A failed job is unfinished.
    let resp = api.post("/api/jobs", json!({"model_id": MODEL})).await;
    expect_error(resp, 409, "duplicate_job").await;
    // Cancelled it is finished, and the model can be asked for again.
    let (status, _) =
        status_json(api.post(&format!("/api/jobs/{id}/cancel"), json!({})).await).await;
    assert_eq!(status, 200);
    api.net.always("big.bin", Reply::Normal);
    let second = api.create_job(MODEL).await;
    let resp = api.post("/api/jobs", json!({"model_id": MODEL})).await;
    expect_error(resp, 409, "duplicate_job").await;
    api.wait_state(&second, "done").await;
    // Done jobs do not block either.
    api.create_job(MODEL).await;
}

// ---- every action in every state ----

const STATES: [&str; 6] = ["queued", "running", "paused", "done", "failed", "cancelled"];

/// Creates a job in the given state and returns its id.
async fn job_in(api: &Api, state: &str) -> String {
    match state {
        "queued" => {
            // The first job holds the only slot.
            api.net.always("big.bin", Reply::HangAfter(5000));
            let first = api.create_job(MODEL).await;
            api.wait_state(&first, "running").await;
            api.create_job("org/second").await
        }
        "running" | "paused" | "cancelled" => {
            api.net.always("big.bin", Reply::HangAfter(5000));
            let id = api.create_job(MODEL).await;
            api.wait_state(&id, "running").await;
            match state {
                "paused" => {
                    api.post(&format!("/api/jobs/{id}/pause"), json!({})).await;
                }
                "cancelled" => {
                    api.post(&format!("/api/jobs/{id}/cancel"), json!({})).await;
                }
                _ => {}
            }
            api.wait_state(&id, state).await;
            id
        }
        "done" => {
            let id = api.create_job(MODEL).await;
            api.wait_state(&id, "done").await;
            id
        }
        "failed" => {
            api.net.always("big.bin", Reply::Garbage);
            let id = api.create_job(MODEL).await;
            api.wait_state(&id, "failed").await;
            id
        }
        other => panic!("{other}"),
    }
}

/// The state after an action that is allowed, or `None` when it is refused.
fn allowed(action: &str, state: &str) -> Option<&'static str> {
    match (action, state) {
        ("pause", "queued" | "running") => Some("paused"),
        ("resume", "paused") => Some("queued"),
        ("retry", "failed") => Some("queued"),
        ("cancel", "queued" | "running" | "paused" | "failed") => Some("cancelled"),
        _ => None,
    }
}

#[tokio::test]
async fn every_action_in_every_state() {
    for state in STATES {
        for action in ["pause", "resume", "retry", "cancel"] {
            let api = ready_api().await;
            let id = job_in(&api, state).await;
            let before = api.job(&id).await["state"].clone();
            assert_eq!(before, state);
            let resp = api
                .post(&format!("/api/jobs/{id}/{action}"), json!({}))
                .await;
            match allowed(action, state) {
                Some(next) => {
                    let (status, job) = status_json(resp).await;
                    assert_eq!(status, 200, "{action} in {state}: {job}");
                    assert_eq!(keys(&job), BTreeSet::from(JOB_KEYS));
                    assert_eq!(job["id"], id);
                    assert_eq!(job["state"], next, "{action} in {state}");
                    if next == "cancelled" {
                        assert_eq!(api.job(&id).await["state"], "cancelled");
                    }
                }
                None => {
                    let (status, body) = status_json(resp).await;
                    assert_eq!(
                        (status, body["error"]["code"].as_str()),
                        (409, Some("invalid_state")),
                        "{action} in {state}: {body}"
                    );
                    assert_eq!(api.job(&id).await["state"], before, "{action} in {state}");
                }
            }
        }
    }
}

#[tokio::test]
async fn delete_in_every_state() {
    for state in STATES {
        let api = ready_api().await;
        let id = job_in(&api, state).await;
        let resp = api.delete(&format!("/api/jobs/{id}")).await;
        if matches!(state, "done" | "failed" | "cancelled") {
            assert_eq!(resp.status(), 204, "{state}");
            assert_eq!(resp.headers()["cache-control"], "no-store");
            assert!(resp.bytes().await.unwrap().is_empty());
            let resp = api.get(&format!("/api/jobs/{id}")).await;
            expect_error(resp, 404, "not_found").await;
            let (_, list) = status_json(api.get("/api/jobs").await).await;
            assert!(
                list["jobs"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .all(|j| j["id"] != id)
            );
            // And once more.
            let resp = api.delete(&format!("/api/jobs/{id}")).await;
            expect_error(resp, 404, "not_found").await;
        } else {
            expect_error(resp, 409, "invalid_state").await;
            assert_eq!(api.job(&id).await["state"], state);
        }
    }
}

#[tokio::test]
async fn unknown_jobs_are_404() {
    let api = ready_api().await;
    for id in [
        "00000000-0000-0000-0000-000000000000",
        "x",
        "a%2Fb",
        "%ff",
        "....",
    ] {
        for (method, suffix) in [
            (Method::GET, ""),
            (Method::DELETE, ""),
            (Method::POST, "/pause"),
            (Method::POST, "/resume"),
            (Method::POST, "/retry"),
            (Method::POST, "/cancel"),
        ] {
            let path = format!("/api/jobs/{id}{suffix}");
            let resp = api.send(method, &path, None, Some(&api.cookie)).await;
            expect_error(resp, 404, "not_found").await;
        }
    }
}

#[tokio::test]
async fn resume_and_retry_run_again() {
    let api = ready_api().await;
    api.net.script("big.bin", &[Reply::HangAfter(5000)]);
    let id = api.create_job(MODEL).await;
    api.wait_state(&id, "running").await;
    eventually_async("5000 bytes", || async {
        api.job(&id).await["done_bytes"] == 5000
    })
    .await;
    let paused = api.post(&format!("/api/jobs/{id}/pause"), json!({})).await;
    assert_eq!(status_json(paused).await.1["state"], "paused");
    let resumed = api.post(&format!("/api/jobs/{id}/resume"), json!({})).await;
    assert_eq!(status_json(resumed).await.1["state"], "queued");
    api.wait_state(&id, "done").await;

    api.net.always("big.bin", Reply::Garbage);
    let failing = api.create_job("org/second").await;
    api.wait_state(&failing, "failed").await;
    api.net.always("big.bin", Reply::Normal);
    let retried = api
        .post(&format!("/api/jobs/{failing}/retry"), json!({}))
        .await;
    let (status, body) = status_json(retried).await;
    assert_eq!(status, 200);
    assert_eq!(body["state"], "queued");
    assert!(body["error"].is_null());
    api.wait_state(&failing, "done").await;
}

// ---- files on disk ----

#[tokio::test]
async fn cancel_removes_the_partial_files_and_keeps_finished_ones() {
    let api = ready_api().await;
    api.net.set_model(
        MODEL,
        &[
            file("small.bin", data(2000, 5), true),
            file("big.bin", data(100_000, 6), true),
        ],
    );
    api.net.always("big.bin", Reply::HangAfter(5000));
    let id = api.create_job(MODEL).await;
    let root = std::path::PathBuf::from(api.root());
    let temp = root.join(".hgds").join(&id);
    let part = temp.join("big.bin.part");
    eventually("a partial file", || {
        std::fs::metadata(&part).is_ok_and(|m| m.len() > 0)
    })
    .await;
    let small = root.join(MODEL).join("small.bin");
    eventually("the small file is done", || small.exists()).await;

    let resp = api.post(&format!("/api/jobs/{id}/cancel"), json!({})).await;
    assert_eq!(resp.status(), 200);
    eventually("the temporary folder is gone", || !temp.exists()).await;
    assert!(small.exists(), "files that are complete stay");
    assert!(!root.join(MODEL).join("big.bin").exists());
    assert!(root.join(".hgds-root").exists());
}

#[tokio::test]
async fn delete_keeps_model_files_and_removes_a_failed_jobs_temp_folder() {
    let api = ready_api().await;
    let done = api.create_job(MODEL).await;
    api.wait_state(&done, "done").await;
    let model_file = Path::new(&api.root()).join(MODEL).join("big.bin");
    assert!(model_file.exists());
    assert_eq!(api.delete(&format!("/api/jobs/{done}")).await.status(), 204);
    assert!(model_file.exists(), "the model stays");

    api.net.set_model("org/failing", &one_file());
    api.net.always("big.bin", Reply::Garbage);
    let failed = api.create_job("org/failing").await;
    api.wait_state(&failed, "failed").await;
    let temp = Path::new(&api.root()).join(".hgds").join(&failed);
    assert_eq!(
        api.delete(&format!("/api/jobs/{failed}")).await.status(),
        204
    );
    eventually("the temporary folder is gone", || !temp.exists()).await;
}
