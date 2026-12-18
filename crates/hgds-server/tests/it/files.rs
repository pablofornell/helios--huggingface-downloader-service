//! The files of finished jobs: deletion with the job, download links, and the space.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use hgds_server::storage::FsOp;
use reqwest::{Method, Response};
use serde_json::{Value, json};

use crate::api_app::{Api, eventually_async, expect_error, status_json};
use crate::support::{FakeFile, MODEL, Reply, data, eventually, file, one_file};

async fn ready_api() -> Api {
    let api = Api::start().await;
    api.ready().await;
    api
}

fn files() -> Vec<FakeFile> {
    vec![
        file("README.md", data(700, 1), false),
        file("empty.txt", Vec::new(), false),
        file("onnx/deep/model.onnx", data(5000, 2), true),
        file("weights.bin", data(300_000, 3), true),
    ]
}

async fn create(api: &Api, body: Value) -> String {
    let (status, job) = status_json(api.post("/api/jobs", body).await).await;
    assert_eq!(status, 201, "{job}");
    job["id"].as_str().unwrap().to_owned()
}

async fn done(api: &Api, body: Value) -> String {
    let id = create(api, body).await;
    api.wait_state(&id, "done").await;
    id
}

async fn done_model(api: &Api, files: &[FakeFile]) -> String {
    api.net.set_model(MODEL, files);
    done(api, json!({"model_id": MODEL})).await
}

fn folder(api: &Api) -> PathBuf {
    Path::new(&api.root()).join(MODEL)
}

async fn delete_files(api: &Api, id: &str) -> Response {
    api.delete(&format!("/api/jobs/{id}?files=true")).await
}

async fn link(api: &Api, id: &str) -> Value {
    let resp = api.post(&format!("/api/jobs/{id}/link"), json!({})).await;
    let (status, body) = status_json(resp).await;
    assert_eq!(status, 200, "{body}");
    body
}

/// Like another program: no cookie.
async fn fetch(api: &Api, link: &Value, range: Option<&str>) -> Response {
    let mut req = api.client.get(api.url(link["path"].as_str().unwrap()));
    if let Some(range) = range {
        req = req.header("range", range);
    }
    req.send().await.unwrap()
}

// ---- deletion ----

#[tokio::test]
async fn deletes_the_files_and_the_empty_folders() {
    let api = ready_api().await;
    let id = done_model(&api, &files()).await;
    assert!(folder(&api).join("onnx/deep/model.onnx").exists());
    let (status, body) = status_json(delete_files(&api, &id).await).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(
        body,
        json!({"removed_files": 4, "kept_files": 0, "freed_bytes": 305_700})
    );
    assert!(!folder(&api).exists());
    assert!(!folder(&api).parent().unwrap().exists(), "the owner");
    assert!(Path::new(&api.root()).join(".hgds-root").exists());
    expect_error(api.get(&format!("/api/jobs/{id}")).await, 404, "not_found").await;
    expect_error(delete_files(&api, &id).await, 404, "not_found").await;
    // The same model can be downloaded again.
    done_model(&api, &files()).await;
    assert!(folder(&api).join("weights.bin").exists());
}

#[tokio::test]
async fn files_that_are_not_of_the_job_stay() {
    let api = ready_api().await;
    let id = done_model(&api, &files()).await;
    std::fs::write(folder(&api).join("onnx/notes.txt"), "mine").unwrap();
    // One file is gone already, and one is a link to a file elsewhere.
    std::fs::remove_file(folder(&api).join("README.md")).unwrap();
    let outside = api.dir.path().join("outside.bin");
    std::fs::write(&outside, "keep").unwrap();
    std::fs::remove_file(folder(&api).join("weights.bin")).unwrap();
    std::os::unix::fs::symlink(&outside, folder(&api).join("weights.bin")).unwrap();

    let (status, body) = status_json(delete_files(&api, &id).await).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["freed_bytes"], 5000);
    assert_eq!(std::fs::read(&outside).unwrap(), b"keep");
    assert!(folder(&api).join("onnx/notes.txt").exists());
    assert!(!folder(&api).join("onnx/deep").exists());
    assert!(!folder(&api).join("weights.bin").is_symlink());
}

