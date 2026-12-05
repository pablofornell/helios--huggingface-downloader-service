//! Storage that is missing, full, unsafe or hanging.

use std::os::unix::fs::symlink;
use std::time::{Duration, Instant};

use hgds_server::db::{JobState, WaitReason};
use hgds_server::queue::{Event, StorageState};
use hgds_server::storage::{FsOp, Limits, MARKER, Storage, StorageError};

use crate::support::*;

const ENOSPC: i32 = 28;
const EIO: i32 = 5;
const ESTALE: i32 = 116;
const EDQUOT: i32 = 122;

// ---- missing storage ----

#[tokio::test]
async fn missing_marker_waits_and_continues_by_itself() {
    let files = one_file();
    let e = Engine::start(&files).await;
    e.remove_marker();
    let id = e.create().await;
    let d = e
        .wait_job(&id, "storage wait", |d| d.job.row.wait_reason.is_some())
        .await;
    assert_eq!(d.job.row.state, JobState::Queued);
    assert_eq!(d.job.row.wait_reason, Some(WaitReason::StorageUnavailable));
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(tree(&e.root()).is_empty(), "{:?}", tree(&e.root()));
    assert_eq!(e.queue.storage().state, StorageState::NotInitialized);
    e.put_marker();
    let d = e.wait(&id, JobState::Done).await;
    assert_eq!(d.job.row.wait_reason, None);
    e.assert_files(&files);
}

#[tokio::test]
async fn missing_root_is_never_created() {
    let files = one_file();
    let e = Engine::start(&files).await;
    std::fs::remove_dir_all(e.root()).unwrap();
    let id = e.create().await;
    e.wait_job(&id, "storage wait", |d| d.job.row.wait_reason.is_some())
        .await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(!e.root().exists());
    assert_eq!(e.queue.storage().state, StorageState::Unavailable);
}

#[tokio::test]
async fn marker_that_vanishes_mid_file_stops_all_writes() {
    let files = one_file();
    let e = Engine::start(&files).await;
    e.net
        .always("big.bin", Reply::Slow(4096, Duration::from_millis(10)));
    let id = e.create().await;
    e.wait_part(&id, "big.bin", 20_000).await;
    e.remove_marker();
    let d = e
        .wait_job(&id, "storage wait", |d| d.job.row.state == JobState::Queued)
        .await;
    assert_eq!(d.job.row.wait_reason, Some(WaitReason::StorageUnavailable));
    let before = (tree(&e.root()), e.part_len(&id, "big.bin"));
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!((tree(&e.root()), e.part_len(&id, "big.bin")), before);
    assert!(before.1 < 100_000);
    assert!(!e.root().join("org").exists());
    // Back again: the kept bytes are used.
    e.put_marker();
    e.wait(&id, JobState::Done).await;
    e.assert_files(&files);
    let seen = e.net.cdn_seen("big.bin");
    assert!(seen.last().unwrap().range.is_some());
}

#[tokio::test]
async fn marker_that_vanishes_before_the_move_blocks_it() {
    let files = one_file();
    let mut l = limits();
    // No check between the writes: only the one before the move can notice.
    l.marker_recheck = Duration::from_secs(600);
    l.write_stall = Duration::from_secs(60);
    let e = Engine::start_with(&files, l).await;
    e.faults.hang(FsOp::Sync);
    let id = e.create().await;
    e.wait_part(&id, "big.bin", 60_000).await;
    let faults = e.faults.clone();
    eventually("sync hangs", || faults.waiting() > 0).await;
    e.remove_marker();
    e.faults.release();
    e.wait_job(&id, "storage wait", |d| d.job.row.wait_reason.is_some())
        .await;
    assert!(!e.root().join("org").exists());
    assert!(e.part_path(&id, "big.bin").exists());
    e.put_marker();
    e.wait(&id, JobState::Done).await;
    e.assert_files(&files);
}

/// Limits with the real time between two marker checks of a file.
fn rare_marker_checks() -> Limits {
    Limits {
        marker_recheck: Duration::from_secs(600),
        write_stall: Duration::from_secs(60),
        ..limits()
    }
}

#[tokio::test]
async fn marker_that_vanishes_during_the_hash_of_an_existing_file() {
    for same_content in [false, true] {
        let files = one_file();
        let e = Engine::start_with(&files, rare_marker_checks()).await;
        std::fs::create_dir_all(e.root().join(MODEL)).unwrap();
        let seed = if same_content { 1 } else { 9 };
        std::fs::write(e.final_path("big.bin"), data(100_000, seed)).unwrap();
        e.faults.hang(FsOp::Read);
        let id = e.create().await;
        eventually("read hangs", || e.faults.waiting() > 0).await;
        e.remove_marker();
        e.faults.release();
        let d = e
            .wait_job(&id, "storage wait", |d| d.job.row.wait_reason.is_some())
            .await;
        assert_eq!(d.job.row.wait_reason, Some(WaitReason::StorageUnavailable));
        assert_eq!(d.job.row.files_done, 0);
        assert!(!e.root().join(".hgds").exists());
        assert!(e.net.resolves("big.bin").is_empty());
        e.put_marker();
        e.wait(&id, JobState::Done).await;
        e.assert_files(&files);
    }
}

