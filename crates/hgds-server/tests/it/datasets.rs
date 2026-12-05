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

#[tokio::test]
async fn with_a_dataset_folder_datasets_go_there_and_models_stay() {
    let api = Api::start().await;
    let root = api.ready().await;
    let datasets = api.dir.path().join("Datasets");
    std::fs::create_dir(&datasets).unwrap();
    std::fs::write(datasets.join(".hgds-root"), "x").unwrap();
    let datasets = datasets.to_str().unwrap().to_owned();
    let resp = api
        .put("/api/settings", json!({"datasets_path": datasets}))
        .await;
    assert_eq!(resp.status(), 200);
    api.net.set_model(
        &format!("datasets/{MODEL}"),
        &[file("d.bin", data(9000, 7), true)],
    );
    api.net
        .set_model("datasets/squad", &[file("a/b.txt", data(40, 8), false)]);

    let body = json!({"kind": "dataset", "model_id": MODEL});
    let (status, created) = status_json(api.post("/api/jobs", body).await).await;
    assert_eq!(status, 201, "{created}");
    assert_eq!(created["root"], datasets);
    assert_eq!(created["destination"], format!("{datasets}/{MODEL}"));
    let body = json!({"kind": "dataset", "model_id": "squad"});
    let (_, squad) = status_json(api.post("/api/jobs", body).await).await;
    assert_eq!(squad["destination"], format!("{datasets}/squad"));
    let model = api.create_job(MODEL).await;
    for id in [&created["id"], &squad["id"]] {
        api.wait_state(id.as_str().unwrap(), "done").await;
    }
    let done = api.wait_state(&model, "done").await;
    assert_eq!(
        (&done["root"], &done["destination"]),
        (&json!(root), &json!(format!("{root}/{MODEL}")))
    );

    let read = |p: String| std::fs::read(p).unwrap();
    assert!(read(format!("{datasets}/{MODEL}/d.bin")) == data(9000, 7));
    assert!(read(format!("{datasets}/squad/a/b.txt")) == data(40, 8));
    assert!(
        std::path::Path::new(&root)
            .join(MODEL)
            .join("big.bin")
            .is_file()
    );
    assert!(!std::path::Path::new(&root).join("datasets").exists());
    assert!(!std::path::Path::new(&datasets).join("datasets").exists());

    // The same dataset once more: the folder is compared, so this is a new job.
    let body = json!({"kind": "dataset", "model_id": MODEL});
    let resp = api.put("/api/settings", json!({"datasets_path": ""})).await;
    assert_eq!(resp.status(), 200);
    let (status, old_place) = status_json(api.post("/api/jobs", body).await).await;
    assert_eq!(status, 201, "{old_place}");
    assert_eq!(old_place["destination"], format!("{root}/datasets/{MODEL}"));
}

#[tokio::test]
async fn a_job_takes_the_folder_settings_of_when_it_is_saved() {
    let api = Api::start().await;
    let root = api.ready().await;
    let datasets = api.dir.path().join("Datasets");
    std::fs::create_dir(&datasets).unwrap();
    std::fs::write(datasets.join(".hgds-root"), "x").unwrap();
    let resp = api
        .put("/api/settings", json!({"datasets_path": datasets}))
        .await;
    assert_eq!(resp.status(), 200);
    api.net.set_model(&format!("datasets/{MODEL}"), &one_file());
    // The Hub is slow; the dataset folder goes away in the meantime.
    api.net
        .set_info_delay(Some(std::time::Duration::from_millis(300)));
    let seen = api.net.info_seen().len();
    let request = api
        .client
        .post(api.url("/api/jobs"))
        .header("cookie", &api.cookie)
        .json(&json!({"kind": "dataset", "model_id": MODEL}));
    let creating = tokio::spawn(request.send());
    crate::api_app::eventually_async("the Hub is asked", || async {
        api.net.info_seen().len() > seen
    })
    .await;
    let resp = api.put("/api/settings", json!({"datasets_path": ""})).await;
    assert_eq!(resp.status(), 200);
    let (status, job) = status_json(creating.await.unwrap().unwrap()).await;
    assert_eq!(status, 201, "{job}");
    assert_eq!(
        (&job["root"], &job["destination"]),
        (&json!(root), &json!(format!("{root}/datasets/{MODEL}")))
    );
}
