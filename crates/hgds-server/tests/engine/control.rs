//! Queue order, user actions and events.

use std::time::{Duration, Instant};

use hgds_server::api::ErrorCode;
use hgds_server::db::{FileState, JobState, WaitReason};
use hgds_server::queue::Event;

use crate::support::*;

#[tokio::test]
async fn one_job_at_a_time_oldest_first() {
    let e = Engine::start(&one_file()).await;
    e.net.set_model("org/second", &one_file());
    e.net.set_model("org/third", &one_file());
    e.net.always("big.bin", Reply::HangAfter(5000));
    let a = e.create().await;
    let b = e.create_model("org/second").await.job.row.id;
    let c = e.create_model("org/third").await.job.row.id;
    e.wait_part(&a, "big.bin", 1).await;
    tokio::time::sleep(Duration::from_millis(150)).await;
    let state = |id: &str| e.queue.get(id).unwrap().job.row.state;
    assert_eq!(state(&b), JobState::Queued);
    assert_eq!(state(&c), JobState::Queued);
    let ids: Vec<_> = e
        .queue
        .list()
        .unwrap()
        .into_iter()
        .map(|j| j.row.id)
        .collect();
    assert_eq!(ids, [c.clone(), b.clone(), a.clone()]);
    e.queue.pause(&a).unwrap();
    e.wait(&b, JobState::Running).await;
    assert_eq!(state(&c), JobState::Queued);
    e.net.always("big.bin", Reply::Normal);
    e.queue.cancel(&b).unwrap();
    e.wait(&c, JobState::Done).await;
    e.queue.resume(&a).unwrap();
    e.wait(&a, JobState::Done).await;
}

#[tokio::test]
async fn pause_keeps_bytes_and_resume_continues() {
    let files = one_file();
    let e = Engine::start(&files).await;
    e.net.script("big.bin", &[Reply::HangAfter(40_000)]);
    let id = e.create().await;
    e.wait_part(&id, "big.bin", 20_000).await;
    let job = e.queue.pause(&id).unwrap();
    assert_eq!(job.row.state, JobState::Paused);
    assert_eq!(job.speed_bps, 0);
    // Wait for the worker to end: the CDN loses its connection.
    let active = e.net.active.clone();
    eventually("connection closed", || {
        active.load(std::sync::atomic::Ordering::SeqCst) == 0
    })
    .await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    let kept = e.part_len(&id, "big.bin");
    assert!(kept >= 20_000);
    // The saved progress is what really is in the part.
    let row = e.db.get_job(&id).unwrap().unwrap();
    assert!(row.done_bytes >= 20_000 && row.done_bytes as u64 <= kept);

    e.queue.resume(&id).unwrap();
    e.wait(&id, JobState::Done).await;
    e.assert_files(&files);
    let seen = e.net.cdn_seen("big.bin");
    assert_eq!(seen.len(), 2);
    assert_eq!(seen[1].range.as_deref(), Some(&*format!("bytes={kept}-")));
}

#[tokio::test]
async fn cancel_removes_only_its_own_temp_folder() {
    let e = Engine::start(&one_file()).await;
    let other = e.root().join(".hgds/other-job");
    std::fs::create_dir_all(&other).unwrap();
    std::fs::write(other.join("keep.part"), "x").unwrap();
    e.net.always("big.bin", Reply::HangAfter(40_000));
    let id = e.create().await;
    e.wait_part(&id, "big.bin", 1).await;
    let job = e.queue.cancel(&id).unwrap();
    assert_eq!(job.row.state, JobState::Cancelled);
    eventually("temp folder removed", || !e.temp_dir(&id).exists()).await;
    assert!(other.join("keep.part").exists());
    assert!(e.root().join(".hgds-root").exists());
    // And nothing brings it back.
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(!e.temp_dir(&id).exists());
    assert!(e.db.pending_cleanups().unwrap().is_empty());
}

#[tokio::test]
async fn cancel_removal_waits_for_the_storage_thread() {
    use hgds_server::storage::FsOp;
    let e = Engine::start(&one_file()).await;
    e.net
        .always("big.bin", Reply::Slow(4096, Duration::from_millis(5)));
    let id = e.create().await;
    e.wait_part(&id, "big.bin", 8192).await;
    e.faults.hang(FsOp::Write);
    let faults = e.faults.clone();
    eventually("write hangs", || faults.waiting() > 0).await;
    e.queue.cancel(&id).unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;
    // The write is still in progress, so its folder must not go away under it.
    assert_eq!(e.faults.count(FsOp::Remove), 0);
    assert!(e.temp_dir(&id).exists());
    e.faults.release();
    eventually("temp folder removed", || !e.temp_dir(&id).exists()).await;
}