/// A resumed part is read once, in the final check: the marker goes away during it.
#[tokio::test]
async fn marker_that_vanishes_during_the_hash_of_a_part() {
    let files = one_file();
    let e = Engine::start_with(&files, rare_marker_checks()).await;
    e.net.script("big.bin", &[Reply::HangAfter(40_000)]);
    let id = e.create().await;
    e.wait_part(&id, "big.bin", 20_000).await;
    e.queue.pause(&id).unwrap();
    e.wait(&id, JobState::Paused).await;
    e.faults.hang(FsOp::Read);
    e.queue.resume(&id).unwrap();
    eventually("read hangs", || e.faults.waiting() > 0).await;
    assert_eq!(e.part_len(&id, "big.bin"), 100_000);
    let asked = e.net.resolves("big.bin").len();
    e.remove_marker();
    e.faults.release();
    let d = e
        .wait_job(&id, "storage wait", |d| d.job.row.wait_reason.is_some())
        .await;
    // The check ended: its progress is not shown any longer.
    assert_eq!(d.files[0].checked_bytes, None);
    assert!(!e.final_path("big.bin").exists());
    assert_eq!(e.part_len(&id, "big.bin"), 100_000);
    e.put_marker();
    e.wait(&id, JobState::Done).await;
    e.assert_files(&files);
    // Only the check ran again.
    assert_eq!(e.net.resolves("big.bin").len(), asked);
}

#[tokio::test]
async fn root_that_is_replaced_during_a_hash() {
    let files = one_file();
    let e = Engine::start_with(&files, rare_marker_checks()).await;
    std::fs::create_dir_all(e.root().join(MODEL)).unwrap();
    std::fs::write(e.final_path("big.bin"), &files[0].data).unwrap();
    e.faults.hang(FsOp::Read);
    let id = e.create().await;
    eventually("read hangs", || e.faults.waiting() > 0).await;
    std::fs::rename(e.root(), e.dir.path().join("moved-away")).unwrap();
    std::fs::create_dir(e.root()).unwrap();
    e.put_marker();
    e.faults.release();
    // The file that was hashed is not here: it must be downloaded.
    e.wait(&id, JobState::Done).await;
    e.assert_files(&files);
}

#[tokio::test]
async fn bad_part_stays_when_the_marker_vanished_during_the_sync() {
    let files = one_file();
    let e = Engine::start_with(&files, rare_marker_checks()).await;
    e.net.script("big.bin", &[Reply::Garbage]);
    e.faults.hang(FsOp::Sync);
    let id = e.create().await;
    eventually("sync hangs", || e.faults.waiting() > 0).await;
    e.remove_marker();
    e.faults.release();
    e.wait_job(&id, "storage wait", |d| d.job.row.wait_reason.is_some())
        .await;
    assert!(e.part_path(&id, "big.bin").exists());
    e.put_marker();
    e.wait(&id, JobState::Done).await;
    e.assert_files(&files);
}

#[tokio::test]
async fn replaced_root_is_noticed() {
    // Like an unmount that uncovers another folder with the same path.
    let files = one_file();
    let e = Engine::start(&files).await;
    e.net
        .always("big.bin", Reply::Slow(4096, Duration::from_millis(10)));
    let id = e.create().await;
    e.wait_part(&id, "big.bin", 20_000).await;
    let moved = e.dir.path().join("moved-away");
    std::fs::rename(e.root(), &moved).unwrap();
    std::fs::create_dir(e.root()).unwrap();
    // It even has a marker: only its identity tells it apart.
    e.put_marker();
    e.wait(&id, JobState::Done).await;
    e.assert_files(&files);
    assert!(!moved.join("org").exists());
}

#[tokio::test]
async fn jobs_on_other_storage_still_run() {
    let files = one_file();
    let e = Engine::start(&files).await;
    e.remove_marker();
    let a = e.create().await;
    e.wait_job(&a, "storage wait", |d| d.job.row.wait_reason.is_some())
        .await;
    let other = e.dir.path().join("other");
    std::fs::create_dir(&other).unwrap();
    std::fs::write(other.join(MARKER), "x").unwrap();
    e.db.set_download_path(other.to_str().unwrap()).unwrap();
    e.net.set_model("org/b", &files);
    let b = e.create_model("org/b").await.job.row.id;
    e.wait(&b, JobState::Done).await;
    assert_eq!(e.queue.get(&a).unwrap().job.row.state, JobState::Queued);
}

