//! A database that hangs: nothing else may wait for it.

use std::time::{Duration, Instant};

use futures_util::poll;
use hgds_server::db::JobState;
use tokio::runtime::Runtime;

use crate::support::*;

#[test]
fn shutdown_is_bounded_while_the_database_hangs() {
    let mut l = limits();
    l.shutdown = Duration::from_millis(300);
    let (rt, engine) = (Runtime::new().unwrap(), Runtime::new().unwrap());
    let (e, id) = rt.block_on(async {
        let e = Engine::start_on(&one_file(), l, engine.handle()).await;
        e.net.script("big.bin", &[Reply::HangAfter(40_000)]);
        let id = e.create().await;
        e.wait_part(&id, "big.bin", 8192).await;
        e.gate.hang();
        let at = Instant::now();
        e.queue.shutdown().await;
        assert!(at.elapsed() < Duration::from_secs(1), "{:?}", at.elapsed());
        // It was the database that the engine waited for.
        assert_eq!(e.gate.waiting(), 1);
        (e, id)
    });
    e.gate.release();
    engine.shutdown_timeout(Duration::from_secs(10));
    // The next start repairs what could not be saved.
    rt.block_on(async {
        let mut e = e;
        e.start_again();
        e.wait(&id, JobState::Done).await;
        e.assert_files(&one_file());
        assert!(e.net.cdn_seen("big.bin").last().unwrap().range.is_some());
        e.queue.shutdown().await;
    });
}

/// The test runs on one thread. If any call blocked it, nothing below would work.
#[tokio::test]
async fn callers_do_not_block_their_thread() {
    let engine = Runtime::new().unwrap();
    let e = Engine::start_on(&one_file(), limits(), engine.handle()).await;
    e.net
        .always("big.bin", Reply::Slow(1000, Duration::from_millis(20)));
    let id = e.create().await;
    e.wait(&id, JobState::Running).await;
    e.gate.hang();
    let (q, i) = (e.queue.clone(), id.clone());
    let calls = tokio::spawn(async move {
        let paused = q.run(move |q| q.pause(&i)).await;
        let listed = q.run(|q| q.list()).await;
        (
            paused.unwrap().row.state,
            listed.unwrap().len(),
            q.refresh_storage().await.unwrap(),
        )
    });
    eventually("the database hangs", || e.gate.waiting() > 0).await;
    let at = Instant::now();
    for _ in 0..20 {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(at.elapsed() < Duration::from_secs(1), "{:?}", at.elapsed());
    assert!(!calls.is_finished());
    e.gate.release();
    let (state, jobs, _) = calls.await.unwrap();
    assert_eq!((state, jobs), (JobState::Paused, 1));
    e.queue.shutdown().await;
    engine.shutdown_background();
}

#[tokio::test]
async fn a_call_that_nobody_waits_for_still_runs_completely() {
    let engine = Runtime::new().unwrap();
    let e = Engine::start_on(&one_file(), limits(), engine.handle()).await;
    e.net
        .always("big.bin", Reply::Slow(500, Duration::from_millis(20)));
    let id = e.create().await;
    e.wait_part(&id, "big.bin", 1).await;
    e.gate.hang();
    {
        // The client sends the pause and goes away.
        let i = id.clone();
        let call = std::pin::pin!(e.queue.run(move |q| q.pause(&i)));
        assert!(poll!(call).is_pending());
    }
    e.gate.release();
    e.wait(&id, JobState::Paused).await;
    // Not only the state changed: the download stopped too.
    tokio::time::sleep(Duration::from_millis(200)).await;
    let len = e.part_len(&id, "big.bin");
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(e.part_len(&id, "big.bin"), len);
    e.queue.shutdown().await;
    engine.shutdown_background();
}

#[tokio::test]
async fn a_call_that_panics_does_not_end_the_others() {
    let e = Engine::start(&one_file()).await;
    let broken = e.queue.run(|_| -> Result<(), _> { panic!("on purpose") });
    assert!(broken.await.is_err());
    assert!(e.queue.run(|q| q.list()).await.unwrap().is_empty());
}