#[tokio::test]
async fn cleanup_survives_a_restart() {
    use hgds_server::storage::FsOp;
    let mut e = Engine::start(&one_file()).await;
    e.net.always("big.bin", Reply::HangAfter(40_000));
    let id = e.create().await;
    e.wait_part(&id, "big.bin", 1).await;
    e.faults.fail(FsOp::Remove, 5);
    e.queue.cancel(&id).unwrap();
    e.queue.delete(&id).unwrap();
    let faults = e.faults.clone();
    eventually("a removal try", || faults.count(FsOp::Remove) > 0).await;
    e.queue.shutdown().await;
    assert!(e.temp_dir(&id).exists());
    e.faults.heal();
    e.start_again();
    eventually("temp folder removed", || !e.temp_dir(&id).exists()).await;
}

#[tokio::test]
async fn pause_and_cancel_interrupt_waits() {
    // A wait for the Hub.
    let e = Engine::start_with(
        &one_file(),
        hgds_server::storage::Limits {
            rate_limit_max: Duration::from_secs(600),
            ..limits()
        },
    )
    .await;
    e.net.always("big.bin", Reply::Limited(600));
    let id = e.create().await;
    let limited = |d: &hgds_server::queue::JobDetail| {
        d.job.row.wait_reason == Some(WaitReason::HfRateLimited)
    };
    e.wait_job(&id, "rate limited", limited).await;
    let at = Instant::now();
    assert_eq!(e.queue.pause(&id).unwrap().row.wait_reason, None);
    e.queue.resume(&id).unwrap();
    e.wait_job(&id, "rate limited again", limited).await;
    e.queue.cancel(&id).unwrap();
    eventually("temp folder removed", || !e.temp_dir(&id).exists()).await;
    assert!(at.elapsed() < Duration::from_secs(5));

    // A wait for the storage, and a shutdown during a wait.
    e.net.always("big.bin", Reply::Normal);
    e.remove_marker();
    let id = e.create().await;
    e.wait_job(&id, "storage wait", |d| {
        d.job.row.wait_reason == Some(WaitReason::StorageUnavailable)
    })
    .await;
    let paused = e.queue.pause(&id).unwrap();
    assert_eq!(paused.row.state, JobState::Paused);
    assert_eq!(paused.row.wait_reason, None);
    tokio::time::sleep(Duration::from_millis(250)).await;
    assert_eq!(e.queue.get(&id).unwrap().job.row.wait_reason, None);
    e.queue.resume(&id).unwrap();
    e.wait_job(&id, "storage wait", |d| d.job.row.wait_reason.is_some())
        .await;
    assert_eq!(e.queue.cancel(&id).unwrap().row.state, JobState::Cancelled);

    e.put_marker();
    e.net.always("big.bin", Reply::Limited(600));
    let id = e.create().await;
    e.wait_job(&id, "rate limited", limited).await;
    let at = Instant::now();
    e.queue.shutdown().await;
    assert!(at.elapsed() < Duration::from_secs(1));
    // A clean stop leaves the job ready to continue.
    assert_eq!(e.db.get_job(&id).unwrap().unwrap().state, JobState::Queued);
}

#[tokio::test]
async fn actions_are_refused_in_the_wrong_state() {
    let e = Engine::start(&one_file()).await;
    e.net.always("big.bin", Reply::HangAfter(100));
    let id = e.create().await;
    e.wait(&id, JobState::Running).await;
    let wrong = ErrorCode::InvalidState;
    let q = &e.queue;
    assert_eq!(q.resume(&id).unwrap_err().code, wrong);
    assert_eq!(q.retry(&id).unwrap_err().code, wrong);
    assert_eq!(q.delete(&id).unwrap_err().code, wrong);
    q.pause(&id).unwrap();
    assert_eq!(q.pause(&id).unwrap_err().code, wrong);
    assert_eq!(q.delete(&id).unwrap_err().code, wrong);
    q.cancel(&id).unwrap();
    assert_eq!(q.cancel(&id).unwrap_err().code, wrong);
    assert_eq!(q.resume(&id).unwrap_err().code, wrong);
    q.delete(&id).unwrap();
    for err in [
        q.get(&id).unwrap_err(),
        q.pause(&id).unwrap_err(),
        q.delete(&id).unwrap_err(),
    ] {
        assert_eq!(err.code, ErrorCode::NotFound);
    }
}