// ---- full and failing storage ----

#[tokio::test]
async fn not_enough_space_fails_before_the_start() {
    let mut l = limits();
    l.reserve_bytes = u64::MAX / 2;
    let e = Engine::start_with(&one_file(), l).await;
    let id = e.create().await;
    e.expect_error(&id, "insufficient_space").await;
    assert!(e.net.resolves("big.bin").is_empty());
    assert_eq!(tree(&e.root()), [MARKER]);
}

#[tokio::test]
async fn files_that_exist_need_no_space() {
    let files = one_file();
    let mut l = limits();
    l.reserve_bytes = u64::MAX / 2;
    let e = Engine::start_with(&files, l).await;
    std::fs::create_dir_all(e.root().join(MODEL)).unwrap();
    std::fs::write(e.final_path("big.bin"), &files[0].data).unwrap();
    let id = e.create().await;
    e.wait(&id, JobState::Done).await;

    // Same size but different content: it must be replaced, and that needs space.
    e.net.set_model("org/x", &files);
    std::fs::create_dir_all(e.root().join("org/x")).unwrap();
    std::fs::write(e.root().join("org/x/big.bin"), data(100_000, 8)).unwrap();
    let id = e.create_model("org/x").await.job.row.id;
    e.expect_error(&id, "insufficient_space").await;
}

#[tokio::test]
async fn full_disk_while_writing_fails_the_job() {
    let files = one_file();
    for (op, errno) in [
        (FsOp::Write, ENOSPC),
        (FsOp::Write, EDQUOT),
        (FsOp::Sync, ENOSPC),
    ] {
        let e = Engine::start(&files).await;
        e.net
            .always("big.bin", Reply::Slow(4096, Duration::from_millis(2)));
        let id = e.create().await;
        e.wait_part(&id, "big.bin", 8192).await;
        e.faults.fail(op, errno);
        let d = e.expect_error(&id, "insufficient_space").await;
        assert!(d.files[0].error.is_some());
        assert!(!e.final_path("big.bin").exists());
        e.faults.heal();
        e.queue.retry(&id).unwrap();
        e.wait(&id, JobState::Done).await;
        e.assert_files(&files);
    }
}

#[tokio::test]
async fn bytes_after_a_failed_sync_are_not_trusted() {
    let files = one_file();
    let e = Engine::start(&files).await;
    e.net
        .always("big.bin", Reply::Slow(4096, Duration::from_millis(2)));
    e.faults.fail(FsOp::Sync, ENOSPC);
    let id = e.create().await;
    e.expect_error(&id, "insufficient_space").await;
    // The first sync (after 64 KiB) failed, so nothing in the part is safe.
    assert_eq!(e.part_len(&id, "big.bin"), 0);
}

#[tokio::test]
async fn io_errors_wait_for_the_storage() {
    let files = one_file();
    for errno in [EIO, ESTALE, 107] {
        for op in [FsOp::Write, FsOp::Rename] {
            // Slowness is not what this test is about: only the errors count.
            let e = Engine::start_with(&files, patient_limits()).await;
            e.faults.fail(op, errno);
            let id = e.create().await;
            let d = e
                .wait_job(&id, "storage wait", |d| d.job.row.wait_reason.is_some())
                .await;
            assert_eq!(d.job.row.wait_reason, Some(WaitReason::StorageUnavailable));
            e.faults.heal();
            e.wait(&id, JobState::Done).await;
            e.assert_files(&files);
        }
    }
}

// ---- unsafe paths ----

#[tokio::test]
async fn symlinks_cannot_move_writes_outside() {
    let files = vec![file("sub/f.bin", data(20_000, 1), true)];
    for link in [
        "org",
        "org/model",
        "org/model/sub",
        "org/model/sub/f.bin",
        ".hgds",
    ] {
        let e = Engine::start(&files).await;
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
        let id = e.create().await;
        e.expect_error(&id, "invalid_path").await;
        assert_eq!(tree(&outside), ["victim"], "{link}");
        assert_eq!(std::fs::read(outside.join("victim")).unwrap(), b"untouched");
        assert!(at.is_symlink());
    }
}

