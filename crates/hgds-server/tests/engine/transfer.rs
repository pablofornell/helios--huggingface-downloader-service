//! Getting the right bytes into place, whatever the network does.

use std::time::{Duration, Instant};

use hgds_server::api::ErrorCode;
use hgds_server::db::{FileState, JobState, WaitReason};
use hgds_server::storage::FsOp;

use crate::support::*;

fn three_files() -> Vec<FakeFile> {
    vec![
        file("README.md", data(700, 3), false),
        file("empty.txt", Vec::new(), false),
        file("sub/deep/big.bin", data(100_000, 1), true),
    ]
}

#[tokio::test]
async fn downloads_a_model() {
    let files = three_files();
    let e = Engine::start(&files).await;
    let created = e.create_model(MODEL).await;
    assert_eq!(created.job.row.commit, COMMIT);
    assert_eq!(
        created.job.row.destination,
        e.root().join(MODEL).to_str().unwrap()
    );
    let id = created.job.row.id;
    let d = e.wait(&id, JobState::Done).await;
    e.assert_files(&files);
    assert_eq!(d.job.row.done_bytes, 100_700);
    assert_eq!(d.job.row.files_done, 3);
    assert_eq!(d.job.speed_bps, 0);
    assert!(d.files.iter().all(|f| f.state == FileState::Done));
    // The SHA-256 of a file that is not in LFS is recorded too.
    assert_eq!(d.files[0].sha256.as_deref(), Some(&*sha256(&files[0].data)));
    // The empty file needs no request, and the temporary folder goes away.
    assert!(e.net.resolves("empty.txt").is_empty());
    eventually("cleanup", || !e.temp_dir(&id).exists()).await;
}

#[tokio::test]
async fn model_without_owner_goes_directly_below_the_root() {
    let e = Engine::start(&[]).await;
    e.net.set_model("gpt2", &[file("a", Vec::new(), false)]);
    let d = e.create_model("gpt2").await;
    e.wait(&d.job.row.id, JobState::Done).await;
    assert!(e.root().join("gpt2/a").is_file());
}

#[tokio::test]
async fn subset_of_files() {
    let files = three_files();
    let e = Engine::start(&files).await;
    let r = request(MODEL, Some(&["README.md", "README.md"]));
    let d = e.queue.create(r).await.unwrap();
    assert_eq!(d.files.len(), 1);
    e.wait(&d.job.row.id, JobState::Done).await;
    e.assert_files(&files[..1]);
    assert!(!e.final_path("sub").exists());
}

#[tokio::test]
async fn bad_requests_are_refused() {
    let e = Engine::start(&three_files()).await;
    let code = async |r| e.queue.create(r).await.unwrap_err().code;
    let invalid = ErrorCode::InvalidRequest;
    assert_eq!(code(request(MODEL, Some(&[]))).await, invalid);
    assert_eq!(code(request(MODEL, Some(&["nope"]))).await, invalid);
    assert_eq!(code(request("a/b/c", None)).await, invalid);
    assert_eq!(code(request("org/gone", None)).await, ErrorCode::HfNotFound);
    e.net.set_model("org/none", &[]);
    assert_eq!(code(request("org/none", None)).await, invalid);

    for (name, paths) in [
        ("marker", &[".hgds-root"][..]),
        ("temp", &[".hgds/x"]),
        ("slash", &["a\\b"]),
        ("clash", &["a", "a/b"]),
        ("clash2", &["a", "a.part/b"]),
        ("twice", &["a", "a"]),
    ] {
        let id = format!("bad/{name}");
        let files: Vec<_> = paths.iter().map(|p| file(p, vec![1], false)).collect();
        e.net.set_model(&id, &files);
        assert_eq!(
            code(request(&id, None)).await,
            ErrorCode::InvalidPath,
            "{id}"
        );
    }
    // The Hub client itself already refuses these.
    for (name, path) in [("dots", "../x"), ("abs", "/etc/x"), ("inner", "a/../../x")] {
        let id = format!("bad/{name}");
        e.net.set_model(&id, &[file(path, vec![1], false)]);
        assert_eq!(code(request(&id, None)).await, ErrorCode::HfUnavailable);
    }
    // A model called like the temporary folder.
    e.net.set_model(".hgds", &three_files());
    assert_eq!(code(request(".hgds", None)).await, invalid);
    assert!(e.queue.list().unwrap().is_empty());
}