#[tokio::test]
async fn never_through_a_linked_folder() {
    let api = ready_api().await;
    let id = done_model(&api, &files()).await;
    let outside = api.dir.path().join("outside");
    std::fs::rename(folder(&api), &outside).unwrap();
    std::os::unix::fs::symlink(&outside, folder(&api)).unwrap();
    let resp = delete_files(&api, &id).await;
    assert!(resp.status().is_client_error(), "{}", resp.status());
    assert!(outside.join("weights.bin").exists());
    assert_eq!(api.job(&id).await["state"], "done");
}

#[tokio::test]
async fn files_of_another_download_in_the_folder_stay() {
    let api = ready_api().await;
    api.net.set_model(MODEL, &files());
    let a = json!({"model_id": MODEL, "files": ["README.md", "weights.bin"]});
    let b = json!({"model_id": MODEL, "files": ["README.md", "empty.txt"]});
    let (a, b) = (done(&api, a).await, done(&api, b).await);
    let (_, body) = status_json(delete_files(&api, &a).await).await;
    assert_eq!(
        body,
        json!({"removed_files": 1, "kept_files": 1, "freed_bytes": 300_000})
    );
    assert!(folder(&api).join("README.md").exists());
    let (_, body) = status_json(delete_files(&api, &b).await).await;
    assert_eq!(body["removed_files"], 2);
    assert!(!folder(&api).exists());
}

#[tokio::test]
async fn files_of_another_download_stay_under_another_name_of_the_folder() {
    let api = ready_api().await;
    let first = done_model(&api, &files()).await;
    let alias = api.dir.path().join("alias");
    std::os::unix::fs::symlink(api.root(), &alias).unwrap();
    let resp = api
        .put("/api/settings", json!({"download_path": alias}))
        .await;
    assert_eq!(resp.status(), 200);
    let second = done(&api, json!({"model_id": MODEL})).await;
    assert_ne!(
        api.job(&first).await["destination"],
        api.job(&second).await["destination"]
    );
    let (_, body) = status_json(delete_files(&api, &first).await).await;
    assert_eq!(
        body,
        json!({"removed_files": 0, "kept_files": 4, "freed_bytes": 0})
    );
    assert!(folder(&api).join("weights.bin").exists());
    let (_, body) = status_json(delete_files(&api, &second).await).await;
    assert_eq!(body["removed_files"], 4);
}

#[tokio::test]
async fn datasets_go_too_and_models_with_the_same_id_stay() {
    let api = ready_api().await;
    api.net.set_model(&format!("datasets/{MODEL}"), &files());
    done_model(&api, &files()).await;
    let id = done(&api, json!({"kind": "dataset", "model_id": MODEL})).await;
    assert_eq!(delete_files(&api, &id).await.status(), 200);
    assert!(!Path::new(&api.root()).join("datasets").exists());
    assert!(folder(&api).join("weights.bin").exists());
}

#[tokio::test]
async fn only_done_jobs_lose_their_files() {
    let api = ready_api().await;
    api.net.set_model(MODEL, &files());
    api.net.always("weights.bin", Reply::HangAfter(1000));
    let id = create(&api, json!({"model_id": MODEL})).await;
    eventually("a finished file", || {
        folder(&api).join("README.md").exists()
    })
    .await;
    expect_error(delete_files(&api, &id).await, 409, "invalid_state").await;
    api.post(&format!("/api/jobs/{id}/cancel"), json!({})).await;
    expect_error(delete_files(&api, &id).await, 409, "invalid_state").await;
    assert!(folder(&api).join("README.md").exists());
    let resp = api.delete(&format!("/api/jobs/{id}?files=maybe")).await;
    expect_error(resp, 400, "invalid_request").await;
    let resp = api.delete(&format!("/api/jobs/{id}?file=true")).await;
    expect_error(resp, 400, "invalid_request").await;
}

#[tokio::test]
async fn an_error_keeps_the_job_and_a_second_try_finishes() {
    let api = ready_api().await;
    let id = done_model(&api, &files()).await;
    let marker = Path::new(&api.root()).join(".hgds-root");
    std::fs::remove_file(&marker).unwrap();
    expect_error(delete_files(&api, &id).await, 503, "storage_unavailable").await;
    std::fs::write(&marker, "x").unwrap();
    assert!(folder(&api).join("weights.bin").exists());

    api.faults.fail(FsOp::Remove, 13);
    let (status, body) = status_json(delete_files(&api, &id).await).await;
    assert_eq!(status, 503);
    let message = body["error"]["message"].as_str().unwrap();
    assert!(message.contains("Permission denied"), "{message}");
    assert_eq!(api.job(&id).await["state"], "done");
    api.faults.heal();
    assert_eq!(delete_files(&api, &id).await.status(), 200);
    assert!(!folder(&api).exists());
}