#[tokio::test]
async fn symlink_for_the_part_file_is_refused() {
    let files = one_file();
    let e = Engine::start(&files).await;
    let victim = e.dir.path().join("victim");
    std::fs::write(&victim, "untouched").unwrap();
    e.net.script("big.bin", &[Reply::HangAfter(8192)]);
    let id = e.create().await;
    e.wait_part(&id, "big.bin", 1).await;
    e.queue.pause(&id).unwrap();
    tokio::time::sleep(Duration::from_millis(150)).await;
    std::fs::remove_file(e.part_path(&id, "big.bin")).unwrap();
    symlink(&victim, e.part_path(&id, "big.bin")).unwrap();
    e.queue.resume(&id).unwrap();
    e.expect_error(&id, "invalid_path").await;
    assert_eq!(std::fs::read(&victim).unwrap(), b"untouched");
}

#[tokio::test]
async fn removal_does_not_follow_symlinks() {
    let e = Engine::start(&one_file()).await;
    let outside = e.dir.path().join("outside");
    std::fs::create_dir(&outside).unwrap();
    std::fs::write(outside.join("victim"), "x").unwrap();
    e.net.always("big.bin", Reply::HangAfter(8192));
    let id = e.create().await;
    e.wait_part(&id, "big.bin", 1).await;
    symlink(&outside, e.temp_dir(&id).join("link")).unwrap();
    e.queue.cancel(&id).unwrap();
    eventually("temp folder removed", || !e.temp_dir(&id).exists()).await;
    assert!(outside.join("victim").exists());
}

#[tokio::test]
async fn special_file_in_place_of_a_part_does_not_hang() {
    let e = Engine::start(&one_file()).await;
    e.net.script("big.bin", &[Reply::HangAfter(8192)]);
    let id = e.create().await;
    e.wait_part(&id, "big.bin", 1).await;
    e.queue.pause(&id).unwrap();
    tokio::time::sleep(Duration::from_millis(150)).await;
    let part = e.part_path(&id, "big.bin");
    std::fs::remove_file(&part).unwrap();
    let made = std::process::Command::new("mkfifo").arg(&part).status();
    assert!(made.unwrap().success());
    e.queue.resume(&id).unwrap();
    e.expect_error(&id, "invalid_path").await;
}

#[tokio::test]
async fn directory_in_place_of_a_model_file() {
    let e = Engine::start(&one_file()).await;
    std::fs::create_dir_all(e.final_path("big.bin")).unwrap();
    let id = e.create().await;
    e.expect_error(&id, "invalid_path").await;
}

fn storage_in(dir: &std::path::Path) -> Storage {
    Storage::new(vec![dir.to_owned()], limits(), None)
}

#[tokio::test]
async fn roots_must_be_below_an_allowed_root() {
    let dir = tempfile::tempdir().unwrap();
    let allowed = dir.path().join("allowed");
    let similar = dir.path().join("allowed-not");
    for d in [&allowed, &similar] {
        std::fs::create_dir(d).unwrap();
        std::fs::write(d.join(MARKER), "x").unwrap();
    }
    let s = storage_in(&allowed);
    let check = async |p: &std::path::Path| s.check_root(p.to_str().unwrap()).await;
    assert_eq!(check(&allowed).await.unwrap(), allowed.to_str().unwrap());
    assert_eq!(check(&similar).await, Err(StorageError::NotAllowed));
    let dots = format!("{}/../allowed-not", allowed.display());
    assert!(matches!(
        s.check_root(&dots).await,
        Err(StorageError::InvalidPath(_))
    ));
    assert!(matches!(
        s.check_root("models").await,
        Err(StorageError::InvalidPath(_))
    ));
    // A symlink below the allowed root that leads out of it.
    symlink(&similar, allowed.join("link")).unwrap();
    assert_eq!(
        check(&allowed.join("link")).await,
        Err(StorageError::NotAllowed)
    );
    let t = s.test(allowed.join("link").to_str().unwrap()).await;
    assert_eq!(t, Err(StorageError::NotAllowed));
    let i = s.initialize("/etc").await;
    assert_eq!(i, Err(StorageError::NotAllowed));
    assert_eq!(
        s.test("/does/not/exist").await,
        Err(StorageError::NotAllowed)
    );
    // An allowed root that is itself a symlink works.
    let alias = dir.path().join("alias");
    symlink(&allowed, &alias).unwrap();
    let s = storage_in(&alias);
    std::fs::create_dir(allowed.join("sub")).unwrap();
    std::fs::write(allowed.join("sub").join(MARKER), "x").unwrap();
    let sub = alias.join("sub");
    s.check_root(sub.to_str().unwrap()).await.unwrap();
}

#[tokio::test]
async fn root_that_becomes_a_symlink_out_fails_the_job() {
    let e = Engine::start(&one_file()).await;
    let outside = tempfile::tempdir().unwrap();
    std::fs::write(outside.path().join(MARKER), "x").unwrap();
    std::fs::remove_dir_all(e.root()).unwrap();
    symlink(outside.path(), e.root()).unwrap();
    let id = e.create().await;
    e.expect_error(&id, "path_not_allowed").await;
    assert_eq!(tree(outside.path()), [MARKER]);
}

