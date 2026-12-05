//! `POST /api/storage/move-datasets`: datasets that were downloaded below the download
//! folder move to the dataset folder, with their jobs.

use std::path::Path;
use std::time::{Duration, Instant};

use hgds_server::db::{NewFile, NewJob, RepoKind};
use hgds_server::queue::Event;
use hgds_server::storage::FsOp;
use reqwest::Method;
use serde_json::{Value, json};

use crate::api_app::{Api, eventually_async, expect_error, status_json};
use crate::support::{COMMIT, DATASET, FakeFile, MODEL, Reply, data, file, one_file, tree};

const MOVE: &str = "/api/storage/move-datasets";

fn files() -> Vec<FakeFile> {
    vec![
        file("data/train.parquet", data(3000, 1), true),
        file("README.md", data(100, 2), false),
    ]
}

/// A done job of a dataset with these files.
async fn done_dataset(api: &Api, id: &str, files: &[FakeFile]) -> Value {
    api.net.set_model(&format!("datasets/{id}"), files);
    let body = json!({"kind": "dataset", "model_id": id});
    let (status, job) = status_json(api.post("/api/jobs", body).await).await;
    assert_eq!(status, 201, "{job}");
    api.wait_state(job["id"].as_str().unwrap(), "done").await
}

/// The dataset folder, initialized and set in the settings.
async fn use_datasets_folder(api: &Api) -> String {
    let path = api.dir.path().join("Datasets");
    std::fs::create_dir_all(&path).unwrap();
    std::fs::write(path.join(".hgds-root"), "x").unwrap();
    let path = path.to_str().unwrap().to_owned();
    let resp = api
        .put("/api/settings", json!({"datasets_path": path}))
        .await;
    assert_eq!(resp.status(), 200);
    path
}

async fn move_all(api: &Api) -> Value {
    let (status, body) = status_json(api.post(MOVE, json!({})).await).await;
    assert_eq!(status, 200, "{body}");
    body
}

async fn elsewhere(api: &Api) -> Value {
    let (_, body) = status_json(api.get("/api/settings").await).await;
    body["datasets_elsewhere"].clone()
}

fn assert_files(folder: &str, files: &[FakeFile]) {
    for f in files {
        let got = std::fs::read(Path::new(folder).join(&f.path)).unwrap();
        assert!(got == f.data, "{} differs in {folder}", f.path);
    }
}

/// A queued job, straight in the database. Its only file is refused by the Hub, so it
/// fails when it runs and stays unfinished.
async fn unfinished_job(api: &Api, id: &str, model: &str, (root, destination): (&str, String)) {
    api.state
        .db
        .insert_job(&NewJob {
            id: id.to_owned(),
            kind: RepoKind::Dataset,
            model_id: model.to_owned(),
            revision: "main".to_owned(),
            commit: COMMIT.to_owned(),
            root: root.to_owned(),
            destination,
            files: vec![NewFile {
                path: "missing.bin".to_owned(),
                size: 10,
                blob_id: "f".repeat(40),
                sha256: None,
            }],
        })
        .unwrap();
    api.net.script_hub("missing.bin", &[Reply::Status(404)]);
    api.state.queue.refresh_storage().await.unwrap();
    api.wait_state(id, "failed").await;
}