#[tokio::test]
async fn delete_keeps_model_files() {
    let files = one_file();
    let e = Engine::start(&files).await;
    let id = e.create().await;
    e.wait(&id, JobState::Done).await;
    let mut events = e.queue.subscribe();
    e.queue.delete(&id).unwrap();
    assert!(e.queue.list().unwrap().is_empty());
    e.assert_files(&files);
    let removed = loop {
        if let Event::JobRemoved(r) = events.recv().await.unwrap() {
            break r;
        }
    };
    assert_eq!(removed, id);

    // A failed job: its part goes away, the finished file stays.
    let mut two = files.clone();
    two.push(file("z.bin", data(50_000, 5), true));
    e.net.set_model(MODEL, &two);
    e.net.script("z.bin", &[Reply::DropAfter(20_000)]);
    e.net.always("z.bin", Reply::Status(403));
    let id = e.create().await;
    e.expect_error(&id, "hf_forbidden").await;
    assert!(e.part_len(&id, "z.bin") > 0);
    e.queue.delete(&id).unwrap();
    eventually("temp folder removed", || !e.temp_dir(&id).exists()).await;
    e.assert_files(&files);
}

#[tokio::test]
async fn pause_resume_cancel_races() {
    let files: Vec<_> = (0..6)
        .map(|i| file(&format!("f{i}"), data(30_000, i), true))
        .collect();
    let e = Engine::start(&files).await;
    for f in &files {
        e.net
            .always(&f.path, Reply::Slow(1500, Duration::from_millis(2)));
    }
    for round in 0..12u64 {
        let id = e.create().await;
        // Several callers at once, at different moments.
        let tasks: Vec<_> = (0..4u64)
            .map(|t| {
                let (q, id) = (e.queue.clone(), id.clone());
                tokio::spawn(async move {
                    for n in 0..10 {
                        let _ = if (t + n) % 2 == 0 {
                            q.pause(&id)
                        } else {
                            q.resume(&id)
                        };
                        tokio::time::sleep(Duration::from_millis((round * 3 + t * 5) % 17)).await;
                    }
                })
            })
            .collect();
        for t in tasks {
            t.await.unwrap();
        }
        if round % 3 == 0 {
            let cancelled = e.queue.cancel(&id).is_ok();
            let state = e.queue.get(&id).unwrap().job.row.state;
            assert!(cancelled && state == JobState::Cancelled || state == JobState::Done);
            eventually("temp folder removed", || !e.temp_dir(&id).exists()).await;
            std::fs::remove_dir_all(e.root().join(MODEL)).ok();
        } else {
            let _ = e.queue.resume(&id);
            e.wait(&id, JobState::Done).await;
            e.assert_files(&files);
            std::fs::remove_dir_all(e.root().join(MODEL)).unwrap();
        }
        assert!(
            !e.db
                .list_jobs()
                .unwrap()
                .iter()
                .any(|j| j.state == JobState::Running)
        );
    }
}