#[tokio::test]
async fn no_download_folder_and_duplicates() {
    let e = Engine::start(&one_file()).await;
    e.net.always("big.bin", Reply::HangAfter(5000));
    let id = e.create().await;
    let again = e.queue.create(request(MODEL, None)).await.unwrap_err();
    assert_eq!(again.code, ErrorCode::DuplicateJob);
    e.queue.cancel(&id).unwrap();
    e.create().await;

    let dir = tempfile::tempdir().unwrap();
    let db = hgds_server::db::Db::open(&dir.path().join("x.db")).unwrap();
    let hub = hgds_server::hub::HubClient::new(
        url::Url::parse(&format!("http://{}", e.net.hub)).unwrap(),
        None,
    )
    .unwrap();
    let storage = hgds_server::storage::Storage::new(vec!["/nope".into()], limits(), None);
    let queue =
        hgds_server::queue::Queue::start(db, hub, storage, &tokio::runtime::Handle::current())
            .unwrap();
    let err = queue.create(request(MODEL, None)).await.unwrap_err();
    assert_eq!(err.code, ErrorCode::NotInitialized);
}

// ---- interrupted transfers ----

#[tokio::test]
async fn dropped_connection_continues_where_it_stopped() {
    let files = one_file();
    let e = Engine::start(&files).await;
    // More drops than attempts: real progress resets the count.
    let drops = vec![Reply::DropAfter(9000); 8];
    e.net.script("big.bin", &drops);
    let id = e.create().await;
    e.wait(&id, JobState::Done).await;
    e.assert_files(&files);
    let seen = e.net.cdn_seen("big.bin");
    assert_eq!(seen.len(), 9);
    assert_eq!(seen[0].range, None);
    for (i, s) in seen.iter().enumerate().skip(1) {
        assert_eq!(s.range.as_deref(), Some(&*format!("bytes={}-", i * 9000)));
    }
    // Each attempt asked the Hub for a new signed URL.
    assert_eq!(e.net.resolves("big.bin").len(), 9);
}

#[tokio::test]
async fn resumes_after_a_restart() {
    let files = one_file();
    let mut e = Engine::start(&files).await;
    e.net.script("big.bin", &[Reply::HangAfter(40_000)]);
    let id = e.create().await;
    e.wait_part(&id, "big.bin", 20_000).await;
    e.restart().await;
    e.wait(&id, JobState::Done).await;
    e.assert_files(&files);
    let seen = e.net.cdn_seen("big.bin");
    assert_eq!(seen.len(), 2);
    let range = seen[1].range.clone().expect("a range request");
    assert!(range != "bytes=0-", "{range}");
}

#[test]
fn recovers_after_the_process_was_killed() {
    // Dropping the runtime stops everything without a clean shutdown.
    let files = one_file();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let (e, id) = rt.block_on(async {
        let e = Engine::start(&files).await;
        e.net.script("big.bin", &[Reply::HangAfter(40_000)]);
        let id = e.create().await;
        e.wait_part(&id, "big.bin", 8192).await;
        (e, id)
    });
    rt.shutdown_background();
    let row = e.db.get_job(&id).unwrap().unwrap();
    assert_eq!(row.state, JobState::Running);

    let rt = tokio::runtime::Runtime::new().unwrap();
    rt.block_on(async {
        // The first fake servers died with their runtime; start new ones.
        let mut e = e;
        e.net = Net::start().await;
        e.net.set_model(MODEL, &files);
        e.start_again();
        e.wait(&id, JobState::Done).await;
        e.assert_files(&files);
        assert!(e.net.cdn_seen("big.bin")[0].range.is_some());
    });
}