#[tokio::test]
async fn finished_datasets_move_with_their_jobs() {
    let api = Api::start().await;
    let root = api.ready().await;
    let a = done_dataset(&api, DATASET, &files()).await;
    // A second job for the same folder: one folder, two jobs.
    let again = done_dataset(&api, DATASET, &files()).await;
    let squad = [file("x.bin", data(50, 3), false)];
    let b = done_dataset(&api, "squad", &squad).await;
    let model = api.create_job(MODEL).await;
    api.wait_state(&model, "done").await;
    assert_eq!(elsewhere(&api).await, 0);

    let datasets = use_datasets_folder(&api).await;
    assert_eq!(elsewhere(&api).await, 2);
    let mut events = api.state.queue.subscribe();
    let body = move_all(&api).await;
    assert_eq!(body, json!({"moved": 2, "skipped": 0, "failed": []}));

    assert_files(&format!("{datasets}/{DATASET}"), &files());
    assert_files(&format!("{datasets}/squad"), &squad);
    // The old folders are gone, the model and the temporary folder stay.
    assert!(!Path::new(&root).join("datasets").exists());
    assert!(Path::new(&root).join(MODEL).join("big.bin").is_file());
    let (_, list) = status_json(api.get("/api/jobs").await).await;
    let jobs = list["jobs"].as_array().unwrap();
    for (job, folder) in [
        (&a, format!("{datasets}/{DATASET}")),
        (&again, format!("{datasets}/{DATASET}")),
        (&b, format!("{datasets}/squad")),
    ] {
        let now = jobs.iter().find(|j| j["id"] == job["id"]).unwrap();
        assert_eq!(
            (&now["root"], &now["destination"]),
            (&json!(datasets), &json!(folder))
        );
        assert_eq!(now["state"], "done");
    }
    let model = jobs.iter().find(|j| j["id"] == model).unwrap();
    assert_eq!(model["destination"], format!("{root}/{MODEL}"));

    // Live clients see the new folders.
    let mut seen = Vec::new();
    while let Ok(event) = events.try_recv() {
        if let Event::Job(d) = event {
            seen.push((d.job.row.id.clone(), d.job.row.destination.clone()));
        }
    }
    for job in [&a, &again, &b] {
        let id = job["id"].as_str().unwrap();
        assert!(
            seen.iter()
                .any(|(i, d)| i == id && d.starts_with(&datasets)),
            "{seen:?}"
        );
    }

    assert_eq!(elsewhere(&api).await, 0);
    assert_eq!(
        move_all(&api).await,
        json!({"moved": 0, "skipped": 0, "failed": []})
    );
    // A new job finds the files in the new folder.
    let job = done_dataset(&api, "squad", &squad).await;
    assert_eq!(job["destination"], format!("{datasets}/squad"));
    assert!(
        job["files"]
            .as_array()
            .unwrap()
            .iter()
            .all(|f| f["state"] == "skipped")
    );
}

#[tokio::test]
async fn folders_that_unfinished_jobs_use_are_skipped() {
    let api = Api::start().await;
    let root = api.ready().await;
    done_dataset(&api, DATASET, &files()).await;
    done_dataset(&api, "org/two", &files()).await;
    done_dataset(&api, "org/three", &files()).await;
    let datasets = use_datasets_folder(&api).await;
    // One in the same folder, one in the folder where the other would go.
    let stuck = (root.as_str(), format!("{root}/datasets/{DATASET}"));
    unfinished_job(&api, "stuck", DATASET, stuck).await;
    let there = (datasets.as_str(), format!("{datasets}/org/two"));
    unfinished_job(&api, "there", "org/two", there).await;
    assert_eq!(elsewhere(&api).await, 1);

    let body = move_all(&api).await;
    assert_eq!(body, json!({"moved": 1, "skipped": 2, "failed": []}));
    assert_files(&format!("{datasets}/org/three"), &files());
    assert_files(&format!("{root}/datasets/{DATASET}"), &files());
    assert_files(&format!("{root}/datasets/org/two"), &files());
    assert!(!Path::new(&datasets).join(DATASET).exists());

    // Once it is cancelled, the folder moves with both jobs.
    let resp = api.post("/api/jobs/stuck/cancel", json!({})).await;
    assert_eq!(resp.status(), 200);
    assert_eq!(elsewhere(&api).await, 1);
    let body = move_all(&api).await;
    assert_eq!(body, json!({"moved": 1, "skipped": 1, "failed": []}));
    assert_files(&format!("{datasets}/{DATASET}"), &files());
    let stuck = api.job("stuck").await;
    assert_eq!(
        (&stuck["state"], &stuck["destination"]),
        (&json!("cancelled"), &json!(format!("{datasets}/{DATASET}")))
    );
    // The other one stays where it is.
    assert_files(&format!("{root}/datasets/org/two"), &files());
    assert!(Path::new(&root).join("datasets/org").is_dir());
}

