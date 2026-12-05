//! Datasets: the same engine, another folder, and very many files.

use std::collections::HashSet;
use std::os::unix::fs::symlink;
use std::time::{Duration, Instant};

use hgds_server::db::{FileState, JobState, NewFile, NewJob, RepoKind, WaitReason};
use hgds_server::queue::Event;
use hgds_server::storage::FsOp;

use crate::support::*;

const KEY: &str = "datasets/org/data";

fn parquet(seed: usize) -> Vec<FakeFile> {
    vec![
        file("README.md", data(700, seed + 1), false),
        file(
            "year=2007/date=2007-06-27/part-0.parquet",
            data(60_000, seed),
            true,
        ),
    ]
}

async fn start(files: &[FakeFile]) -> Engine {
    let e = Engine::start(&one_file()).await;
    e.net.set_model(KEY, files);
    e
}

async fn create(e: &Engine) -> String {
    let d = e.queue.create(dataset(DATASET)).await.unwrap();
    assert_eq!(d.job.row.kind, RepoKind::Dataset);
    d.job.row.id
}

fn assert_dataset(e: &Engine, files: &[FakeFile]) {
    for f in files {
        let got = std::fs::read(e.dataset_path(&f.path)).unwrap();
        assert!(got == f.data, "{} differs", f.path);
    }
}

#[tokio::test]
async fn downloads_a_dataset_to_its_own_folder() {
    let files = parquet(1);
    let e = start(&files).await;
    let d = e.queue.create(dataset(DATASET)).await.unwrap();
    let row = &d.job.row;
    assert_eq!(row.model_id, DATASET);
    let folder = e.root().join("datasets/org/data");
    assert_eq!(row.destination, folder.to_str().unwrap());
    let id = row.id.clone();
    let d = e.wait(&id, JobState::Done).await;
    assert_eq!(d.job.row.files_done, 2);
    assert_dataset(&e, &files);
    assert!(!e.root().join("org").exists());
    eventually("cleanup", || !e.temp_dir(&id).exists()).await;

    // Once more: nothing is downloaded again.
    let asked = e.net.all_cdn_seen().len();
    let id = create(&e).await;
    let d = e.wait(&id, JobState::Done).await;
    assert!(d.files.iter().all(|f| f.state == FileState::Skipped));
    assert_eq!(e.net.all_cdn_seen().len(), asked);
}

#[tokio::test]
async fn dataset_without_owner() {
    let e = start(&[]).await;
    e.net
        .set_model("datasets/squad", &[file("a/b", data(50, 1), false)]);
    let d = e.queue.create(dataset("squad")).await.unwrap();
    let folder = e.root().join("datasets/squad");
    assert_eq!(d.job.row.destination, folder.to_str().unwrap());
    e.wait(&d.job.row.id, JobState::Done).await;
    assert_eq!(std::fs::read(folder.join("a/b")).unwrap(), data(50, 1));
}

#[tokio::test]
async fn a_model_and_a_dataset_with_the_same_id_can_both_be_unfinished() {
    let e = Engine::start(&[file("f.bin", data(40_000, 1), true)]).await;
    let key = format!("datasets/{MODEL}");
    e.net
        .set_model(&key, &[file("f.bin", data(40_000, 2), true)]);
    e.net
        .always("f.bin", Reply::Slow(4096, Duration::from_millis(5)));
    let model = e.create().await;
    let data_job = e.queue.create(dataset(MODEL)).await.unwrap().job.row.id;
    for (request, kind) in [(request(MODEL, None), "model"), (dataset(MODEL), "dataset")] {
        let err = e.queue.create(request).await.unwrap_err();
        assert_eq!(err.code.as_str(), "duplicate_job", "{kind}");
    }
    e.wait(&model, JobState::Done).await;
    e.wait(&data_job, JobState::Done).await;
    let read = |p: &str| std::fs::read(e.root().join(p)).unwrap();
    assert!(read("org/model/f.bin") == data(40_000, 1));
    assert!(read("datasets/org/model/f.bin") == data(40_000, 2));
}