#[tokio::test]
async fn a_hung_deletion_ends_and_blocks_the_folder_meanwhile() {
    let api = ready_api().await;
    let id = done_model(&api, &files()).await;
    let already = api.faults.count(FsOp::Remove);
    api.faults.hang_after(FsOp::Remove, already + 2);
    let path = format!("/api/jobs/{id}?files=true");
    let (first, ()) = tokio::join!(api.delete(&path), async {
        eventually("the deletion hangs", || api.faults.waiting() > 0).await;
        expect_error(delete_files(&api, &id).await, 409, "invalid_state").await;
        let again = api.post("/api/jobs", json!({"model_id": MODEL})).await;
        expect_error(again, 409, "invalid_state").await;
        // The rest of the server works.
        assert_eq!(api.get("/api/jobs").await.status(), 200);
    });
    expect_error(first, 503, "storage_unavailable").await;
    assert_eq!(api.job(&id).await["state"], "done");
    api.faults.release();
    eventually("the call returns", || api.faults.waiting() == 0).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(
        folder(&api).join("onnx/deep/model.onnx").exists(),
        "a call that returns late deletes nothing"
    );
    eventually_async("a second try works", || async {
        delete_files(&api, &id).await.status() == 200
    })
    .await;
    assert!(!folder(&api).exists());
}

#[tokio::test]
async fn the_space_can_be_measured_now() {
    let api = Api::start().await;
    let resp = api
        .send(Method::POST, "/api/storage/refresh", None, None)
        .await;
    expect_error(resp, 401, "unauthorized").await;
    let refresh = || async { status_json(api.post("/api/storage/refresh", json!({})).await).await };
    let (status, body) = refresh().await;
    assert_eq!((status, &body["state"]), (200, &json!("not_configured")));
    api.ready().await;
    let before = api.faults.count(FsOp::OpenRoot);
    let (status, body) = refresh().await;
    assert_eq!((status, &body["state"]), (200, &json!("ok")));
    assert!(body["free_bytes"].as_u64().unwrap() > 0);
    assert!(api.faults.count(FsOp::OpenRoot) > before);
}

// ---- links ----

/// Unpacks with the `tar` of the system.
fn unpack(tar: &[u8]) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("x.tar");
    std::fs::write(&path, tar).unwrap();
    let out = Command::new("tar")
        .args(["-xf", "x.tar"])
        .current_dir(&dir)
        .output()
        .unwrap();
    assert!(out.status.success() && out.stderr.is_empty(), "{out:?}");
    std::fs::remove_file(path).unwrap();
    dir
}