#[tokio::test]
async fn a_folder_moved_before_the_jobs_is_found() {
    let api = Api::start().await;
    let root = api.ready().await;
    let job = done_dataset(&api, DATASET, &files()).await;
    let datasets = use_datasets_folder(&api).await;
    // As after a crash between the move and the database, or a move by hand.
    std::fs::create_dir(Path::new(&datasets).join("org")).unwrap();
    std::fs::rename(
        format!("{root}/datasets/{DATASET}"),
        format!("{datasets}/{DATASET}"),
    )
    .unwrap();
    let body = move_all(&api).await;
    assert_eq!(body, json!({"moved": 1, "skipped": 0, "failed": []}));
    let now = api.job(job["id"].as_str().unwrap()).await;
    assert_eq!(now["destination"], format!("{datasets}/{DATASET}"));
    assert_files(&format!("{datasets}/{DATASET}"), &files());
}

#[tokio::test]
async fn an_existing_folder_is_never_replaced() {
    let api = Api::start().await;
    let root = api.ready().await;
    let job = done_dataset(&api, DATASET, &files()).await;
    let id = job["id"].as_str().unwrap();
    let datasets = use_datasets_folder(&api).await;
    let target = Path::new(&datasets).join(DATASET);
    std::fs::create_dir_all(&target).unwrap();
    std::fs::write(target.join("mine.txt"), "mine").unwrap();
    let source = format!("{root}/datasets/{DATASET}");

    for _ in 0..2 {
        let body = move_all(&api).await;
        assert_eq!((&body["moved"], &body["skipped"]), (&json!(0), &json!(0)));
        let failed = body["failed"].as_array().unwrap();
        assert_eq!(failed.len(), 1, "{body}");
        assert_eq!(failed[0]["model_id"], DATASET);
        let message = failed[0]["message"].as_str().unwrap();
        assert!(message.contains("already exists"), "{message}");
        assert_files(&source, &files());
        assert_eq!(api.job(id).await["destination"], source);
        // An empty folder is not replaced either.
        let _ = std::fs::remove_file(target.join("mine.txt"));
    }
    assert!(tree(&target).is_empty());
    std::fs::remove_dir(&target).unwrap();
    assert_eq!(move_all(&api).await["moved"], 1);
    assert_files(&format!("{datasets}/{DATASET}"), &files());
}

/// A job that never placed a file (a cancelled one, usually) has no folder: only the
/// job changes, so that it is not counted again and again.
#[tokio::test]
async fn a_dataset_without_a_folder_only_changes_its_jobs() {
    let api = Api::start().await;
    let root = api.ready().await;
    let job = done_dataset(&api, DATASET, &files()).await;
    let datasets = use_datasets_folder(&api).await;
    std::fs::remove_dir_all(format!("{root}/datasets/{DATASET}")).unwrap();
    assert_eq!(elsewhere(&api).await, 1);
    let body = move_all(&api).await;
    assert_eq!(body, json!({"moved": 1, "skipped": 0, "failed": []}));
    let now = api.job(job["id"].as_str().unwrap()).await;
    assert_eq!(
        (&now["root"], &now["destination"]),
        (&json!(datasets), &json!(format!("{datasets}/{DATASET}")))
    );
    // Nothing was made for it.
    assert!(tree(Path::new(&datasets)) == [".hgds-root"]);
    assert_eq!(elsewhere(&api).await, 0);
}

#[tokio::test]
async fn other_file_systems_fail_with_a_clear_message() {
    let api = Api::start().await;
    let root = api.ready().await;
    done_dataset(&api, DATASET, &files()).await;
    let datasets = use_datasets_folder(&api).await;
    const EXDEV: i32 = 18;
    const EACCES: i32 = 13;
    let message = "The folders are on different file systems. Move it by hand.";
    for (errno, expected) in [(EXDEV, Some(message)), (EACCES, None)] {
        api.faults.fail(FsOp::Rename, errno);
        let body = move_all(&api).await;
        let failed = body["failed"].as_array().unwrap();
        assert_eq!((failed.len(), &body["moved"]), (1, &json!(0)), "{body}");
        assert_eq!(failed[0]["model_id"], DATASET);
        if let Some(expected) = expected {
            assert_eq!(failed[0]["message"], expected);
        }
        // The folder it made for the owner went away again.
        assert!(tree(Path::new(&datasets)) == [".hgds-root"], "{errno}");
        assert_files(&format!("{root}/datasets/{DATASET}"), &files());
        api.faults.heal();
    }
    assert_eq!(move_all(&api).await["moved"], 1);
}

