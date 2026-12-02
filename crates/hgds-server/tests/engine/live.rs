//! Against the real Hugging Face. Run with:
//! `cargo test -p hgds-server --test engine live -- --ignored`

use std::time::Duration;

use hgds_server::db::{Db, JobState};
use hgds_server::hub::HubClient;
use hgds_server::queue::{CreateJob, Queue};
use hgds_server::storage::{Limits, MARKER, Storage};

use crate::support::sha256;

#[tokio::test]
#[ignore = "needs the internet"]
async fn downloads_a_real_model() {
    let model = "hf-internal-testing/tiny-random-gpt2";
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("models");
    std::fs::create_dir(&root).unwrap();
    std::fs::write(root.join(MARKER), "x").unwrap();
    let db = Db::open(&dir.path().join("hgds.db")).unwrap();
    db.set_download_path(root.to_str().unwrap()).unwrap();
    let base = url::Url::parse("https://huggingface.co").unwrap();
    let hub = HubClient::new(base, None).unwrap();
    let storage = Storage::new(vec![dir.path().to_owned()], Limits::default(), None);
    let queue = Queue::start(db, hub.clone(), storage, &tokio::runtime::Handle::current()).unwrap();
    let id = queue
        .create(CreateJob {
            model_id: model.to_owned(),
            revision: "main".to_owned(),
            commit: None,
            files: None,
        })
        .await
        .unwrap()
        .job
        .row
        .id;
    let detail = loop {
        let d = queue.get(&id).unwrap();
        match d.job.row.state {
            JobState::Done => break d,
            JobState::Failed => panic!("{:?}", d.job.row.error),
            _ => tokio::time::sleep(Duration::from_millis(100)).await,
        }
    };
    let info = hub
        .model_info_fresh(model, &detail.job.row.commit)
        .await
        .unwrap();
    assert!(info.files.iter().any(|f| f.lfs) && info.files.iter().any(|f| !f.lfs));
    assert_eq!(info.files.len(), detail.files.len());
    for f in &info.files {
        let content = std::fs::read(root.join(model).join(&f.path)).unwrap();
        assert_eq!(content.len() as u64, f.size);
        let sha = sha256(&content);
        let row = detail.files.iter().find(|r| r.path == f.path).unwrap();
        assert_eq!(row.sha256.as_deref(), Some(&*sha), "{}", f.path);
        if let Some(expected) = &f.sha256 {
            assert_eq!(*expected, sha, "{}", f.path);
        }
        println!("{sha}  {} ({} bytes)", f.path, f.size);
    }
    queue.shutdown().await;
}