#[tokio::test]
async fn test_and_initialize() {
    let dir = tempfile::tempdir().unwrap();
    // A test writes and syncs a file: not always quick on a busy disk.
    let s = Storage::new(vec![dir.path().to_owned()], patient_limits(), None);
    let root = dir.path().join("models");
    let path = root.to_str().unwrap();

    let t = s.test(path).await.unwrap();
    assert!(!t.exists && !t.writable && !t.initialized && t.message.is_some());
    assert!(matches!(
        s.initialize(path).await,
        Err(StorageError::InvalidPath(_))
    ));
    assert!(!root.exists(), "the folder must not be created");

    std::fs::create_dir(&root).unwrap();
    let t = s.test(path).await.unwrap();
    assert!(t.exists && t.writable && !t.initialized && t.message.is_none());
    assert!(t.free_bytes.unwrap() > 0 && t.total_bytes.unwrap() >= t.free_bytes.unwrap());
    assert!(!t.is_network);
    assert!(tree(&root).is_empty(), "a test leaves nothing behind");
    assert_eq!(s.check_root(path).await, Err(StorageError::NotInitialized));

    for _ in 0..2 {
        assert!(s.initialize(path).await.unwrap().initialized);
        assert_eq!(tree(&root), [MARKER]);
    }
    s.check_root(path).await.unwrap();

    // A folder named like the marker is not a marker.
    std::fs::remove_file(root.join(MARKER)).unwrap();
    std::fs::create_dir(root.join(MARKER)).unwrap();
    assert_eq!(s.check_root(path).await, Err(StorageError::NotInitialized));

    let before = tree(&root);
    for op in [FsOp::Write, FsOp::Sync, FsOp::Rename] {
        let faults = Faults::default();
        faults.fail(op, ENOSPC);
        let s = Storage::new(
            vec![dir.path().to_owned()],
            patient_limits(),
            Some(faults.hook()),
        );
        let t = s.test(path).await.unwrap();
        assert!(t.exists && !t.writable && t.message.is_some());
        assert_eq!(tree(&root), before, "a failed test leaves nothing behind");
    }
}

// ---- hanging storage ----

#[tokio::test]
async fn hung_write_is_shown_and_everything_stays_responsive() {
    let files: Vec<_> = (0..3)
        .map(|i| file(&format!("f{i}"), data(60_000, i), true))
        .collect();
    let e = Engine::start(&files).await;
    // Read the events while the job runs: on a slow machine the job makes more events than
    // the broadcast buffer holds, and a receiver that only reads at the end lags.
    let mut broadcast = e.queue.subscribe();
    let (forward, mut events) = tokio::sync::mpsc::unbounded_channel();
    tokio::spawn(async move {
        loop {
            let event = broadcast.recv().await;
            let closed = event.is_err();
            if forward.send(event).is_err() || closed {
                return;
            }
        }
    });
    for f in &files {
        e.net
            .always(&f.path, Reply::Slow(2048, Duration::from_millis(10)));
    }
    let id = e.create().await;
    e.wait_part(&id, "f0", 8192).await;
    e.faults.hang(FsOp::Write);
    let d = e
        .wait_job(&id, "storage_stalled", |d| {
            d.job.row.wait_reason == Some(WaitReason::StorageStalled)
        })
        .await;
    assert_eq!(d.job.row.state, JobState::Running);
    assert_eq!(e.queue.storage().state, StorageState::Stalled);

    // Nothing waits for the storage.
    let at = Instant::now();
    e.queue.list().unwrap();
    e.queue.get(&id).unwrap();
    e.queue.storage();
    e.net.set_model("org/new", &files);
    let second = e.create_model("org/new").await.job.row.id;
    e.queue.pause(&second).unwrap();
    assert!(at.elapsed() < Duration::from_millis(500));

    // The events come with the next progress tick.
    tokio::time::sleep(Duration::from_millis(200)).await;
    // The job continues when the write returns.
    e.faults.release();
    e.wait_job(&id, "no wait", |d| d.job.row.wait_reason.is_none())
        .await;
    e.wait(&id, JobState::Done).await;
    e.assert_files(&files);
    eventually("storage ok", || e.queue.storage().state == StorageState::Ok).await;

    let mut storage_states = Vec::new();
    let mut waits = Vec::new();
    // The event can come a moment after the state itself.
    let wait = Duration::from_secs(2);
    while storage_states.last() != Some(&StorageState::Ok) || !events.is_empty() {
        match tokio::time::timeout(wait, events.recv()).await {
            Ok(Some(Ok(Event::Storage(s)))) => storage_states.push(s.state),
            Ok(Some(Ok(Event::Job(d)))) if d.job.row.id == id => waits.push(d.job.row.wait_reason),
            Ok(Some(Ok(_))) => {}
            other => panic!("{other:?} after {storage_states:?}"),
        }
    }
    assert!(
        storage_states.contains(&StorageState::Stalled),
        "{storage_states:?}"
    );
    assert_eq!(storage_states.last(), Some(&StorageState::Ok));
    assert!(waits.contains(&Some(WaitReason::StorageStalled)));
    assert_eq!(waits.last(), Some(&None));
}