#[tokio::test]
async fn a_link_gives_a_tar_without_a_login() {
    let api = ready_api().await;
    let long = format!("{}/{}.bin", "d".repeat(120), "ñ".repeat(60));
    let mut files = files();
    files.push(file(&long, data(1234, 9), true));
    let id = done_model(&api, &files).await;
    let link = link(&api, &id).await;
    assert_eq!(link["name"], "org--model.tar");
    assert_eq!(link["archive"], true);
    let path = link["path"].as_str().unwrap();
    assert!(path.starts_with("/api/download/") && path.ends_with("/org--model.tar"));

    let resp = fetch(&api, &link, None).await;
    assert_eq!(resp.status(), 200);
    let header = |name: &str| resp.headers()[name].to_str().unwrap().to_owned();
    assert_eq!(header("content-length"), link["size"].to_string());
    assert_eq!(header("accept-ranges"), "bytes");
    assert_eq!(header("content-type"), "application/x-tar");
    assert_eq!(
        header("content-disposition"),
        "attachment; filename=\"org--model.tar\""
    );
    let tar = resp.bytes().await.unwrap();
    assert_eq!(tar.len() as u64, link["size"].as_u64().unwrap());
    let dir = unpack(&tar);
    let got: BTreeMap<String, Vec<u8>> = crate::support::tree(dir.path())
        .into_iter()
        .filter(|p| dir.path().join(p).is_file())
        .map(|p| (p.clone(), std::fs::read(dir.path().join(&p)).unwrap()))
        .collect();
    let want = files
        .iter()
        .map(|f| (format!("model/{}", f.path), f.data.clone()))
        .collect();
    assert!(got == want, "{:?}", got.keys());

    // Any part is the same part of the whole.
    let total = tar.len();
    for (from, to) in [
        (0, 1),
        (0, total),
        (511, 513),
        (700, 1300),
        (1024, 100_000),
        (total - 1025, total),
        (total - 1, total),
        (12_345, 234_567),
    ] {
        let resp = fetch(&api, &link, Some(&format!("bytes={from}-{}", to - 1))).await;
        assert_eq!(resp.status(), 206);
        assert_eq!(
            resp.headers()["content-range"].to_str().unwrap(),
            format!("bytes {from}-{}/{total}", to - 1)
        );
        assert!(resp.bytes().await.unwrap() == tar[from..to], "{from}..{to}");
    }
    let step = 4099;
    let mut joined = Vec::new();
    for from in (0..total).step_by(step) {
        let range = format!("bytes={from}-{}", from + step - 1);
        joined.extend(
            fetch(&api, &link, Some(&range))
                .await
                .bytes()
                .await
                .unwrap(),
        );
    }
    assert!(joined == tar);
    let resp = fetch(&api, &link, Some(&format!("bytes={total}-"))).await;
    assert_eq!(resp.status(), 416);
    assert_eq!(
        resp.headers()["content-range"].to_str().unwrap(),
        format!("bytes */{total}")
    );
}

#[tokio::test]
async fn one_file_comes_as_it_is() {
    let api = ready_api().await;
    let id = done_model(&api, &one_file()).await;
    let link = link(&api, &id).await;
    assert_eq!(link["name"], "big.bin");
    assert_eq!(link["archive"], false);
    assert_eq!(link["size"], 100_000);
    let whole = fetch(&api, &link, None).await;
    let etag = whole.headers()["etag"].clone();
    assert!(whole.bytes().await.unwrap() == data(100_000, 1));

    let url = api.url(link["path"].as_str().unwrap());
    let ranged = |condition: &str| {
        let req = api.client.get(&url).header("range", "bytes=99990-");
        req.header("if-range", condition).send()
    };
    let resp = ranged(etag.to_str().unwrap()).await.unwrap();
    assert_eq!(resp.status(), 206);
    assert!(resp.bytes().await.unwrap() == data(100_000, 1)[99_990..]);
    assert_eq!(ranged("\"other\"").await.unwrap().status(), 200);

    let head = api.client.head(&url).send().await.unwrap();
    assert_eq!(head.status(), 200);
    assert_eq!(head.headers()["content-length"], "100000");
    // The same link again, so that a download that uses it can continue.
    assert_eq!(self::link(&api, &id).await["path"], link["path"]);
}

#[tokio::test]
async fn links_that_do_not_work() {
    let api = ready_api().await;
    let id = done_model(&api, &files()).await;
    let make = format!("/api/jobs/{id}/link");
    let resp = api.send(Method::POST, &make, None, None).await;
    expect_error(resp, 401, "unauthorized").await;
    let resp = api.post("/api/jobs/unknown/link", json!({})).await;
    expect_error(resp, 404, "not_found").await;
    let fake = json!({"path": format!("/api/download/{}/x.tar", "0".repeat(64))});
    expect_error(fetch(&api, &fake, None).await, 404, "not_found").await;

    let link = link(&api, &id).await;
    // The storage fails before the first byte: a normal error.
    api.faults.fail(FsOp::Read, 5);
    expect_error(fetch(&api, &link, None).await, 503, "storage_unavailable").await;
    api.faults.heal();
    // It fails in the middle: the connection breaks, the download is not short.
    std::fs::write(folder(&api).join("weights.bin"), "other").unwrap();
    // That can be so early that the client does not even get the status.
    let url = api.url(link["path"].as_str().unwrap());
    if let Ok(resp) = api.client.get(url).send().await {
        assert_eq!(resp.status(), 200);
        assert!(resp.bytes().await.is_err());
    }
    let again = api.post(&make, json!({})).await;
    expect_error(again, 404, "not_found").await;

    assert_eq!(delete_files(&api, &id).await.status(), 200);
    expect_error(fetch(&api, &link, None).await, 404, "not_found").await;

    api.net.set_model("org/second", &one_file());
    api.net.always("big.bin", Reply::HangAfter(1000));
    let running = api.create_job("org/second").await;
    let resp = api
        .post(&format!("/api/jobs/{running}/link"), json!({}))
        .await;
    expect_error(resp, 409, "invalid_state").await;
}

