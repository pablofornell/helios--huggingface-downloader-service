//! The settings and storage routes.

use std::collections::BTreeSet;
use std::path::Path;

use reqwest::Method;
use serde_json::{Value, json};

use crate::api_app::{Api, Options, eventually_async, expect_error, status_json};
use crate::support::MODEL;

fn keys(v: &Value) -> BTreeSet<&str> {
    v.as_object().unwrap().keys().map(String::as_str).collect()
}

async fn settings(api: &Api) -> Value {
    let (status, body) = status_json(api.get("/api/settings").await).await;
    assert_eq!(status, 200, "{body}");
    body
}

#[tokio::test]
async fn settings_and_storage_need_a_session() {
    let api = Api::start().await;
    for (method, path) in [
        (Method::GET, "/api/settings"),
        (Method::PUT, "/api/settings"),
        (Method::GET, "/api/storage"),
        (Method::POST, "/api/storage/test"),
        (Method::POST, "/api/storage/initialize"),
        (Method::GET, "/api/events"),
    ] {
        let resp = api
            .send(method, path, Some(json!({"path": api.root()})), None)
            .await;
        expect_error(resp, 401, "unauthorized").await;
    }
    // Nothing happened.
    assert!(settings(&api).await["download_path"].is_null());
}

#[tokio::test]
async fn read_the_settings() {
    let api = Api::start().await;
    let body = settings(&api).await;
    assert_eq!(
        keys(&body),
        BTreeSet::from([
            "allowed_roots",
            "datasets_elsewhere",
            "datasets_path",
            "download_path",
            "hf_token_set",
            "hf_token_source",
            "hf_user",
            "parallel_files",
            "version"
        ])
    );
    assert_eq!(body["download_path"], Value::Null);
    assert_eq!(body["datasets_path"], Value::Null);
    assert_eq!(body["datasets_elsewhere"], 0);
    assert_eq!(body["parallel_files"], 3);
    assert_eq!(body["hf_token_set"], true);
    assert_eq!(body["hf_token_source"], "env");
    assert_eq!(body["hf_user"], Value::Null);
    assert_eq!(
        body["allowed_roots"],
        json!([api.dir.path().to_str().unwrap()])
    );
    assert_eq!(body["version"], env!("CARGO_PKG_VERSION"));
    // The token itself is never shown.
    assert!(!body.to_string().contains("hf_api_token"));

    let api = Api::start_with(Options {
        no_token: true,
        ..Options::default()
    })
    .await;
    let body = settings(&api).await;
    assert_eq!(body["hf_token_set"], false);
    assert_eq!(body["hf_token_source"], Value::Null);
}

#[tokio::test]
async fn change_the_settings() {
    let api = Api::start().await;
    let root = api.ready().await;
    let body = settings(&api).await;
    assert_eq!(body["download_path"], root);

    // Both fields are optional.
    let (status, body) =
        status_json(api.put("/api/settings", json!({"parallel_files": 8})).await).await;
    assert_eq!(
        (status, &body["parallel_files"], &body["download_path"]),
        (200, &json!(8), &json!(root))
    );
    let (status, body) =
        status_json(api.put("/api/settings", json!({"parallel_files": 1})).await).await;
    assert_eq!((status, &body["parallel_files"]), (200, &json!(1)));
    let (status, body) = status_json(api.put("/api/settings", json!({})).await).await;
    assert_eq!(
        (status, &body["parallel_files"], &body["download_path"]),
        (200, &json!(1), &json!(root))
    );
    assert_eq!(settings(&api).await, body);

    // The saved path is the normalized one.
    let messy = format!("{root}/./");
    let (status, body) = status_json(
        api.put("/api/settings", json!({"download_path": messy}))
            .await,
    )
    .await;
    assert_eq!((status, &body["download_path"]), (200, &json!(root)));
}

#[tokio::test]
async fn a_new_path_is_active_at_once() {
    let api = Api::start().await;
    let (_, storage) = status_json(api.get("/api/storage").await).await;
    assert_eq!(storage["state"], "not_configured");
    assert_eq!(storage["path"], Value::Null);
    assert_eq!(storage["reserve_bytes"], 0);
    let root = api.ready().await;
    let (status, storage) = status_json(api.get("/api/storage").await).await;
    assert_eq!(status, 200);
    assert_eq!(
        keys(&storage),
        BTreeSet::from([
            "free_bytes",
            "message",
            "path",
            "reserve_bytes",
            "state",
            "total_bytes"
        ])
    );
    assert_eq!(storage["state"], "ok");
    assert_eq!(storage["path"], root);
    assert!(storage["free_bytes"].as_u64().unwrap() > 0);
    assert!(storage["total_bytes"].as_u64().unwrap() > 0);
    // Jobs use the new path.
    let id = api.create_job(MODEL).await;
    let job = api.job(&id).await;
    assert_eq!(job["root"], root);
}