#[tokio::test]
async fn no_new_writes_while_one_hangs() {
    let files: Vec<_> = (0..3)
        .map(|i| file(&format!("f{i}"), data(200_000, i), true))
        .collect();
    let e = Engine::start(&files).await;
    // Only f0 reaches the storage at first; the others join after it hangs.
    e.net
        .always("f0", Reply::Slow(4096, Duration::from_millis(5)));
    for p in ["f1", "f2"] {
        e.net.always(p, Reply::HangAfter(0));
    }
    let id = e.create().await;
    e.wait_part(&id, "f0", 8192).await;
    e.faults.hang(FsOp::Write);
    e.wait_job(&id, "storage_stalled", |d| d.job.row.wait_reason.is_some())
        .await;
    assert_eq!(e.faults.waiting(), 1);
    // A second job on the same storage does not start while the first is paused
    // with its thread still stuck, and no thread joins the stuck one.
    e.queue.pause(&id).unwrap();
    e.net.set_model("org/new", &files);
    let second = e.create_model("org/new").await.job.row.id;
    let d = e
        .wait_job(&second, "storage_stalled", |d| {
            d.job.row.wait_reason.is_some()
        })
        .await;
    assert_eq!(d.job.row.state, JobState::Queued);
    assert_eq!(d.job.row.wait_reason, Some(WaitReason::StorageStalled));
    assert_eq!(e.faults.waiting(), 1);
    // Resumed while the old thread hangs: it must not get a second writer.
    e.queue.resume(&id).unwrap();
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert_eq!(e.faults.waiting(), 1);
    for f in &files {
        e.net.always(&f.path, Reply::Normal);
    }
    e.faults.release();
    e.wait(&id, JobState::Done).await;
    e.assert_files(&files);
    e.wait(&second, JobState::Done).await;
}

#[tokio::test]
async fn other_files_stop_writing_during_a_stall() {
    // The gate inside the storage threads: one file hangs in its sync, the others
    // have data ready but must not touch the storage.
    let files: Vec<_> = (0..3)
        .map(|i| file(&format!("f{i}"), data(400_000, i), true))
        .collect();
    let mut l = limits();
    l.sync_every = 8 * 4096;
    let e = Engine::start_with(&files, l).await;
    e.net.always("f0", Reply::Normal);
    for p in ["f1", "f2"] {
        // No sync for these before 32 KiB, so they keep writing when f0 hangs.
        e.net.always(p, Reply::Slow(64, Duration::from_millis(2)));
    }
    e.faults.hang(FsOp::Sync);
    let id = e.create().await;
    e.wait_job(&id, "storage_stalled", |d| d.job.row.wait_reason.is_some())
        .await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    let before = e.faults.count(FsOp::Write);
    tokio::time::sleep(Duration::from_millis(700)).await;
    assert_eq!(e.faults.count(FsOp::Write), before);
    e.net.always("f1", Reply::Normal);
    e.net.always("f2", Reply::Normal);
    e.faults.release();
    eventually("writes again", || e.faults.count(FsOp::Write) > before).await;
    e.queue.cancel(&id).unwrap();
}

#[tokio::test]
async fn pause_and_cancel_answer_while_a_write_hangs() {
    let e = Engine::start(&one_file()).await;
    e.net
        .always("big.bin", Reply::Slow(4096, Duration::from_millis(5)));
    let id = e.create().await;
    e.wait_part(&id, "big.bin", 8192).await;
    e.faults.hang(FsOp::Write);
    let faults = e.faults.clone();
    eventually("write hangs", || faults.waiting() > 0).await;
    let at = Instant::now();
    assert_eq!(e.queue.pause(&id).unwrap().row.state, JobState::Paused);
    e.queue.resume(&id).unwrap();
    assert_eq!(e.queue.cancel(&id).unwrap().row.state, JobState::Cancelled);
    e.queue.delete(&id).unwrap();
    assert!(at.elapsed() < Duration::from_millis(300));
    e.faults.release();
    eventually("temp folder removed", || !e.temp_dir(&id).exists()).await;
    assert!(!e.final_path("big.bin").exists());
}