#[tokio::test]
async fn pause_resume_restart_retry_and_cancel() {
    const BIG: &str = "year=2007/date=2007-06-27/part-0.parquet";
    let files = parquet(1);
    let mut e = start(&files).await;
    e.net
        .script(BIG, &[Reply::HangAfter(20_000), Reply::HangAfter(8192)]);
    let id = create(&e).await;
    e.wait_part(&id, BIG, 16_384).await;
    e.queue.pause(&id).unwrap();
    e.wait(&id, JobState::Paused).await;
    e.queue.resume(&id).unwrap();
    e.wait_part(&id, BIG, 24_576).await;
    e.restart().await;
    e.wait(&id, JobState::Done).await;
    assert_dataset(&e, &files);
    let ranges: Vec<_> = e.net.cdn_seen(BIG).into_iter().map(|s| s.range).collect();
    assert_eq!(ranges.len(), 3);
    assert!(ranges[1].is_some() && ranges[2].is_some(), "{ranges:?}");

    let e = start(&files).await;
    e.net.script(BIG, &[Reply::Garbage, Reply::Garbage]);
    let id = create(&e).await;
    e.expect_error(&id, "hash_mismatch").await;
    assert!(!e.dataset_path(BIG).exists());
    e.queue.retry(&id).unwrap();
    e.wait(&id, JobState::Done).await;
    assert_dataset(&e, &files);

    let e = start(&files).await;
    e.net.always(BIG, Reply::HangAfter(8192));
    let id = create(&e).await;
    e.wait_part(&id, BIG, 1).await;
    e.queue.cancel(&id).unwrap();
    eventually("cleanup", || !e.temp_dir(&id).exists()).await;
    assert!(!e.dataset_path(BIG).exists());
}

#[tokio::test]
async fn symlinks_cannot_move_a_dataset_outside() {
    let files = vec![file("sub/f.bin", data(20_000, 1), true)];
    for link in [
        "datasets",
        "datasets/org",
        "datasets/org/data",
        "datasets/org/data/sub",
        "datasets/org/data/sub/f.bin",
    ] {
        let e = start(&files).await;
        let outside = e.dir.path().join("outside");
        std::fs::create_dir(&outside).unwrap();
        std::fs::write(outside.join("victim"), "untouched").unwrap();
        let at = e.root().join(link);
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        let target = if link.ends_with(".bin") {
            outside.join("victim")
        } else {
            outside.clone()
        };
        symlink(&target, &at).unwrap();
        let id = create(&e).await;
        e.expect_error(&id, "invalid_path").await;
        assert_eq!(tree(&outside), ["victim"], "{link}");
        assert_eq!(std::fs::read(outside.join("victim")).unwrap(), b"untouched");
        assert!(at.is_symlink());
    }
}

#[tokio::test]
async fn unsafe_paths_and_ids_are_refused() {
    for path in ["../x", "a/../../x", "/x", "a\\b", "a//b"] {
        let e = start(&[file(path, data(10, 1), true)]).await;
        assert!(e.queue.create(dataset(DATASET)).await.is_err(), "{path}");
        assert!(e.db.list_jobs().unwrap().is_empty());
    }
    let e = start(&parquet(1)).await;
    for id in ["../x", "org/..", "a/b/c", "", ".hgds/x"] {
        let err = e.queue.create(dataset(id)).await.unwrap_err();
        assert_eq!(err.code.as_str(), "invalid_request", "{id}");
    }
    e.net.set_model("Datasets/org", &one_file());
    for id in ["datasets/org", "Datasets/org", "datasets"] {
        let err = e.queue.create(request(id, None)).await.unwrap_err();
        assert_eq!(err.code.as_str(), "invalid_request", "{id}");
    }
}

/// Such an id is refused now. A job from before is not.
#[tokio::test]
async fn an_old_model_job_with_the_owner_datasets_still_works() {
    let e = start(&[]).await;
    let content = data(5000, 1);
    e.net
        .set_model("datasets/old", &[file("a.bin", content.clone(), true)]);
    let root = e.root().to_str().unwrap().to_owned();
    e.db.insert_job(&NewJob {
        id: "old".to_owned(),
        kind: RepoKind::Model,
        model_id: "datasets/old".to_owned(),
        revision: "main".to_owned(),
        commit: COMMIT.to_owned(),
        destination: format!("{root}/datasets/old"),
        root,
        files: vec![NewFile {
            path: "a.bin".to_owned(),
            size: 5000,
            blob_id: "f".repeat(40),
            sha256: Some(sha256(&content)),
        }],
    })
    .unwrap();
    let mut e = e;
    e.restart().await;
    e.wait("old", JobState::Done).await;
    let got = std::fs::read(e.root().join("datasets/old/a.bin")).unwrap();
    assert!(got == content);
}