/// Creates a paused job with this content in its part, then lets it continue.
async fn with_part(e: &Engine, content: &[u8]) -> String {
    e.net.script("big.bin", &[Reply::HangAfter(8192)]);
    let id = e.create().await;
    e.wait_part(&id, "big.bin", 1).await;
    e.queue.pause(&id).unwrap();
    // Wait until the old storage thread is certainly gone.
    tokio::time::sleep(Duration::from_millis(200)).await;
    std::fs::write(e.part_path(&id, "big.bin"), content).unwrap();
    e.queue.resume(&id).unwrap();
    id
}

#[tokio::test]
async fn complete_part_is_only_verified() {
    let files = one_file();
    let e = Engine::start(&files).await;
    let id = with_part(&e, &files[0].data).await;
    e.wait(&id, JobState::Done).await;
    e.assert_files(&files);
    assert_eq!(e.net.cdn_seen("big.bin").len(), 1);
}

#[tokio::test]
async fn part_that_is_too_long_starts_again() {
    let files = one_file();
    let e = Engine::start(&files).await;
    let id = with_part(&e, &data(100_001, 1)).await;
    e.wait(&id, JobState::Done).await;
    e.assert_files(&files);
    assert_eq!(e.net.cdn_seen("big.bin")[1].range, None);
}

#[tokio::test]
async fn damaged_part_is_found_and_replaced() {
    let files = one_file();
    let e = Engine::start(&files).await;
    // Wrong bytes in the part: the resumed download cannot match the hash.
    let id = with_part(&e, &[9; 30_000]).await;
    e.wait(&id, JobState::Done).await;
    e.assert_files(&files);
    let seen = e.net.cdn_seen("big.bin");
    assert_eq!(seen[1].range.as_deref(), Some("bytes=30000-"));
    assert_eq!(seen[2].range, None);
}

#[tokio::test]
async fn server_that_ignores_the_range() {
    let files = one_file();
    let e = Engine::start(&files).await;
    e.net
        .script("big.bin", &[Reply::DropAfter(50_000), Reply::IgnoreRange]);
    let id = e.create().await;
    e.wait(&id, JobState::Done).await;
    e.assert_files(&files);
    // The full answer was used; no third request was needed.
    assert_eq!(e.net.cdn_seen("big.bin").len(), 2);
}

#[tokio::test]
async fn endless_restarts_do_not_count_as_progress() {
    let e = Engine::start(&one_file()).await;
    e.net.always("big.bin", Reply::IgnoreRangeDrop(50_000));
    let id = e.create().await;
    e.expect_error(&id, "network").await;
    assert!(e.net.cdn_seen("big.bin").len() <= 6);
}

#[tokio::test]
async fn wrong_content_range_is_refused() {
    let files = one_file();
    for wrong in [Reply::WrongStart, Reply::WrongTotal] {
        let e = Engine::start(&files).await;
        e.net.script("big.bin", &[Reply::DropAfter(50_000), wrong]);
        let id = e.create().await;
        e.wait(&id, JobState::Done).await;
        e.assert_files(&files);
        let seen = e.net.cdn_seen("big.bin");
        assert_eq!(seen.len(), 3);
        assert_eq!(seen[2].range, None);
    }
}

#[tokio::test]
async fn status_416_starts_again() {
    let files = one_file();
    let e = Engine::start(&files).await;
    e.net
        .script("big.bin", &[Reply::DropAfter(50_000), Reply::Status(416)]);
    let id = e.create().await;
    e.wait(&id, JobState::Done).await;
    e.assert_files(&files);
    assert_eq!(e.net.cdn_seen("big.bin")[2].range, None);
}

#[tokio::test]
async fn too_many_bytes_are_refused() {
    let files = one_file();
    let e = Engine::start(&files).await;
    e.net.script("big.bin", &[Reply::TooLong]);
    let id = e.create().await;
    e.wait(&id, JobState::Done).await;
    e.assert_files(&files);
    assert_eq!(e.net.cdn_seen("big.bin").len(), 2);

    let e = Engine::start(&files).await;
    e.net.always("big.bin", Reply::TooLong);
    let id = e.create().await;
    e.expect_error(&id, "network").await;
    assert!(!e.final_path("big.bin").exists());
}