#[tokio::test]
async fn cancel_during_a_hung_sync_does_not_place_the_file_later() {
    let e = Engine::start(&[file("f.bin", data(20_000, 1), true)]).await;
    e.faults.hang(FsOp::Sync);
    let id = e.create().await;
    let faults = e.faults.clone();
    eventually("sync hangs", || faults.waiting() > 0).await;
    e.queue.cancel(&id).unwrap();
    e.faults.release();
    // The engine runs on this thread: it cannot react while the storage goes on. The
    // storage thread must stop by itself, before the file is moved into place.
    std::thread::sleep(Duration::from_millis(300));
    eventually("temp folder removed", || !e.temp_dir(&id).exists()).await;
    assert!(!e.final_path("f.bin").exists());
}

#[tokio::test]
async fn pause_during_a_hung_sync_places_the_file_only_after_resume() {
    let files = [file("f.bin", data(20_000, 1), true)];
    let e = Engine::start(&files).await;
    e.faults.hang(FsOp::Sync);
    let id = e.create().await;
    let faults = e.faults.clone();
    eventually("sync hangs", || faults.waiting() > 0).await;
    e.queue.pause(&id).unwrap();
    e.faults.release();
    std::thread::sleep(Duration::from_millis(300));
    e.wait(&id, JobState::Paused).await;
    assert!(!e.final_path("f.bin").exists());
    assert_eq!(e.part_len(&id, "f.bin"), 20_000);
    let asked = e.net.all_cdn_seen().len();
    e.queue.resume(&id).unwrap();
    e.wait(&id, JobState::Done).await;
    e.assert_files(&files);
    // The complete part was kept: nothing was downloaded again.
    assert_eq!(e.net.all_cdn_seen().len(), asked);
}

#[tokio::test]
async fn hung_probes_do_not_pile_up_threads() {
    let e = Engine::start(&one_file()).await;
    let path = e.root().to_str().unwrap().to_owned();
    e.faults.hang(FsOp::OpenRoot);
    let faults = e.faults.clone();
    eventually("a probe hangs", || faults.waiting() > 0).await;
    let id = e.create().await;
    let d = e
        .wait_job(&id, "storage_stalled", |d| d.job.row.wait_reason.is_some())
        .await;
    assert_eq!(d.job.row.state, JobState::Queued);
    assert_eq!(d.job.row.wait_reason, Some(WaitReason::StorageStalled));
    eventually("stalled", || {
        e.queue.storage().state == StorageState::Stalled
    })
    .await;

    // Many callers: each gets an answer in time, and no thread is added.
    let ops = e.queue.storage_ops();
    let at = Instant::now();
    let calls = (0..20).map(|_| ops.test(&path));
    for r in futures_util::future::join_all(calls).await {
        assert_eq!(r, Err(StorageError::Stalled));
    }
    assert_eq!(ops.initialize(&path).await, Err(StorageError::Stalled));
    assert!(at.elapsed() < Duration::from_secs(2));
    assert_eq!(e.faults.waiting(), 1);
    // Another path is not blocked by the hung one, but the total is bounded too.
    let others = (0..40).map(|i| {
        let p = format!("{path}/x{i}");
        async move { ops.test(&p).await }
    });
    futures_util::future::join_all(others).await;
    assert!(e.faults.waiting() <= 16, "{}", e.faults.waiting());

    e.faults.release();
    e.wait(&id, JobState::Done).await;
    eventually("ok", || e.queue.storage().state == StorageState::Ok).await;
}

#[tokio::test]
async fn late_initialize_does_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let faults = Faults::default();
    let s = Storage::new(vec![dir.path().to_owned()], limits(), Some(faults.hook()));
    faults.hang(FsOp::OpenRoot);
    let path = dir.path().to_str().unwrap();
    assert_eq!(s.initialize(path).await, Err(StorageError::Stalled));
    faults.release();
    let f = faults.clone();
    eventually("the call returned", || f.count(FsOp::OpenRoot) > 0).await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(tree(dir.path()).is_empty());
}

#[tokio::test]
async fn late_test_writes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    for op in [FsOp::OpenRoot, FsOp::Write, FsOp::Sync, FsOp::Rename] {
        let faults = Faults::default();
        let mut l = limits();
        // Long enough to reach the call that hangs, also on a busy disk.
        l.probe_timeout = Duration::from_secs(3);
        let s = Storage::new(vec![dir.path().to_owned()], l, Some(faults.hook()));
        faults.hang(op);
        let path = dir.path().to_str().unwrap();
        let hangs = eventually("the call hangs", || faults.waiting() > 0);
        let (result, ()) = tokio::join!(s.test(path), hangs);
        assert_eq!(result, Err(StorageError::Stalled));
        // A test that hung before its first write has written nothing.
        let left = tree(dir.path()).len();
        assert_eq!(left, usize::from(matches!(op, FsOp::Sync | FsOp::Rename)));
        faults.release();
        eventually("the call returned", || faults.count(op) > 0).await;
        // Its own file goes away.
        eventually("nothing is left", || tree(dir.path()).is_empty()).await;
        tokio::time::sleep(Duration::from_millis(100)).await;
        if op == FsOp::OpenRoot {
            assert_eq!(faults.count(FsOp::Write), 0);
        }
        assert!(tree(dir.path()).is_empty());
    }
}