/// Two revisions with files of the same size: their bytes never mix.
#[tokio::test]
async fn a_link_never_gives_the_bytes_of_another_revision() {
    let api = ready_api().await;
    let id = done_model(&api, &files()).await;
    let old = link(&api, &id).await;
    let etag = fetch(&api, &old, None).await.headers()["etag"].clone();
    let mut newer = files();
    newer[3].data = data(300_000, 77);
    api.net.push_commit(MODEL, &"2".repeat(40), &newer);
    let second = done(&api, json!({"model_id": MODEL})).await;

    let resp = api
        .client
        .get(api.url(old["path"].as_str().unwrap()))
        .header("range", "bytes=200000-")
        .header("if-range", etag.clone())
        .send()
        .await
        .unwrap();
    expect_error(resp, 404, "not_found").await;
    let again = api.post(&format!("/api/jobs/{id}/link"), json!({})).await;
    expect_error(again, 404, "not_found").await;
    let new = link(&api, &second).await;
    assert_ne!(fetch(&api, &new, None).await.headers()["etag"], etag);
}

#[tokio::test]
async fn a_client_that_does_not_read_gives_its_place_back() {
    let api = ready_api().await;
    let id = done_model(&api, &[file("big.bin", data(30_000_000, 1), true)]).await;
    let link = link(&api, &id).await;
    let mut idle = Vec::new();
    for _ in 0..64 {
        idle.push(fetch(&api, &link, None).await);
    }
    let full = fetch(&api, &link, None).await;
    assert!(full.headers().contains_key("retry-after"));
    expect_error(full, 503, "storage_unavailable").await;
    drop(idle);

    api.state.links.set_patience(Duration::from_millis(300));
    let mut idle = Vec::new();
    eventually_async("64 new ones", || {
        let next = fetch(&api, &link, None);
        async { next.await.status() == 200 }
    })
    .await;
    for _ in 0..64 {
        idle.push(fetch(&api, &link, None).await);
    }
    eventually_async("a place is free", || async {
        fetch(&api, &link, Some("bytes=0-9")).await.status() == 206
    })
    .await;
    // The client sees that it does not have everything.
    let cut = idle.into_iter().find(|r| r.status() == 200).unwrap();
    assert!(cut.bytes().await.is_err());
}

#[tokio::test]
async fn a_deletion_ends_the_downloads_of_its_files() {
    let api = ready_api().await;
    let id = done_model(&api, &[file("big.bin", data(30_000_000, 1), true)]).await;
    let link = link(&api, &id).await;
    let slow = fetch(&api, &link, None).await;
    assert_eq!(slow.status(), 200);
    assert_eq!(delete_files(&api, &id).await.status(), 200);
    assert!(slow.bytes().await.is_err());
    expect_error(fetch(&api, &link, None).await, 404, "not_found").await;
}

#[tokio::test]
async fn a_hung_storage_does_not_hang_the_request() {
    let api = ready_api().await;
    let id = done_model(&api, &files()).await;
    let link = link(&api, &id).await;
    api.faults.hang(FsOp::Read);
    let resp = tokio::time::timeout(Duration::from_secs(10), fetch(&api, &link, None)).await;
    expect_error(resp.unwrap(), 503, "storage_unavailable").await;
    api.faults.release();
    eventually_async("it works again", || async {
        fetch(&api, &link, None).await.status() == 200
    })
    .await;
}

#[tokio::test]
async fn many_downloads_at_the_same_time() {
    let api = ready_api().await;
    let id = done_model(&api, &files()).await;
    let link = link(&api, &id).await;
    let whole = fetch(&api, &link, None).await.bytes().await.unwrap();
    let all = (0..32).map(|_| async { fetch(&api, &link, None).await.bytes().await.unwrap() });
    for got in futures_util::future::join_all(all).await {
        assert!(got == whole);
    }
}