#[tokio::test]
async fn bad_settings_change_nothing() {
    let api = Api::start().await;
    let root = api.ready().await;
    let before = settings(&api).await;
    assert_eq!(before["parallel_files"], 3);

    // A second folder that is not initialized, and one that is.
    let other = api.dir.path().join("other");
    std::fs::create_dir(&other).unwrap();
    let outside = tempfile::tempdir().unwrap();

    let cases = [
        // A bad number next to a good path.
        (
            json!({"download_path": other, "parallel_files": 0}),
            400,
            "invalid_request",
        ),
        (
            json!({"download_path": other, "parallel_files": 9}),
            400,
            "invalid_request",
        ),
        (
            json!({"download_path": other, "parallel_files": -1}),
            400,
            "invalid_request",
        ),
        (
            json!({"download_path": other, "parallel_files": 4294967299u64}),
            400,
            "invalid_request",
        ),
        (
            json!({"download_path": other, "parallel_files": 2.5}),
            400,
            "invalid_request",
        ),
        (
            json!({"download_path": other, "parallel_files": "2"}),
            400,
            "invalid_request",
        ),
        // A bad path next to a good number.
        (
            json!({"download_path": "relative/dir", "parallel_files": 5}),
            400,
            "invalid_path",
        ),
        (
            json!({"download_path": "", "parallel_files": 5}),
            400,
            "invalid_path",
        ),
        (
            json!({"download_path": format!("{root}/../models"), "parallel_files": 5}),
            400,
            "invalid_path",
        ),
        (
            json!({"download_path": outside.path(), "parallel_files": 5}),
            400,
            "path_not_allowed",
        ),
        (
            json!({"download_path": "/", "parallel_files": 5}),
            400,
            "path_not_allowed",
        ),
        (
            json!({"download_path": other, "parallel_files": 5}),
            409,
            "not_initialized",
        ),
        (
            json!({"download_path": api.dir.path().join("missing"), "parallel_files": 5}),
            503,
            "storage_unavailable",
        ),
        // Wrong shapes.
        (json!({"download_path": 5}), 400, "invalid_request"),
        (
            json!({"parallel_files": 5, "unknown": true}),
            400,
            "invalid_request",
        ),
        (json!([1]), 400, "invalid_request"),
    ];
    for (body, status, code) in cases {
        let resp = api.put("/api/settings", body.clone()).await;
        let (got, text) = status_json(resp).await;
        assert_eq!(
            (got, text["error"]["code"].as_str()),
            (status, Some(code)),
            "{body}: {text}"
        );
        assert_eq!(settings(&api).await, before, "{body} changed something");
    }
    // The wrong content type.
    let resp = api
        .client
        .put(api.url("/api/settings"))
        .header("cookie", &api.cookie)
        .header("content-type", "text/plain")
        .body("{}")
        .send()
        .await
        .unwrap();
    expect_error(resp, 415, "unsupported_media_type").await;
    assert_eq!(settings(&api).await, before);
}

#[tokio::test]
async fn parallel_files_limit_is_eight() {
    assert_eq!(hgds_server::queue::MAX_PARALLEL_FILES, 8);
}

#[tokio::test]
async fn test_a_storage_folder() {
    let api = Api::start().await;
    let folder = api.dir.path().join("probe");
    std::fs::create_dir(&folder).unwrap();
    let path = folder.to_str().unwrap();

    let resp = api.post("/api/storage/test", json!({"path": path})).await;
    assert_eq!(resp.headers()["cache-control"], "no-store");
    let (status, body) = status_json(resp).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(
        keys(&body),
        BTreeSet::from([
            "exists",
            "filesystem",
            "free_bytes",
            "initialized",
            "is_network",
            "message",
            "path",
            "total_bytes",
            "writable"
        ])
    );
    assert_eq!(body["path"], path);
    assert_eq!(
        (&body["exists"], &body["writable"], &body["initialized"]),
        (&json!(true), &json!(true), &json!(false))
    );
    assert_eq!(body["message"], Value::Null);
    assert!(body["free_bytes"].as_u64().is_some());
    // A test writes nothing that stays.
    assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 0);

    // A folder that is not there is an answer, not an error.
    let missing = api.dir.path().join("missing");
    let (status, body) = status_json(
        api.post("/api/storage/test", json!({"path": missing}))
            .await,
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(
        (&body["exists"], &body["writable"]),
        (&json!(false), &json!(false))
    );
    assert!(body["message"].is_string());
    assert!(!missing.exists());
}