// ---- content checks ----

#[tokio::test]
async fn bad_content_is_retried_once() {
    for lfs in [true, false] {
        let files = vec![file("f.bin", data(20_000, 4), lfs)];
        let e = Engine::start(&files).await;
        e.net.script("f.bin", &[Reply::Garbage]);
        let id = e.create().await;
        e.wait(&id, JobState::Done).await;
        e.assert_files(&files);
        assert_eq!(e.net.cdn_seen("f.bin").len(), 2, "lfs={lfs}");
    }
}

#[tokio::test]
async fn bad_content_twice_fails() {
    for lfs in [true, false] {
        let e = Engine::start(&[file("f.bin", data(20_000, 4), lfs)]).await;
        e.net.always("f.bin", Reply::Garbage);
        let id = e.create().await;
        let d = e.expect_error(&id, "hash_mismatch").await;
        assert_eq!(d.files[0].state, FileState::Failed);
        assert!(d.files[0].error.is_some());
        assert_eq!(e.net.cdn_seen("f.bin").len(), 2, "lfs={lfs}");
        assert!(!e.final_path("f.bin").exists());
        assert!(!e.part_path(&id, "f.bin").exists());

        // Retry works once the server is fixed.
        e.net.always("f.bin", Reply::Normal);
        e.queue.retry(&id).unwrap();
        let d = e.wait(&id, JobState::Done).await;
        assert!(d.files[0].error.is_none());
    }
}

#[tokio::test]
async fn existing_correct_file_is_skipped() {
    for lfs in [true, false] {
        let files = vec![file("f.bin", data(20_000, 4), lfs)];
        let e = Engine::start(&files).await;
        std::fs::create_dir_all(e.root().join(MODEL)).unwrap();
        std::fs::write(e.final_path("f.bin"), &files[0].data).unwrap();
        let id = e.create().await;
        let d = e.wait(&id, JobState::Done).await;
        assert_eq!(d.files[0].state, FileState::Skipped);
        assert_eq!(d.job.row.done_bytes, 20_000);
        assert_eq!(d.job.row.files_done, 1);
        assert!(e.net.cdn_seen("f.bin").is_empty());
    }
}

#[tokio::test]
async fn existing_different_file_is_replaced_only_at_the_end() {
    let files = one_file();
    for old in [data(100_000, 9), data(10, 9)] {
        let e = Engine::start(&files).await;
        std::fs::create_dir_all(e.root().join(MODEL)).unwrap();
        std::fs::write(e.final_path("big.bin"), &old).unwrap();
        e.net.script("big.bin", &[Reply::HangAfter(50_000)]);
        let id = e.create().await;
        e.wait_part(&id, "big.bin", 20_000).await;
        assert!(std::fs::read(e.final_path("big.bin")).unwrap() == old);
        e.queue.pause(&id).unwrap();
        assert!(std::fs::read(e.final_path("big.bin")).unwrap() == old);
        e.queue.resume(&id).unwrap();
        e.wait(&id, JobState::Done).await;
        e.assert_files(&files);
    }
}

// ---- Hub answers ----

#[tokio::test]
async fn a_file_is_done_only_after_its_folder_was_synced() {
    use hgds_server::storage::FsOp;
    let files = one_file();
    let e = Engine::start(&files).await;
    e.faults.fail(FsOp::SyncDir, 5);
    let id = e.create().await;
    // The file was moved, but its name may still get lost. Each further run finds
    // the complete file, and must not take it for done either.
    eventually("three tries", || e.faults.count(FsOp::SyncDir) >= 3).await;
    assert!(e.final_path("big.bin").exists());
    let d = e.queue.get(&id).unwrap();
    assert!(matches!(
        d.job.row.state,
        JobState::Queued | JobState::Running
    ));
    assert_eq!(d.job.row.files_done, 0);
    e.faults.heal();
    e.wait(&id, JobState::Done).await;
    e.assert_files(&files);
}