#[tokio::test]
async fn a_storage_that_hangs_fails_in_time_and_moves_nothing() {
    let api = Api::start().await;
    let root = api.ready().await;
    done_dataset(&api, DATASET, &files()).await;
    done_dataset(&api, "squad", &one_file()).await;
    let datasets = use_datasets_folder(&api).await;
    api.faults.hang(FsOp::Rename);
    let start = Instant::now();
    let body = move_all(&api).await;
    // The first waits for the probe timeout (400 ms in tests), the second fails at once.
    assert!(start.elapsed() < Duration::from_secs(5));
    let message = "The storage does not answer.";
    assert_eq!(
        body,
        json!({"moved": 0, "skipped": 0, "failed": [
            {"model_id": DATASET, "message": message},
            {"model_id": "squad", "message": message},
        ]})
    );
    api.faults.release();
    // The call that hung does not move anything when it ends: nobody waits for it.
    eventually_async("the hung call ends", || async { api.faults.waiting() == 0 }).await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(tree(Path::new(&datasets)) == [".hgds-root"]);
    assert_files(&format!("{root}/datasets/{DATASET}"), &files());
    assert_eq!(move_all(&api).await["moved"], 2);
}

#[tokio::test]
async fn one_move_at_a_time_and_only_with_a_dataset_folder() {
    let api = Api::start().await;
    api.ready().await;
    expect_error(api.post(MOVE, json!({})).await, 409, "not_initialized").await;
    let datasets = use_datasets_folder(&api).await;
    let resp = api.send(Method::POST, MOVE, Some(json!({})), None).await;
    expect_error(resp, 401, "unauthorized").await;
    let resp = api
        .client
        .post(api.url(MOVE))
        .header("cookie", &api.cookie)
        .send()
        .await
        .unwrap();
    expect_error(resp, 415, "unsupported_media_type").await;

    // While one runs, a second one and a change of the folders wait for it to end.
    let turn = api.state.queue.folder_turn().unwrap();
    expect_error(api.post(MOVE, json!({})).await, 409, "invalid_state").await;
    for body in [
        json!({"datasets_path": ""}),
        json!({"download_path": api.root()}),
    ] {
        expect_error(api.put("/api/settings", body).await, 409, "invalid_state").await;
    }
    let resp = api.put("/api/settings", json!({"parallel_files": 2})).await;
    assert_eq!(resp.status(), 200);
    drop(turn);
    assert_eq!(
        move_all(&api).await,
        json!({"moved": 0, "skipped": 0, "failed": []})
    );

    // A dataset folder without its marker.
    std::fs::remove_file(Path::new(&datasets).join(".hgds-root")).unwrap();
    expect_error(api.post(MOVE, json!({})).await, 409, "not_initialized").await;
}

#[tokio::test]
async fn a_folder_made_during_the_move_is_not_replaced() {
    let api = Api::start().await;
    let root = api.ready().await;
    done_dataset(&api, DATASET, &files()).await;
    let datasets = use_datasets_folder(&api).await;
    // The move stops just before its rename, after it looked for the folder.
    api.faults.hang(FsOp::Rename);
    let request = api
        .client
        .post(api.url(MOVE))
        .header("cookie", &api.cookie)
        .json(&json!({}));
    let moving = tokio::spawn(request.send());
    eventually_async("the move waits", || async { api.faults.waiting() == 1 }).await;
    let target = Path::new(&datasets).join(DATASET);
    std::fs::create_dir_all(&target).unwrap();
    api.faults.release();
    let (status, body) = status_json(moving.await.unwrap().unwrap()).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["moved"], 0, "{body}");
    let message = body["failed"][0]["message"].as_str().unwrap();
    assert!(message.contains("already exists"), "{message}");
    assert!(tree(&target).is_empty());
    assert_files(&format!("{root}/datasets/{DATASET}"), &files());
}

