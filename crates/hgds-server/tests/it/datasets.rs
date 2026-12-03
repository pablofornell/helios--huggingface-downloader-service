//! Datasets through the job routes.

use reqwest::Method;
use serde_json::{Value, json};

use crate::api_app::{Api, expect_error, status_json};
use crate::support::{DATASET, MODEL, data, file, one_file};

#[tokio::test]
async fn a_dataset_job_has_its_kind_everywhere() {
    let api = Api::start().await;
    let root = api.ready().await;
    api.net.set_model(&format!("datasets/{MODEL}"), &one_file());
    let body = json!({"kind": "dataset", "model_id": MODEL});
    let (status, created) = status_json(api.post("/api/jobs", body.clone()).await).await;
    assert_eq!(status, 201, "{created}");
    assert_eq!(created["kind"], "dataset");
    assert_eq!(created["model_id"], MODEL);
    let folder = format!("{root}/datasets/{MODEL}");
    assert_eq!(created["destination"], folder);
    // The model with the same id is another job.
    let model = api.create_job(MODEL).await;
    let id = created["id"].as_str().unwrap();
    assert_eq!(api.wait_state(id, "done").await["kind"], "dataset");
    let done = api.wait_state(&model, "done").await;
    assert_eq!(done["kind"], "model");
    assert_eq!(done["destination"], format!("{root}/{MODEL}"));
    let (_, list) = status_json(api.get("/api/jobs").await).await;
    let kinds: Vec<&Value> = list["jobs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|j| &j["kind"])
        .collect();
    assert_eq!(kinds, ["model", "dataset"]);
    for dir in [folder, format!("{root}/{MODEL}")] {
        assert!(std::path::Path::new(&dir).join("big.bin").is_file());
    }
}

#[tokio::test]
async fn kinds_and_ids_that_are_refused() {
    let api = Api::start().await;
    api.ready().await;
    api.net.set_model("datasets/org/model", &one_file());
    for body in [
        json!({"kind": "space", "model_id": MODEL}),
        json!({"kind": "Dataset", "model_id": MODEL}),
        json!({"kind": "", "model_id": MODEL}),
        json!({"kind": 1, "model_id": MODEL}),
        json!({"model_id": "datasets/org"}),
        json!({"kind": "model", "model_id": "DataSets/org"}),
        json!({"kind": "dataset", "model_id": "datasets/org/model"}),
        json!({"kind": "dataset", "model_id": "../x"}),
    ] {
        let label = body.to_string();
        let resp = api.post("/api/jobs", body).await;
        assert_eq!(resp.status(), 400, "{label}");
        expect_error(resp, 400, "invalid_request").await;
    }
    assert!(api.net.info_seen().is_empty());
    // A dataset that does not exist, although there is a model with this id.
    let body = json!({"kind": "dataset", "model_id": "org/none"});
    expect_error(api.post("/api/jobs", body).await, 404, "hf_not_found").await;
    // `null` is the same as absent.
    let body = json!({"kind": null, "model_id": MODEL});
    let (status, job) = status_json(api.post("/api/jobs", body).await).await;
    assert_eq!((status, &job["kind"]), (201, &json!("model")));
    let body = json!({"kind": "dataset", "model_id": MODEL});
    let resp = api.send(Method::POST, "/api/jobs", Some(body), None).await;
    expect_error(resp, 401, "unauthorized").await;
}

#[tokio::test]
async fn a_selection_of_5000_files_fits_in_one_request() {
    let api = Api::start().await;
    api.ready().await;
    let path = |i: usize| format!("year={}/date={i:06}/part-0.parquet", 2007 + i / 250);
    let files: Vec<_> = (0..5001)
        .map(|i| file(&path(i), data(64, i), true))
        .collect();
    api.net.set_model(&format!("datasets/{DATASET}"), &files);
    let selection: Vec<String> = (0..5000).map(path).collect();
    let body = json!({"kind": "dataset", "model_id": DATASET, "files": selection});
    let (status, job) = status_json(api.post("/api/jobs", body).await).await;
    assert_eq!(status, 201, "{}", job["error"]);
    assert_eq!(job["files"].as_array().unwrap().len(), 5000);
    let id = job["id"].as_str().unwrap();
    assert_eq!(api.job(id).await["files"].as_array().unwrap().len(), 5000);
    let resp = api.post(&format!("/api/jobs/{id}/cancel"), json!({})).await;
    assert_eq!(resp.status(), 200);
}