/// Callers on real threads, at moments that no single thread can produce.
#[tokio::test(flavor = "multi_thread", worker_threads = 6)]
async fn pause_resume_cancel_races_on_many_threads() {
    let files: Vec<_> = (0..6)
        .map(|i| file(&format!("f{i}"), data(30_000, i), true))
        .collect();
    let e = Engine::start(&files).await;
    for f in &files {
        e.net
            .always(&f.path, Reply::Slow(1500, Duration::from_millis(1)));
    }
    for round in 0..12u64 {
        let id = e.create().await;
        let tasks: Vec<_> = (0..6u64)
            .map(|t| {
                let (q, id) = (e.queue.clone(), id.clone());
                tokio::spawn(async move {
                    for n in 0..20 {
                        let _ = if (t + n) % 2 == 0 {
                            q.pause(&id)
                        } else {
                            q.resume(&id)
                        };
                        let micros = (round * 137 + t * 331 + n * 53) % 4000;
                        tokio::time::sleep(Duration::from_micros(micros)).await;
                    }
                    // Some rounds end with a cancel, half of them while others still act.
                    if t == 5 && round % 3 == 0 {
                        let _ = q.cancel(&id);
                        if round % 6 == 0 {
                            let _ = q.delete(&id);
                        }
                    }
                })
            })
            .collect();
        for t in tasks {
            t.await.unwrap();
        }
        if round % 3 == 0 {
            eventually("cleanup done", || {
                e.db.pending_cleanups().unwrap().is_empty()
            })
            .await;
            // From now on no late thread makes the folder again.
            assert!(!e.temp_dir(&id).exists());
            tokio::time::sleep(Duration::from_millis(100)).await;
            assert!(!e.temp_dir(&id).exists());
            let _ = std::fs::remove_dir_all(e.root().join(MODEL));
        } else {
            // Paused at any moment of the start, the job really stands still.
            for n in 0..4 {
                let _ = e.queue.resume(&id);
                let micros = (round * 211 + n * 977) % 5000;
                std::thread::sleep(Duration::from_micros(micros));
                if e.queue.pause(&id).is_err() {
                    break; // done
                }
                tokio::time::sleep(Duration::from_millis(60)).await;
                let bytes = || e.queue.get(&id).unwrap().job.row.done_bytes;
                let before = bytes();
                tokio::time::sleep(Duration::from_millis(40)).await;
                assert_eq!(bytes(), before, "a paused job goes on");
            }
            let _ = e.queue.resume(&id);
            e.wait(&id, JobState::Done).await;
            e.assert_files(&files);
            eventually("temp folder removed", || !e.temp_dir(&id).exists()).await;
            std::fs::remove_dir_all(e.root().join(MODEL)).unwrap();
        }
        let jobs = e.db.list_jobs().unwrap();
        assert!(!jobs.iter().any(|j| j.state == JobState::Running));
    }
    // Three files at once; a second run of a job would add to that. The fake CDN
    // notices a closed connection a little late.
    let peak = e.net.peak.load(std::sync::atomic::Ordering::SeqCst);
    assert!(peak <= 12, "{peak}");
}

#[tokio::test]
async fn a_failing_cleanup_is_not_tried_more_often_because_of_another_one() {
    use hgds_server::storage::FsOp;
    let e = Engine::start(&one_file()).await;
    // A cancelled job on a storage that is gone.
    let other = e.dir.path().join("other");
    std::fs::create_dir(&other).unwrap();
    let other = other.to_str().unwrap().to_owned();
    e.db.set_download_path(&other).unwrap();
    e.net.set_model("org/b", &one_file());
    let b = e.create_model("org/b").await.job.row.id;
    e.queue.cancel(&b).unwrap();
    e.db.set_download_path(e.root().to_str().unwrap()).unwrap();
    // Another cancelled job whose thread hangs: its removal is polled all the time.
    e.net
        .always("big.bin", Reply::Slow(4096, Duration::from_millis(10)));
    let a = e.create().await;
    e.wait_part(&a, "big.bin", 8192).await;
    e.faults.hang(FsOp::Write);
    eventually("write hangs", || e.faults.waiting() > 0).await;
    e.queue.cancel(&a).unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;
    let tries = || e.faults.count_at(FsOp::OpenRoot, &other);
    let before = tries();
    tokio::time::sleep(Duration::from_secs(2)).await;
    // One try per 200 ms (twice `storage_retry`), not one per 100 ms.
    let more = tries() - before;
    assert!((2..=11).contains(&more), "{more} tries in 2 s");
    e.faults.release();
    eventually("temp folder removed", || !e.temp_dir(&a).exists()).await;
}

#[tokio::test]
async fn progress_events_are_throttled_and_state_changes_are_not() {
    let mut l = limits();
    l.progress_interval = Duration::from_millis(500);
    l.write_buffer = 500;
    let files = vec![file("big.bin", data(60_000, 1), true)];
    let e = Engine::start_with(&files, l).await;
    e.net
        .always("big.bin", Reply::Slow(500, Duration::from_millis(15)));
    let mut events = e.queue.subscribe();
    let id = e.create().await;
    e.wait(&id, JobState::Running).await;
    let start = Instant::now();
    e.wait(&id, JobState::Done).await;
    let took = start.elapsed().as_secs_f64();
    assert!(took > 1.2, "{took}");

    let mut running = Vec::new();
    let mut states = Vec::new();
    tokio::time::sleep(Duration::from_millis(50)).await;
    while let Ok(ev) = events.try_recv() {
        if let Event::Job(d) = ev {
            if d.job.row.state == JobState::Running {
                running.push(d.job.row.done_bytes);
            }
            if states.last() != Some(&d.job.row.state) {
                states.push(d.job.row.state);
            }
        }
    }
    assert_eq!(
        states,
        [JobState::Queued, JobState::Running, JobState::Done]
    );
    // One for the start, then at most two per second, though ~120 writes happened.
    assert!(running.len() >= 3, "{running:?}");
    assert!(
        running.len() as f64 <= took * 2.0 + 2.0,
        "{running:?} in {took}"
    );
    assert!(running.is_sorted());

    // A pause is reported at once, not with the next progress event.
    e.net.set_model("org/two", &files);
    e.net.always("big.bin", Reply::HangAfter(100));
    let id = e.create_model("org/two").await.job.row.id;
    e.wait(&id, JobState::Running).await;
    while events.try_recv().is_ok() {}
    e.queue.pause(&id).unwrap();
    let Ok(Event::Job(d)) = events.try_recv() else {
        panic!("no event");
    };
    assert_eq!(d.job.row.state, JobState::Paused);
}