#[tokio::test]
async fn rate_limit_waits_without_using_attempts() {
    let files = one_file();
    let e = Engine::start(&files).await;
    // More 429 answers than attempts. The told 3600 s are cut to the maximum.
    e.net.script("big.bin", &vec![Reply::Limited(3600); 4]);
    e.net
        .script_hub("big.bin", &[Reply::Limited(0), Reply::Limited(0)]);
    let started = Instant::now();
    let id = e.create().await;
    e.wait_job(&id, "hf_rate_limited", |d| {
        d.job.row.wait_reason == Some(WaitReason::HfRateLimited)
    })
    .await;
    let d = e.wait(&id, JobState::Done).await;
    assert_eq!(d.job.row.wait_reason, None);
    e.assert_files(&files);
    let took = started.elapsed();
    // 2 * at least 0.4 s at the Hub + 4 * 0.8 s at the CDN.
    assert!(took >= Duration::from_millis(3900), "{took:?}");
    assert!(took < Duration::from_secs(12), "{took:?}");
}

#[tokio::test]
async fn server_errors_are_retried_then_fail() {
    let files = one_file();
    let e = Engine::start(&files).await;
    e.net
        .script_hub("big.bin", &[Reply::Status(500), Reply::Status(503)]);
    e.net
        .script("big.bin", &[Reply::Status(502), Reply::Status(500)]);
    let id = e.create().await;
    e.wait(&id, JobState::Done).await;
    e.assert_files(&files);

    let e = Engine::start(&files).await;
    e.net.always("big.bin", Reply::Status(503));
    let id = e.create().await;
    e.wait_job(&id, "network_retry", |d| {
        d.job.row.wait_reason == Some(WaitReason::NetworkRetry)
    })
    .await;
    let d = e.expect_error(&id, "network").await;
    assert_eq!(d.job.row.wait_reason, None);
    assert_eq!(e.net.cdn_seen("big.bin").len(), 5);
}

#[tokio::test]
async fn refused_and_missing_files_fail_at_once() {
    for (status, code) in [
        (401, "hf_forbidden"),
        (403, "hf_forbidden"),
        (404, "hf_not_found"),
        (410, "hf_unavailable"),
    ] {
        let e = Engine::start(&one_file()).await;
        e.net.script_hub("big.bin", &[Reply::Status(status)]);
        let id = e.create().await;
        e.expect_error(&id, code).await;
        assert_eq!(e.net.resolves("big.bin").len(), 1);
    }
}

#[tokio::test]
async fn unreachable_network_fails_after_the_attempts() {
    let e = Engine::start(&one_file()).await;
    let id = {
        e.net.always("big.bin", Reply::DropAfter(0));
        e.create().await
    };
    e.expect_error(&id, "network").await;
    assert_eq!(e.net.cdn_seen("big.bin").len(), 5);
}

#[tokio::test]
async fn token_never_reaches_the_cdn_and_signed_urls_stay_secret() {
    let files = three_files();
    let e = Engine::start(&files).await;
    let mut events = e.queue.subscribe();
    e.net.script(
        "sub/deep/big.bin",
        &[Reply::DropAfter(20_000), Reply::Status(503), Reply::Garbage],
    );
    e.net.script_hub("README.md", &vec![Reply::DeadCdn; 5]);
    let id = e.create().await;
    let d = e.expect_error(&id, "network").await;
    // No URL at all in an error, so no signed one either.
    assert!(!d.job.row.error.unwrap().message.contains("://"));
    e.queue.retry(&id).unwrap();
    e.wait(&id, JobState::Done).await;

    let expected = format!("Bearer {TOKEN}");
    let resolves = e.net.resolves("sub/deep/big.bin");
    assert!(resolves.len() >= 3);
    for r in resolves {
        assert_eq!(r.authorization.as_deref(), Some(&*expected));
    }
    let cdn = e.net.all_cdn_seen();
    assert!(cdn.len() >= 4);
    for r in cdn {
        assert_eq!(r.authorization, None, "{r:?}");
    }
    // Nothing that listeners or the database get contains a signed URL or the token.
    let mut dump = format!("{:?}", e.queue.get(&id).unwrap());
    while let Ok(ev) = events.try_recv() {
        dump.push_str(&format!("{ev:?}"));
    }
    assert!(!dump.contains("TOP-SECRET") && !dump.contains(TOKEN));
    let raw = std::fs::read(e.dir.path().join("hgds.db-wal")).unwrap();
    assert!(!String::from_utf8_lossy(&raw).contains("TOP-SECRET"));
}