#[tokio::test]
async fn test_and_initialize_errors() {
    let api = Api::start().await;
    let outside = tempfile::tempdir().unwrap();
    for route in ["/api/storage/test", "/api/storage/initialize"] {
        for (body, status, code) in [
            (json!({"path": "relative"}), 400, "invalid_path"),
            (json!({"path": ""}), 400, "invalid_path"),
            (json!({"path": "/mnt/../etc"}), 400, "invalid_path"),
            (json!({"path": outside.path()}), 400, "path_not_allowed"),
            (json!({"path": "/etc"}), 400, "path_not_allowed"),
            (json!({}), 400, "invalid_request"),
            (json!({"path": 3}), 400, "invalid_request"),
            (
                json!({"path": api.root(), "extra": 1}),
                400,
                "invalid_request",
            ),
        ] {
            let resp = api.post(route, body.clone()).await;
            let (got, text) = status_json(resp).await;
            assert_eq!(
                (got, text["error"]["code"].as_str()),
                (status, Some(code)),
                "{route} {body}: {text}"
            );
        }
    }
    // Initializing never creates the folder.
    let missing = api.dir.path().join("missing");
    let resp = api
        .post("/api/storage/initialize", json!({"path": missing}))
        .await;
    let (status, body) = status_json(resp).await;
    assert!(status == 503 || status == 400, "{status} {body}");
    assert!(!missing.exists());
}

#[tokio::test]
async fn initialize_makes_the_folder_usable() {
    let api = Api::start().await;
    let folder = api.dir.path().join("models");
    std::fs::create_dir(&folder).unwrap();
    let path = folder.to_str().unwrap();

    // Not initialized: the settings refuse it.
    let resp = api
        .put("/api/settings", json!({"download_path": path}))
        .await;
    expect_error(resp, 409, "not_initialized").await;

    let resp = api
        .post("/api/storage/initialize", json!({"path": path}))
        .await;
    assert_eq!(resp.headers()["cache-control"], "no-store");
    let (status, body) = status_json(resp).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(
        (&body["initialized"], &body["writable"], &body["exists"]),
        (&json!(true), &json!(true), &json!(true))
    );
    assert!(Path::new(path).join(".hgds-root").is_file());
    // Again is fine.
    let (status, body) = status_json(
        api.post("/api/storage/initialize", json!({"path": path}))
            .await,
    )
    .await;
    assert_eq!((status, &body["initialized"]), (200, &json!(true)));

    let (status, _) = status_json(
        api.put("/api/settings", json!({"download_path": path}))
            .await,
    )
    .await;
    assert_eq!(status, 200);
    let (_, storage) = status_json(api.get("/api/storage").await).await;
    assert_eq!(storage["state"], "ok");
}

#[tokio::test]
async fn initializing_the_configured_folder_refreshes_the_storage_state() {
    let api = Api::start().await;
    let root = api.ready().await;
    // The marker goes away: the monitor notices.
    std::fs::remove_file(Path::new(&root).join(".hgds-root")).unwrap();
    eventually_async("the storage is not initialized", || async {
        let (_, s) = status_json(api.get("/api/storage").await).await;
        s["state"] == "not_initialized"
    })
    .await;
    let (_, s) = status_json(api.get("/api/storage").await).await;
    assert!(s["message"].is_string());
    // Initializing it again must show "ok" in the very next answer.
    let resp = api
        .post("/api/storage/initialize", json!({"path": root}))
        .await;
    assert_eq!(resp.status(), 200);
    let (_, s) = status_json(api.get("/api/storage").await).await;
    assert_eq!(s["state"], "ok");
}

#[tokio::test]
async fn a_storage_that_does_not_answer_is_503_and_changes_nothing() {
    use hgds_server::storage::FsOp;
    let api = Api::start().await;
    let root = api.ready().await;
    let before = settings(&api).await;
    let folder = api.dir.path().join("other");
    std::fs::create_dir(&folder).unwrap();
    std::fs::write(folder.join(".hgds-root"), "x").unwrap();

    api.faults.hang(FsOp::OpenRoot);
    let start = std::time::Instant::now();
    let resp = api
        .put(
            "/api/settings",
            json!({"download_path": folder, "parallel_files": 5}),
        )
        .await;
    expect_error(resp, 503, "storage_unavailable").await;
    for route in ["/api/storage/test", "/api/storage/initialize"] {
        let resp = api.post(route, json!({"path": root})).await;
        expect_error(resp, 503, "storage_unavailable").await;
    }
    // Each call gave up after the probe timeout (400 ms in tests).
    assert!(start.elapsed() < std::time::Duration::from_secs(5));
    api.faults.release();
    assert_eq!(settings(&api).await, before);
}