#[tokio::test]
async fn no_write_test_and_no_marker_on_a_stalled_storage() {
    // A busy disk may be slow for real: this is not about the probe timeout.
    let mut l = limits();
    l.probe_timeout = Duration::from_secs(10);
    let e = Engine::start_with(&one_file(), l).await;
    e.net
        .always("big.bin", Reply::Slow(4096, Duration::from_millis(10)));
    let id = e.create().await;
    e.wait_part(&id, "big.bin", 8192).await;
    e.faults.hang(FsOp::Write);
    e.wait_job(&id, "stalled", |d| {
        d.job.row.wait_reason == Some(WaitReason::StorageStalled)
    })
    .await;
    let root = e.root().to_str().unwrap().to_owned();
    let ops = e.queue.storage_ops();
    let t = ops.test(&root).await.unwrap();
    assert!(t.exists && t.initialized && !t.writable && t.message.is_some());
    e.remove_marker();
    assert_eq!(ops.initialize(&root).await, Err(StorageError::Stalled));
    assert!(!e.root().join(MARKER).exists());
    // Only the write of the job hangs.
    assert_eq!(e.faults.waiting(), 1);
    // Other folders are not affected.
    let other = e.dir.path().join("other");
    std::fs::create_dir(&other).unwrap();
    e.put_marker();
    e.faults.release();
    e.wait(&id, JobState::Done).await;
    assert!(ops.test(&root).await.unwrap().writable);
    assert!(ops.test(other.to_str().unwrap()).await.unwrap().writable);
}

#[test]
fn shutdown_is_bounded_while_the_storage_hangs() {
    for op in [FsOp::Write, FsOp::OpenRoot] {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let (e, id) = rt.block_on(async {
            let e = Engine::start(&one_file()).await;
            e.net
                .always("big.bin", Reply::Slow(4096, Duration::from_millis(5)));
            let id = e.create().await;
            e.wait_part(&id, "big.bin", 8192).await;
            e.faults.hang(op);
            let faults = e.faults.clone();
            eventually("a call hangs", || faults.waiting() > 0).await;
            let at = Instant::now();
            e.queue.shutdown().await;
            assert!(at.elapsed() < Duration::from_secs(1), "{:?}", at.elapsed());
            (e, id)
        });
        // A normal drop waits for blocking tasks of tokio: there must be none.
        let at = Instant::now();
        drop(rt);
        assert!(at.elapsed() < Duration::from_secs(1), "{:?}", at.elapsed());
        assert_eq!(e.db.get_job(&id).unwrap().unwrap().state, JobState::Queued);
        assert!(e.faults.waiting() > 0);
        e.faults.release();
    }
}

#[tokio::test]
async fn slow_but_moving_storage_is_not_stalled() {
    // Hashing a large part takes longer than the limit but makes progress.
    let files = vec![file("f.bin", data(80_000_000, 1), true)];
    // Well below the time of the hash, also on a fast CPU (GitHub runners hash this in about
    // 0.9 s), and far above the time of one 1 MiB step of the hash.
    let stall = Duration::from_millis(400);
    let mut l = limits();
    l.write_stall = stall;
    l.write_buffer = 1 << 20;
    l.sync_every = 1 << 30;
    let e = Engine::start_with(&files, Limits { ..l }).await;
    std::fs::create_dir_all(e.root().join(MODEL)).unwrap();
    std::fs::write(e.final_path("f.bin"), &files[0].data).unwrap();
    // On the disk before the start, so that nothing else is slow.
    let stored = std::fs::File::open(e.final_path("f.bin")).unwrap();
    stored.sync_all().unwrap();
    let id = e.create().await;
    let start = Instant::now();
    let hashed = || e.faults.count(FsOp::SyncDir) > 0;
    while !hashed() {
        let wait = e.queue.get(&id).unwrap().job.row.wait_reason;
        // The folder sync after the hash may really be slow.
        if !hashed() {
            assert_eq!(wait, None);
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    let took = start.elapsed();
    assert!(took > stall, "too fast to prove it: {took:?}");
    e.wait(&id, JobState::Done).await;
}
