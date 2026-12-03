//! Against the real Hugging Face. Run with:
//! `cargo test -p hgds-server --test engine live -- --ignored`

use std::time::Duration;

use hgds_server::db::{Db, JobState, RepoKind};
use hgds_server::hub::{HubClient, SearchParams, Sort};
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
            kind: RepoKind::Model,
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
        .model_info_fresh(RepoKind::Model, model, &detail.job.row.commit)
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

#[tokio::test]
#[ignore = "needs the internet"]
async fn finds_and_downloads_from_a_real_dataset() {
    const ID: &str = "voigtstefan/sp500";
    // One file that is not in LFS, and one that is, with `=` in its path.
    const GIT: &str = "manifest.csv";
    const LFS: &str = "year=2007/date=2007-11-13/part-0.parquet";
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("models");
    std::fs::create_dir(&root).unwrap();
    std::fs::write(root.join(MARKER), "x").unwrap();
    let db = Db::open(&dir.path().join("hgds.db")).unwrap();
    db.set_download_path(root.to_str().unwrap()).unwrap();
    let base = url::Url::parse("https://huggingface.co").unwrap();
    let hub = HubClient::new(base, None).unwrap();

    let mut params = SearchParams {
        kind: RepoKind::Dataset,
        q: Some("sp500".to_owned()),
        library: Some("parquet".to_owned()),
        sort: Sort::Downloads,
        ..SearchParams::default()
    };
    let found = loop {
        let page = hub.search(&params).await.unwrap();
        let parquet = "format:parquet".to_owned();
        assert!(page.items.iter().all(|i| i.tags.contains(&parquet)));
        if let Some(item) = page.items.into_iter().find(|i| i.id == ID) {
            break item;
        }
        params.cursor = Some(page.next_cursor.expect("not found"));
    };
    println!("search: {found:?}");
    assert!(found.last_modified.is_some() && found.pipeline_tag.is_none());
    params.task = Some("question-answering".to_owned());
    (params.q, params.cursor) = (None, None);
    let page = hub.search(&params).await.unwrap();
    let task = "task_categories:question-answering".to_owned();
    assert!(!page.items.is_empty() && page.items.iter().all(|i| i.tags.contains(&task)));

    let info = hub.model_info(RepoKind::Dataset, ID, "main").await.unwrap();
    println!("{} files, {} bytes", info.files.len(), info.total_size);
    assert!(info.files.len() > 4000);

    let storage = Storage::new(vec![dir.path().to_owned()], Limits::default(), None);
    let queue = Queue::start(db, hub.clone(), storage, &tokio::runtime::Handle::current()).unwrap();
    let job = queue
        .create(CreateJob {
            kind: RepoKind::Dataset,
            model_id: ID.to_owned(),
            revision: "main".to_owned(),
            commit: Some(info.commit.clone()),
            files: Some(vec![GIT.to_owned(), LFS.to_owned()]),
        })
        .await
        .unwrap();
    let detail = loop {
        let d = queue.get(&job.job.row.id).unwrap();
        match d.job.row.state {
            JobState::Done => break d,
            JobState::Failed => panic!("{:?}", d.job.row.error),
            _ => tokio::time::sleep(Duration::from_millis(100)).await,
        }
    };
    assert_eq!(detail.files.len(), 2);
    for (path, lfs) in [(GIT, false), (LFS, true)] {
        let file = info.files.iter().find(|f| f.path == path).unwrap();
        assert_eq!(file.lfs, lfs);
        let content = std::fs::read(root.join("datasets").join(ID).join(path)).unwrap();
        assert_eq!(content.len() as u64, file.size);
        let sha = sha256(&content);
        let row = detail.files.iter().find(|r| r.path == path).unwrap();
        assert_eq!(row.sha256.as_deref(), Some(&*sha));
        if let Some(expected) = &file.sha256 {
            assert_eq!(*expected, sha);
        }
        println!("{sha}  {path} ({} bytes)", file.size);
    }
    queue.shutdown().await;
}