/// An initialized folder below the allowed root.
fn folder(api: &Api, name: &str) -> String {
    let path = api.dir.path().join(name);
    std::fs::create_dir_all(&path).unwrap();
    std::fs::write(path.join(".hgds-root"), "x").unwrap();
    path.to_str().unwrap().trim_end_matches('/').to_owned()
}

#[tokio::test]
async fn the_dataset_folder_is_set_checked_and_cleared() {
    let api = Api::start().await;
    let root = api.ready().await;
    let datasets = folder(&api, "Datasets");

    // Saved normalized, next to the other settings.
    let body = json!({"datasets_path": format!("{datasets}/./"), "parallel_files": 2});
    let (status, body) = status_json(api.put("/api/settings", body).await).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(
        (
            &body["datasets_path"],
            &body["download_path"],
            &body["parallel_files"]
        ),
        (&json!(datasets), &json!(root), &json!(2))
    );
    assert_eq!(body["datasets_elsewhere"], 0);
    assert_eq!(settings(&api).await, body);
    // Absent keeps it.
    let (_, body) = status_json(api.put("/api/settings", json!({"parallel_files": 3})).await).await;
    assert_eq!(body["datasets_path"], datasets);

    // The same checks as the download folder.
    let uninitialized = api.dir.path().join("plain");
    std::fs::create_dir(&uninitialized).unwrap();
    let outside = tempfile::tempdir().unwrap();
    for (path, status, code) in [
        (json!("relative"), 400, "invalid_path"),
        (json!("/a/../b"), 400, "invalid_path"),
        (json!(uninitialized), 409, "not_initialized"),
        (json!(outside.path()), 400, "path_not_allowed"),
        (json!(42), 400, "invalid_request"),
    ] {
        let resp = api
            .put("/api/settings", json!({"datasets_path": path}))
            .await;
        expect_error(resp, status, code).await;
    }

    // Empty removes it: datasets go below the download folder again.
    let (status, body) =
        status_json(api.put("/api/settings", json!({"datasets_path": ""})).await).await;
    assert_eq!((status, &body["datasets_path"]), (200, &Value::Null));
    assert_eq!(body["download_path"], root);
    // Also when there is none.
    let (status, _) =
        status_json(api.put("/api/settings", json!({"datasets_path": ""})).await).await;
    assert_eq!(status, 200);
}

#[tokio::test]
async fn the_dataset_folder_and_the_download_folder_stay_apart() {
    let api = Api::start().await;
    let root = api.ready().await;
    let inside = folder(&api, "models/sub");
    let parent = folder(&api, "");
    let datasets = folder(&api, "Datasets");
    let below_datasets = folder(&api, "Datasets/inner");
    let other = folder(&api, "other");
    let before = settings(&api).await;

    // Against the saved download folder.
    for path in [&root, &inside, &parent, &format!("{root}/")] {
        let resp = api
            .put("/api/settings", json!({"datasets_path": path}))
            .await;
        expect_error(resp, 400, "invalid_request").await;
    }
    // Both in one request, also with a good number: nothing is saved.
    for body in [
        json!({"download_path": other, "datasets_path": other, "parallel_files": 5}),
        json!({"download_path": datasets, "datasets_path": below_datasets}),
        json!({"download_path": below_datasets, "datasets_path": datasets}),
    ] {
        expect_error(api.put("/api/settings", body).await, 400, "invalid_request").await;
    }
    assert_eq!(settings(&api).await, before);

    // Against the saved dataset folder.
    let resp = api
        .put("/api/settings", json!({"datasets_path": datasets}))
        .await;
    assert_eq!(resp.status(), 200);
    let saved = settings(&api).await;
    for path in [&datasets, &below_datasets, &parent] {
        let resp = api
            .put("/api/settings", json!({"download_path": path}))
            .await;
        expect_error(resp, 400, "invalid_request").await;
    }
    assert_eq!(settings(&api).await, saved);
    // A name that only starts the same is another folder.
    let similar = folder(&api, "Datasets2");
    let resp = api
        .put("/api/settings", json!({"download_path": similar}))
        .await;
    assert_eq!(resp.status(), 200);
    // Both change at once, to folders that are apart.
    let body = json!({"download_path": below_datasets, "datasets_path": other});
    let (status, body) = status_json(api.put("/api/settings", body).await).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(
        (&body["download_path"], &body["datasets_path"]),
        (&json!(below_datasets), &json!(other))
    );
    // Clearing it lifts the rule: datasets go below the download folder again.
    let body = json!({"download_path": parent, "datasets_path": ""});
    let (status, body) = status_json(api.put("/api/settings", body).await).await;
    assert_eq!((status, &body["download_path"]), (200, &json!(parent)));
}