#[tokio::test]
async fn a_new_job_waits_while_a_folder_moves() {
    let api = Api::start().await;
    api.ready().await;
    done_dataset(&api, DATASET, &files()).await;
    let datasets = use_datasets_folder(&api).await;
    api.net.set_model("datasets/org/new", &files());
    // The move stops between its check and the update of the jobs.
    api.faults.hang(FsOp::Rename);
    let moving = tokio::spawn(
        api.client
            .post(api.url(MOVE))
            .header("cookie", &api.cookie)
            .json(&json!({}))
            .send(),
    );
    eventually_async("the move waits", || async { api.faults.waiting() == 1 }).await;
    let body = json!({"kind": "dataset", "model_id": "org/new"});
    let request = api
        .client
        .post(api.url("/api/jobs"))
        .header("cookie", &api.cookie)
        .json(&body);
    let creating = tokio::spawn(request.send());
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(!creating.is_finished(), "a job was saved during the move");
    api.faults.release();
    let (status, body) = status_json(moving.await.unwrap().unwrap()).await;
    assert_eq!((status, &body["moved"]), (200, &json!(1)), "{body}");
    let (status, job) = status_json(creating.await.unwrap().unwrap()).await;
    assert_eq!(status, 201, "{job}");
    assert_eq!(job["destination"], format!("{datasets}/org/new"));
}

/// Without the flag that refuses to replace a folder (NFS), the move looks first.
#[tokio::test]
async fn without_the_no_replace_flag_the_move_looks_first() {
    const EINVAL: i32 = 22;
    let api = Api::start().await;
    let root = api.ready().await;
    done_dataset(&api, DATASET, &files()).await;
    done_dataset(&api, "org/two", &files()).await;
    let datasets = use_datasets_folder(&api).await;
    api.faults.fail(FsOp::NoReplace, EINVAL);
    // A folder that appears while the move waits is still found.
    api.faults.hang(FsOp::Rename);
    let moving = tokio::spawn(
        api.client
            .post(api.url(MOVE))
            .header("cookie", &api.cookie)
            .json(&json!({}))
            .send(),
    );
    eventually_async("the move waits", || async { api.faults.waiting() == 1 }).await;
    let target = Path::new(&datasets).join(DATASET);
    std::fs::create_dir_all(&target).unwrap();
    api.faults.release();
    let (status, body) = status_json(moving.await.unwrap().unwrap()).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["moved"], 1, "{body}");
    let failed = body["failed"].as_array().unwrap();
    assert_eq!(
        (failed.len(), &failed[0]["model_id"]),
        (1, &json!(DATASET)),
        "{body}"
    );
    assert!(
        failed[0]["message"]
            .as_str()
            .unwrap()
            .contains("already exists")
    );
    assert!(tree(&target).is_empty());
    assert_files(&format!("{root}/datasets/{DATASET}"), &files());
    // The other one moved without the flag.
    assert_files(&format!("{datasets}/org/two"), &files());
    assert!(api.faults.count(FsOp::NoReplace) >= 2);
}

#[tokio::test]
async fn a_dataset_folder_inside_the_folder_to_move_is_refused() {
    let api = Api::start().await;
    let root = api.ready().await;
    done_dataset(&api, DATASET, &files()).await;
    // The download folder changes, so that a folder below the old one is allowed.
    let other = api.dir.path().join("other");
    std::fs::create_dir(&other).unwrap();
    std::fs::write(other.join(".hgds-root"), "x").unwrap();
    let resp = api
        .put("/api/settings", json!({"download_path": other}))
        .await;
    assert_eq!(resp.status(), 200);
    let source = format!("{root}/datasets/{DATASET}");
    let inner = Path::new(&source).join("inner");
    std::fs::create_dir(&inner).unwrap();
    std::fs::write(inner.join(".hgds-root"), "x").unwrap();
    let resp = api
        .put("/api/settings", json!({"datasets_path": inner}))
        .await;
    assert_eq!(resp.status(), 200);
    let body = move_all(&api).await;
    let failed = body["failed"].as_array().unwrap();
    assert_eq!((failed.len(), &body["moved"]), (1, &json!(0)), "{body}");
    assert!(
        failed[0]["message"].as_str().unwrap().contains("inside"),
        "{body}"
    );
    assert_files(&source, &files());
    assert!(tree(&inner) == [".hgds-root"]);
}