#[tokio::test]
async fn parallel_limit_is_kept() {
    let files: Vec<_> = (0..8)
        .map(|i| file(&format!("f{i}"), data(8000, i), true))
        .collect();
    let e = Engine::start(&files).await;
    e.db.set_parallel_files(3).unwrap();
    for f in &files {
        e.net
            .always(&f.path, Reply::Slow(1000, Duration::from_millis(20)));
    }
    let id = e.create().await;
    e.wait(&id, JobState::Done).await;
    e.assert_files(&files);
    assert_eq!(e.net.peak.load(std::sync::atomic::Ordering::SeqCst), 3);
}

// ---- resume without reading the part again ----

/// Starts the one file, pauses it with `have` bytes or more in its part.
async fn paused_with_a_part(replies: &[Reply]) -> (Engine, String, u64) {
    paused_with(&one_file(), replies).await
}

async fn paused_with(files: &[FakeFile], replies: &[Reply]) -> (Engine, String, u64) {
    let e = Engine::start(files).await;
    e.net.script("big.bin", replies);
    let id = e.create().await;
    e.wait_part(&id, "big.bin", 20_000).await;
    e.queue.pause(&id).unwrap();
    e.wait(&id, JobState::Paused).await;
    // The state changes before the storage thread ends: a write may still run.
    eventually("the part is closed", || !e.part_open(&id, "big.bin")).await;
    let have = e.part_len(&id, "big.bin");
    (e, id, have)
}

/// Three pieces for the final check: the first, the one where a test stops it, one more.
const BIG: usize = 2_500_000;
const PIECE: i64 = 1 << 20;

fn bigger_file() -> Vec<FakeFile> {
    vec![file("big.bin", data(BIG, 1), true)]
}

#[tokio::test]
async fn a_resume_goes_on_at_once_without_reading_the_part() {
    // The second request sends nothing: the job stays at what the part had.
    let (e, id, have) = paused_with_a_part(&[Reply::HangAfter(40_000), Reply::HangAfter(0)]).await;
    assert_eq!(e.faults.count(FsOp::Read), 0);
    // A read would hang: the download must not need one to go on.
    e.faults.hang(FsOp::Read);
    e.queue.resume(&id).unwrap();
    eventually("the next request", || e.net.cdn_seen("big.bin").len() == 2).await;
    let range = e.net.cdn_seen("big.bin")[1].range.clone();
    assert_eq!(range, Some(format!("bytes={have}-")));
    let d = e.queue.get(&id).unwrap();
    assert_eq!(d.files[0].done_bytes, have as i64);
    assert_eq!(d.job.row.done_bytes, have as i64);
    assert_eq!(d.files[0].state, FileState::Downloading);
    assert_eq!(e.faults.waiting(), 0);
    // The rest comes; then the whole part is read once, for the check.
    e.queue.pause(&id).unwrap();
    e.wait(&id, JobState::Paused).await;
    e.queue.resume(&id).unwrap();
    eventually("the final check reads", || e.faults.waiting() > 0).await;
    assert_eq!(e.part_len(&id, "big.bin"), 100_000);
    assert!(!e.final_path("big.bin").exists());
    e.faults.release();
    e.wait(&id, JobState::Done).await;
    e.assert_files(&one_file());
    assert_eq!(e.faults.count(FsOp::Read), 1);
}