#[tokio::test]
async fn speed_counts_only_received_bytes() {
    let size = 60_000;
    let files = vec![
        file("a-skip.bin", data(3_000_000, 2), true),
        file("big.bin", data(size, 1), true),
    ];
    let mut l = limits();
    l.write_buffer = 1000;
    let e = Engine::start_with(&files, l).await;
    std::fs::create_dir_all(e.root().join(MODEL)).unwrap();
    std::fs::write(e.final_path("a-skip.bin"), &files[0].data).unwrap();
    // 1000 bytes per 20 ms = 50 kB/s at most.
    e.net
        .always("big.bin", Reply::Slow(1000, Duration::from_millis(20)));
    let id = e.create().await;
    let mut top = 0;
    let mut saw_eta = false;
    loop {
        let j = e.queue.get(&id).unwrap().job;
        if j.row.state == JobState::Done {
            break;
        }
        top = top.max(j.speed_bps);
        saw_eta |= j.eta_seconds.is_some();
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    assert!(top > 5_000 && top < 150_000, "{top}");
    assert!(saw_eta);
}

#[tokio::test]
async fn event_and_status_shapes_match_the_contract() {
    let e = Engine::start(&one_file()).await;
    e.net.always("big.bin", Reply::HangAfter(100));
    let d = e.create_model(MODEL).await;
    let keys = |v: &serde_json::Value| {
        let mut k: Vec<_> = v.as_object().unwrap().keys().cloned().collect();
        k.sort();
        k.join(" ")
    };
    let v = serde_json::to_value(&d).unwrap();
    assert_eq!(
        keys(&v),
        "commit created_at destination done_bytes error eta_seconds file_count files files_done \
         finished_at id kind model_id parquet_count revision root speed_bps started_at state total_bytes \
         wait_reason"
    );
    assert_eq!(keys(&v["files"][0]), "done_bytes error path size state");
    let status = e.queue.refresh_storage().await.unwrap();
    let v = serde_json::to_value(&status).unwrap();
    assert_eq!(
        keys(&v),
        "free_bytes message path reserve_bytes state total_bytes"
    );
    assert_eq!(v["state"], "ok");
}

/// A stop ends the storage calls of the job at once, and those calls end with an
/// error. That error belongs to the stop: the job is not failed, and no file is.
/// Many small files keep the engine busy with finished files, as when it was seen.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_stop_is_never_taken_for_a_storage_failure() {
    let files: Vec<_> = (0..600)
        .map(|i| file(&format!("d{:03}/f.bin", i), data(300 + i % 50, i), true))
        .collect();
    for round in 0..12u64 {
        let e = Engine::start_with(&files, patient_limits()).await;
        e.db.set_parallel_files(8).unwrap();
        let id = e.create().await;
        let at = 10 + 5 * round as i64;
        e.wait_job(&id, "files done", |d| d.job.row.files_done >= at)
            .await;
        let paused = round % 2 == 0;
        if paused {
            e.queue.pause(&id).unwrap();
        }
        // Returns when the run of the job has ended and written its outcome.
        e.queue.shutdown().await;
        let d = e.queue.get(&id).unwrap();
        let want = if paused {
            JobState::Paused
        } else {
            JobState::Queued
        };
        assert_eq!(
            d.job.row.state, want,
            "round {round}: {:?}",
            d.job.row.error
        );
        assert_eq!(d.job.row.error, None, "round {round}");
        for f in &d.files {
            assert_ne!(f.state, FileState::Failed, "round {round}: {:?}", f.error);
        }
    }
}