/// As many files as `voigtstefan/sp500`, each in a folder of its own.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn five_thousand_small_files() {
    let count = 5000;
    let files: Vec<FakeFile> = (0..count)
        .map(|i| {
            let path = format!("year={}/date={i:05}/part-0.parquet", 2007 + i / 250);
            file(&path, data(200 + i % 50, i), true)
        })
        .collect();
    let mut e = start(&files).await;
    e.db.set_parallel_files(8).unwrap();
    let mut events = e.queue.subscribe();
    // More answers of this kind than attempts, as from the limit of 3000 files
    // per 5 minutes: the job waits and goes on.
    let limited = &files[2500].path;
    e.net.script_hub(limited, &vec![Reply::Limited(1); 6]);

    let start = Instant::now();
    let d = e.queue.create(dataset(DATASET)).await.unwrap();
    assert_eq!(d.files.len(), count);
    println!("create: {:?}", start.elapsed());
    let id = d.job.row.id;
    let until = async |what: &str, ok: &dyn Fn(&hgds_server::queue::Job) -> bool| {
        let end = Instant::now() + Duration::from_secs(300);
        loop {
            let job = e.queue.get(&id).unwrap().job;
            assert_ne!(job.row.state, JobState::Failed, "{:?}", job.row.error);
            if ok(&job) {
                return job;
            }
            assert!(Instant::now() < end, "never {what}: {job:?}");
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    };
    until("1000 files", &|j| j.row.files_done >= 1000).await;

    // A pause is quick, and nothing is lost by it.
    let paused = Instant::now();
    e.queue.pause(&id).unwrap();
    assert!(paused.elapsed() < Duration::from_secs(2));
    let eventually_idle = until("paused", &|j| j.row.state == JobState::Paused).await;
    assert!(eventually_idle.row.files_done >= 1000);
    e.queue.resume(&id).unwrap();
    until("2000 files", &|j| j.row.files_done >= 2000).await;

    // The job counts as waiting, and not as failed, at the limit.
    until("rate limited", &|j| {
        j.row.wait_reason == Some(WaitReason::HfRateLimited)
    })
    .await;

    // Progress events are rare: each has all the files.
    let running = Instant::now();
    while events.try_recv().is_ok() || !events.is_empty() {}
    let mut seen = 0u32;
    while running.elapsed() < Duration::from_secs(3) {
        match tokio::time::timeout(Duration::from_millis(50), events.recv()).await {
            Ok(Ok(Event::Job(d))) if d.job.row.state == JobState::Running => seen += 1,
            Ok(Err(e)) => panic!("{e}"),
            _ => {}
        }
    }
    // 50 ms * 6 for each, and a few where the reason to wait changes.
    assert!((1..=24).contains(&seen), "{seen} events in 3 s");

    until("3000 files", &|j| j.row.files_done >= 3000).await;
    let stopping = Instant::now();
    e.queue.shutdown().await;
    println!("shutdown: {:?}", stopping.elapsed());
    let before = e.net.all_cdn_seen().len();
    let restarted = Instant::now();
    e.start_again();
    while e.db.get_job(&id).unwrap().unwrap().state != JobState::Running {
        assert!(restarted.elapsed() < Duration::from_secs(30));
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    println!("running after a restart: {:?}", restarted.elapsed());
    let end = Instant::now() + Duration::from_secs(300);
    while e.db.get_job(&id).unwrap().unwrap().state != JobState::Done {
        assert!(Instant::now() < end);
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    println!("all: {:?}", start.elapsed());

    assert_dataset(&e, &files);
    let d = e.queue.get(&id).unwrap();
    assert_eq!(d.job.row.files_done, count as i64);
    assert_eq!(d.job.row.done_bytes, d.job.row.total_bytes);
    // Nothing that was finished is downloaded again; only what was in work when the
    // job stopped (twice, 8 files) may be.
    let seen = e.net.all_cdn_seen();
    assert!(before < count, "the restart came too late");
    assert!(seen.len() <= count + 16, "{} downloads", seen.len());
    let paths: HashSet<_> = seen.iter().map(|s| &s.path).collect();
    assert_eq!(paths.len(), count);
    // One look at a temporary folder with 5000 folders can take longer than the limit
    // of a check; it goes away all the same.
    eventually("cleanup", || !e.temp_dir(&id).exists()).await;
    assert!(e.faults.count(FsOp::Remove) >= 1);
}

/// The dataset folder, initialized and saved in the settings.
fn datasets_folder(e: &Engine) -> std::path::PathBuf {
    let folder = e.dir.path().join("Datasets");
    std::fs::create_dir(&folder).unwrap();
    std::fs::write(folder.join(hgds_server::storage::MARKER), "x").unwrap();
    e.db.set_settings(None, Some(Some(folder.to_str().unwrap())), None)
        .unwrap();
    folder
}

#[tokio::test]
async fn a_dataset_folder_of_its_own_holds_its_temporary_files_too() {
    const BIG: &str = "year=2007/date=2007-06-27/part-0.parquet";
    let files = parquet(1);
    let e = start(&files).await;
    let folder = datasets_folder(&e);
    e.net.script(BIG, &[Reply::HangAfter(8192)]);
    let d = e.queue.create(dataset(DATASET)).await.unwrap();
    let row = &d.job.row;
    assert_eq!(row.root, folder.to_str().unwrap());
    assert_eq!(row.destination, folder.join(DATASET).to_str().unwrap());
    let id = row.id.clone();
    // On the same file system as the dataset, so that the final move is a rename.
    let part = folder.join(".hgds").join(&id).join(format!("{BIG}.part"));
    eventually("a part in the dataset folder", || {
        std::fs::metadata(&part).is_ok_and(|m| m.len() > 0)
    })
    .await;
    assert!(!e.root().join(".hgds").join(&id).exists());
    // The hung connection ends with a pause; the resume goes on from the part.
    e.queue.pause(&id).unwrap();
    e.wait(&id, JobState::Paused).await;
    e.queue.resume(&id).unwrap();
    e.wait(&id, JobState::Done).await;
    let ranges: Vec<_> = e.net.cdn_seen(BIG).into_iter().map(|s| s.range).collect();
    assert!(ranges.len() == 2 && ranges[1].is_some(), "{ranges:?}");
    for f in &files {
        let got = std::fs::read(folder.join(DATASET).join(&f.path)).unwrap();
        assert!(got == f.data, "{} differs", f.path);
    }
    assert!(!e.root().join("datasets").exists());
    eventually("cleanup", || !folder.join(".hgds").join(&id).exists()).await;
    // Models stay in the download folder.
    let model = e.create().await;
    e.wait(&model, JobState::Done).await;
    e.assert_files(&one_file());
}

/// A job keeps its own folder; one that is not below its root writes nothing.
#[tokio::test]
async fn a_job_whose_folder_is_not_below_its_root_fails_safely() {
    let mut e = start(&parquet(1)).await;
    let root = e.root().to_str().unwrap().to_owned();
    let outside = e.dir.path().join("outside");
    std::fs::create_dir(&outside).unwrap();
    let bad = [
        (
            "elsewhere",
            format!("{}/org/data", outside.to_str().unwrap()),
        ),
        ("dots", format!("{root}/../outside/org/data")),
        ("temp", format!("{root}/.hgds/org/data")),
        ("same", root.clone()),
    ];
    for (n, (id, destination)) in bad.iter().enumerate() {
        e.db.insert_job(&NewJob {
            id: (*id).to_owned(),
            kind: RepoKind::Dataset,
            // One unfinished job per id and root.
            model_id: format!("org/data{n}"),
            revision: "main".to_owned(),
            commit: COMMIT.to_owned(),
            root: root.clone(),
            destination: destination.clone(),
            files: vec![NewFile {
                path: "README.md".to_owned(),
                size: 700,
                blob_id: "f".repeat(40),
                sha256: None,
            }],
        })
        .unwrap();
    }
    e.restart().await;
    for (id, _) in &bad {
        let d = e.expect_error(id, "invalid_path").await;
        assert_eq!(d.job.row.state, JobState::Failed);
    }
    assert!(tree(&outside).is_empty());
    assert!(
        tree(&e.root())
            .iter()
            .all(|p| p == ".hgds-root" || p.starts_with(".hgds"))
    );
    assert!(!e.root().join(".hgds/org").exists());
}