#[tokio::test]
async fn a_part_changed_while_paused_is_caught_at_the_end() {
    let (e, id, have) = paused_with_a_part(&[Reply::HangAfter(40_000)]).await;
    // Same length, other bytes: only a full read can see it.
    let part = e.part_path(&id, "big.bin");
    let mut bytes = std::fs::read(&part).unwrap();
    bytes[..100].fill(0xAA);
    std::fs::write(&part, &bytes).unwrap();
    assert_eq!(e.part_len(&id, "big.bin"), have);
    e.queue.resume(&id).unwrap();
    e.wait(&id, JobState::Done).await;
    e.assert_files(&one_file());
    // The bad part was thrown away and the file downloaded once more from the start,
    // with its hash made on the way: one read in all.
    let ranges: Vec<_> = e
        .net
        .cdn_seen("big.bin")
        .into_iter()
        .map(|s| s.range)
        .collect();
    assert_eq!(ranges.len(), 3, "{ranges:?}");
    assert_eq!(ranges[1], Some(format!("bytes={have}-")));
    assert_eq!(ranges[2], None);
    assert_eq!(e.faults.count(FsOp::Read), 1);
}

#[tokio::test]
async fn a_pause_during_the_final_check_keeps_the_part() {
    let (e, id, _) = paused_with_a_part(&[Reply::HangAfter(40_000)]).await;
    e.faults.hang(FsOp::Read);
    e.queue.resume(&id).unwrap();
    eventually("the final check reads", || e.faults.waiting() > 0).await;
    // The check shows how far it is, in the state `verifying`.
    let d = e.queue.get(&id).unwrap();
    assert_eq!(d.files[0].state, FileState::Verifying);
    assert_eq!(d.files[0].checked_bytes, Some(0));
    assert_eq!(d.files[0].done_bytes, 100_000);
    let json = serde_json::to_value(&d).unwrap();
    assert_eq!(json["files"][0]["checked_bytes"], 0);
    let asked = e.net.all_cdn_seen().len();

    e.queue.pause(&id).unwrap();
    e.faults.release();
    let d = e.wait(&id, JobState::Paused).await;
    assert_eq!(d.files[0].checked_bytes, None);
    let json = serde_json::to_value(&d).unwrap();
    assert!(json["files"][0].get("checked_bytes").is_none(), "{json}");
    assert_eq!(e.part_len(&id, "big.bin"), 100_000);
    assert!(!e.final_path("big.bin").exists());
    // Only the check runs again.
    e.queue.resume(&id).unwrap();
    e.wait(&id, JobState::Done).await;
    e.assert_files(&one_file());
    assert_eq!(e.net.all_cdn_seen().len(), asked);
    assert_eq!(e.faults.count(FsOp::Read), 2);
}

#[tokio::test]
async fn a_download_without_a_resume_is_not_read_again() {
    let files = three_files();
    let e = Engine::start(&files).await;
    let id = e.create().await;
    e.wait(&id, JobState::Done).await;
    e.assert_files(&files);
    assert_eq!(e.faults.count(FsOp::Read), 0);
}

#[tokio::test]
async fn a_cancel_during_the_final_check_places_nothing() {
    let (e, id, _) = paused_with_a_part(&[Reply::HangAfter(40_000)]).await;
    e.faults.hang(FsOp::Read);
    e.queue.resume(&id).unwrap();
    eventually("the final check reads", || e.faults.waiting() > 0).await;
    e.queue.cancel(&id).unwrap();
    e.faults.release();
    e.wait(&id, JobState::Cancelled).await;
    // Once the part is closed, nothing can move it any more.
    eventually("the part is closed", || !e.part_open(&id, "big.bin")).await;
    eventually("the temporary folder is gone", || !e.temp_dir(&id).exists()).await;
    assert!(!e.final_path("big.bin").exists());
}