#[tokio::test]
async fn a_link_is_no_way_around_the_folders_rule() {
    use std::os::unix::fs::symlink;
    let api = Api::start().await;
    let root = api.ready().await;
    let inside = folder(&api, "models/sub");
    let alias = api.dir.path().join("alias");
    symlink(&root, &alias).unwrap();
    let alias_inside = api.dir.path().join("alias-inside");
    symlink(&inside, &alias_inside).unwrap();
    for path in [&alias, &alias_inside] {
        let resp = api
            .put("/api/settings", json!({"datasets_path": path}))
            .await;
        expect_error(resp, 400, "invalid_request").await;
    }
    // The other way round: a download folder whose link leads into the dataset folder.
    let datasets = folder(&api, "Datasets");
    let below = folder(&api, "Datasets/inner");
    let resp = api
        .put("/api/settings", json!({"datasets_path": datasets}))
        .await;
    assert_eq!(resp.status(), 200);
    let link = api.dir.path().join("link");
    symlink(&below, &link).unwrap();
    let resp = api
        .put("/api/settings", json!({"download_path": link}))
        .await;
    expect_error(resp, 400, "invalid_request").await;
    assert_eq!(settings(&api).await["download_path"], root);
}

#[tokio::test]
async fn a_folder_with_models_cannot_be_the_dataset_folder() {
    let api = Api::start().await;
    let root = api.ready().await;
    let id = api.create_job(MODEL).await;
    api.wait_state(&id, "done").await;
    let other = folder(&api, "other");
    let resp = api
        .put("/api/settings", json!({"download_path": other}))
        .await;
    assert_eq!(resp.status(), 200);
    let alias = api.dir.path().join("alias");
    std::os::unix::fs::symlink(&root, &alias).unwrap();
    for path in [json!(root), json!(alias)] {
        let resp = api
            .put("/api/settings", json!({"datasets_path": path}))
            .await;
        expect_error(resp, 400, "invalid_request").await;
    }
    assert_eq!(settings(&api).await["datasets_path"], Value::Null);
    let datasets = folder(&api, "Datasets");
    let resp = api
        .put("/api/settings", json!({"datasets_path": datasets}))
        .await;
    assert_eq!(resp.status(), 200);
}

#[tokio::test]
async fn a_dataset_folder_with_datasets_cannot_be_the_download_folder() {
    let api = Api::start().await;
    let root = api.ready().await;
    let datasets = folder(&api, "Datasets");
    let resp = api
        .put("/api/settings", json!({"datasets_path": datasets}))
        .await;
    assert_eq!(resp.status(), 200);
    api.net
        .set_model(&format!("datasets/{MODEL}"), &crate::support::one_file());
    let body = json!({"kind": "dataset", "model_id": MODEL});
    let (status, job) = status_json(api.post("/api/jobs", body).await).await;
    assert_eq!(status, 201, "{job}");
    api.wait_state(job["id"].as_str().unwrap(), "done").await;

    let resp = api.put("/api/settings", json!({"datasets_path": ""})).await;
    assert_eq!(resp.status(), 200);
    let resp = api
        .put("/api/settings", json!({"download_path": datasets}))
        .await;
    expect_error(resp, 400, "invalid_request").await;
    assert_eq!(settings(&api).await["download_path"], root);
    // Datasets below `datasets` of a download folder do not count.
    let (_, old) = status_json(
        api.post("/api/jobs", json!({"kind": "dataset", "model_id": MODEL}))
            .await,
    )
    .await;
    api.wait_state(old["id"].as_str().unwrap(), "done").await;
    let other = folder(&api, "other");
    for path in [&other, &root] {
        let resp = api
            .put("/api/settings", json!({"download_path": path}))
            .await;
        assert_eq!(resp.status(), 200);
    }
}