#[tokio::test]
async fn a_pause_in_the_middle_of_the_final_check_keeps_the_part() {
    let files = bigger_file();
    let (e, id, _) = paused_with(&files, &[Reply::HangAfter(40_000)]).await;
    // The first piece of the check is read; the second waits.
    e.faults.hang_after(FsOp::Read, 1);
    e.queue.resume(&id).unwrap();
    eventually("the second piece waits", || e.faults.waiting() > 0).await;
    let d = e.queue.get(&id).unwrap();
    assert_eq!(d.files[0].state, FileState::Verifying);
    assert_eq!(d.files[0].checked_bytes, Some(PIECE));
    let asked = e.net.all_cdn_seen().len();

    e.queue.pause(&id).unwrap();
    e.faults.release();
    e.wait(&id, JobState::Paused).await;
    eventually("the part is closed", || !e.part_open(&id, "big.bin")).await;
    // The check stopped where it was: the third piece was never read.
    assert_eq!(e.faults.count(FsOp::Read), 2);
    assert_eq!(e.part_len(&id, "big.bin"), BIG as u64);
    assert!(!e.final_path("big.bin").exists());
    // The next run checks the whole part again, and downloads nothing.
    e.queue.resume(&id).unwrap();
    e.wait(&id, JobState::Done).await;
    e.assert_files(&files);
    assert_eq!(e.net.all_cdn_seen().len(), asked);
    assert_eq!(e.faults.count(FsOp::Read), 2 + 3);
}

#[tokio::test]
async fn a_cancel_in_the_middle_of_the_final_check_places_nothing() {
    let files = bigger_file();
    let (e, id, _) = paused_with(&files, &[Reply::HangAfter(40_000)]).await;
    e.faults.hang_after(FsOp::Read, 1);
    e.queue.resume(&id).unwrap();
    eventually("the second piece waits", || e.faults.waiting() > 0).await;
    assert_eq!(
        e.queue.get(&id).unwrap().files[0].checked_bytes,
        Some(PIECE)
    );

    e.queue.cancel(&id).unwrap();
    e.faults.release();
    e.wait(&id, JobState::Cancelled).await;
    eventually("the part is closed", || !e.part_open(&id, "big.bin")).await;
    eventually("the temporary folder is gone", || !e.temp_dir(&id).exists()).await;
    assert_eq!(e.faults.count(FsOp::Read), 2);
    assert!(!e.final_path("big.bin").exists());
}

#[tokio::test]
async fn a_resumed_part_that_is_wrong_twice_fails() {
    let (e, id, have) =
        paused_with_a_part(&[Reply::HangAfter(40_000), Reply::Normal, Reply::Garbage]).await;
    let part = e.part_path(&id, "big.bin");
    let mut bytes = std::fs::read(&part).unwrap();
    bytes[..100].fill(0xAA);
    std::fs::write(&part, &bytes).unwrap();
    e.queue.resume(&id).unwrap();
    e.expect_error(&id, "hash_mismatch").await;
    assert!(!e.final_path("big.bin").exists());
    assert!(!part.exists());
    // The deferred check found the first bad copy; the fresh one was hashed on the way.
    let ranges: Vec<_> = e
        .net
        .cdn_seen("big.bin")
        .into_iter()
        .map(|s| s.range)
        .collect();
    assert_eq!(ranges.len(), 3, "{ranges:?}");
    assert_eq!(ranges[1], Some(format!("bytes={have}-")));
    assert_eq!(ranges[2], None);
    assert_eq!(e.faults.count(FsOp::Read), 1);
}

#[tokio::test]
async fn a_check_that_ended_shows_no_progress_later() {
    let files = one_file();
    let e = Engine::start(&files).await;
    // Right size, wrong content: read whole, then downloaded in one go.
    std::fs::create_dir_all(e.root().join(MODEL)).unwrap();
    std::fs::write(e.final_path("big.bin"), vec![7; 100_000]).unwrap();
    e.faults.hang(FsOp::Rename);
    let id = e.create().await;
    eventually("the move waits", || e.faults.waiting() > 0).await;
    let d = e.queue.get(&id).unwrap();
    assert_eq!(d.files[0].state, FileState::Verifying);
    assert_eq!(d.files[0].checked_bytes, None);
    e.faults.release();
    e.wait(&id, JobState::Done).await;
    e.assert_files(&files);
    assert_eq!(e.faults.count(FsOp::Read), 1);
}
