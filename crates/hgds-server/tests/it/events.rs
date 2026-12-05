//! `GET /api/events`: the snapshot, the events, reconnects, lag and the end of a stream.

use std::collections::BTreeSet;
use std::time::{Duration, Instant};

use futures_util::{Stream, StreamExt, poll};
use hgds_server::events::{Message, PING_INTERVAL, feed};
use hgds_server::queue::Queue;
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;

use crate::api_app::{Api, Options, status_json};
use crate::support::{MODEL, Reply, one_file};

/// A reader of an event stream.
struct Sse {
    resp: reqwest::Response,
    buf: String,
}

impl Sse {
    async fn open(api: &Api) -> Self {
        let resp = api.get("/api/events").await;
        assert_eq!(resp.status(), 200);
        Self {
            resp,
            buf: String::new(),
        }
    }

    /// The next event (`:` comments are skipped); `None` when the stream has ended.
    async fn next(&mut self) -> Option<(String, Value)> {
        loop {
            if let Some(end) = self.buf.find("\n\n") {
                let frame: String = self.buf.drain(..end + 2).collect();
                let mut name = None;
                let mut data = String::new();
                for line in frame.lines() {
                    if let Some(v) = line.strip_prefix("event:") {
                        name = Some(v.trim().to_owned());
                    } else if let Some(v) = line.strip_prefix("data:") {
                        data.push_str(v.strip_prefix(' ').unwrap_or(v));
                    }
                }
                match name {
                    Some(name) => {
                        let value = serde_json::from_str(&data).expect("event data is JSON");
                        return Some((name, value));
                    }
                    None => continue, // a comment
                }
            }
            match self.resp.chunk().await {
                Ok(Some(chunk)) => self.buf.push_str(std::str::from_utf8(&chunk).unwrap()),
                Ok(None) | Err(_) => return None,
            }
        }
    }

    async fn next_within(&mut self, what: &str, limit: Duration) -> (String, Value) {
        tokio::time::timeout(limit, self.next())
            .await
            .unwrap_or_else(|_| panic!("no event: {what}"))
            .unwrap_or_else(|| panic!("the stream ended: {what}"))
    }

    /// Reads events until one fits.
    async fn until(&mut self, what: &str, fits: impl Fn(&str, &Value) -> bool) -> Value {
        let end = Instant::now() + Duration::from_secs(15);
        loop {
            let left = end.saturating_duration_since(Instant::now());
            let (name, data) = self.next_within(what, left).await;
            if fits(&name, &data) {
                return data;
            }
        }
    }

    /// The stream ends within the time.
    async fn ends_within(&mut self, limit: Duration) {
        let start = Instant::now();
        let end = tokio::time::timeout(limit, async { while self.next().await.is_some() {} }).await;
        assert!(end.is_ok(), "the stream did not end within {limit:?}");
        assert!(start.elapsed() <= limit);
    }
}

fn job_ids(snapshot: &Value) -> BTreeSet<String> {
    snapshot["jobs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|j| j["id"].as_str().unwrap().to_owned())
        .collect()
}

#[tokio::test]
async fn the_snapshot_comes_first_with_the_right_headers() {
    let api = Api::start().await;
    api.ready().await;
    api.net.always("big.bin", Reply::HangAfter(5000));
    let id = api.create_job(MODEL).await;

    let resp = api.get("/api/events").await;
    assert_eq!(resp.status(), 200);
    let h = resp.headers();
    assert!(
        h["content-type"]
            .to_str()
            .unwrap()
            .starts_with("text/event-stream")
    );
    assert_eq!(h["cache-control"], "no-store");
    assert_eq!(h["x-accel-buffering"], "no");
    assert_eq!(h["x-content-type-options"], "nosniff");
    assert!(h.get("content-length").is_none());

    let mut sse = Sse {
        resp,
        buf: String::new(),
    };
    let (name, snapshot) = sse
        .next_within("the snapshot", Duration::from_secs(5))
        .await;
    assert_eq!(name, "snapshot");
    assert_eq!(
        snapshot
            .as_object()
            .unwrap()
            .keys()
            .collect::<BTreeSet<_>>(),
        BTreeSet::from([&"jobs".to_owned(), &"storage".to_owned()])
    );
    assert_eq!(job_ids(&snapshot), BTreeSet::from([id.clone()]));
    let (_, list) = status_json(api.get("/api/jobs").await).await;
    // Same shape as `GET /api/jobs` (live numbers may differ).
    assert_eq!(
        snapshot["jobs"][0]
            .as_object()
            .unwrap()
            .keys()
            .collect::<Vec<_>>(),
        list["jobs"][0]
            .as_object()
            .unwrap()
            .keys()
            .collect::<Vec<_>>()
    );
    // Free space is live: other programs change it between the two reads.
    let (_, mut storage) = status_json(api.get("/api/storage").await).await;
    let mut seen = snapshot["storage"].clone();
    for value in [&mut seen, &mut storage] {
        assert!(value["free_bytes"].is_u64());
        value["free_bytes"] = serde_json::Value::Null;
    }
    assert_eq!(seen, storage);
}

#[tokio::test]
async fn job_changes_arrive_as_events() {
    let api = Api::start().await;
    api.ready().await;
    let mut sse = Sse::open(&api).await;
    let (name, snapshot) = sse.next_within("snapshot", Duration::from_secs(5)).await;
    assert_eq!(name, "snapshot");
    assert!(job_ids(&snapshot).is_empty());

    let id = api.create_job(MODEL).await;
    let created = sse
        .until("the job is created", |n, d| n == "job" && d["id"] == id)
        .await;
    // A `job` event is a whole JobDetail.
    assert!(created["files"].is_array());
    assert_eq!(created["model_id"], MODEL);
    let done = sse
        .until("the job is done", |n, d| {
            n == "job" && d["id"] == id && d["state"] == "done"
        })
        .await;
    assert_eq!(done["done_bytes"], 100_000);
    assert_eq!(done["files"][0]["state"], "done");

    assert_eq!(api.delete(&format!("/api/jobs/{id}")).await.status(), 204);
    let removed = sse
        .until("the job is removed", |n, _| n == "job_removed")
        .await;
    assert_eq!(removed, json!({"id": id}));
}

#[tokio::test]
async fn actions_are_events() {
    let api = Api::start().await;
    api.ready().await;
    api.net.always("big.bin", Reply::HangAfter(5000));
    let id = api.create_job(MODEL).await;
    api.wait_state(&id, "running").await;
    let mut sse = Sse::open(&api).await;
    sse.next_within("snapshot", Duration::from_secs(5)).await;
    api.post(&format!("/api/jobs/{id}/pause"), json!({})).await;
    sse.until("paused", |n, d| {
        n == "job" && d["id"] == id && d["state"] == "paused"
    })
    .await;
    api.post(&format!("/api/jobs/{id}/cancel"), json!({})).await;
    sse.until("cancelled", |n, d| {
        n == "job" && d["id"] == id && d["state"] == "cancelled"
    })
    .await;
}

#[tokio::test]
async fn storage_changes_arrive_as_events() {
    let api = Api::start().await;
    let mut sse = Sse::open(&api).await;
    let (_, snapshot) = sse.next_within("snapshot", Duration::from_secs(5)).await;
    assert_eq!(snapshot["storage"]["state"], "not_configured");
    let root = api.ready().await;
    let storage = sse
        .until("storage ok", |n, d| n == "storage" && d["state"] == "ok")
        .await;
    assert_eq!(storage["path"], root);
    assert!(storage["free_bytes"].as_u64().is_some());
    // The marker goes away.
    std::fs::remove_file(std::path::Path::new(&root).join(".hgds-root")).unwrap();
    sse.until("storage not initialized", |n, d| {
        n == "storage" && d["state"] == "not_initialized"
    })
    .await;
}

#[tokio::test]
async fn a_reconnect_gets_the_right_list() {
    let api = Api::start().await;
    api.ready().await;
    api.net.always("big.bin", Reply::HangAfter(5000));
    api.net.set_model("org/second", &one_file());
    api.net.set_model("org/third", &one_file());
    let a = api.create_job(MODEL).await;
    let b = api.create_job("org/second").await;

    let mut first = Sse::open(&api).await;
    let (_, snapshot) = first.next_within("snapshot", Duration::from_secs(5)).await;
    assert_eq!(job_ids(&snapshot), BTreeSet::from([a.clone(), b.clone()]));
    drop(first);

    // While nobody listens: one job ends and goes away, another is added.
    api.post(&format!("/api/jobs/{b}/cancel"), json!({})).await;
    assert_eq!(api.delete(&format!("/api/jobs/{b}")).await.status(), 204);
    let c = api.create_job("org/third").await;

    let mut second = Sse::open(&api).await;
    let (name, snapshot) = second.next_within("snapshot", Duration::from_secs(5)).await;
    assert_eq!(name, "snapshot");
    assert_eq!(job_ids(&snapshot), BTreeSet::from([a, c]));
}

#[tokio::test]
async fn no_job_is_lost_while_a_stream_connects() {
    let api = Api::start().await;
    api.ready().await;
    api.net.always("big.bin", Reply::HangAfter(5000));
    let models: Vec<String> = (0..6).map(|i| format!("org/m{i}")).collect();
    for m in &models {
        api.net.set_model(m, &one_file());
    }
    let creator = async {
        let mut ids = BTreeSet::new();
        for m in &models {
            ids.insert(api.create_job(m).await);
            tokio::time::sleep(Duration::from_millis(3)).await;
        }
        ids
    };
    let listener = |delay_ms: u64| {
        let api = &api;
        async move {
            tokio::time::sleep(Duration::from_millis(delay_ms)).await;
            let mut sse = Sse::open(api).await;
            let mut seen = BTreeSet::new();
            let end = Instant::now() + Duration::from_secs(15);
            while seen.len() < 6 {
                assert!(Instant::now() < end, "saw only {seen:?}");
                let (name, data) = sse.next_within("an event", Duration::from_secs(15)).await;
                match name.as_str() {
                    "snapshot" => seen.extend(job_ids(&data)),
                    "job" => {
                        seen.insert(data["id"].as_str().unwrap().to_owned());
                    }
                    _ => {}
                }
            }
            seen
        }
    };
    let (ids, s0, s1, s2, s3) = tokio::join!(
        creator,
        listener(0),
        listener(6),
        listener(12),
        listener(20)
    );
    for seen in [s0, s1, s2, s3] {
        assert_eq!(seen, ids);
    }
}

#[tokio::test]
async fn a_client_that_fell_behind_gets_a_new_snapshot() {
    let api = Api::start().await;
    api.ready().await;
    api.net.always("big.bin", Reply::HangAfter(5000));
    let first = api.create_job(MODEL).await;
    api.net.set_model("org/second", &one_file());
    let second = api.create_job("org/second").await;
    api.wait_state(&first, "running").await;

    let mut stream = Box::pin(
        feed(
            api.state.queue.clone(),
            CancellationToken::new(),
            PING_INTERVAL,
            || true,
        )
        .await
        .unwrap(),
    );
    let opening = stream.next().await.unwrap();
    assert_eq!(opening.event, "snapshot");

    // More events than the queue keeps, while this client reads nothing.
    for _ in 0..200 {
        api.state.queue.pause(&second).unwrap();
        api.state.queue.resume(&second).unwrap();
    }
    api.state.queue.pause(&second).unwrap();
    let again = tokio::time::timeout(Duration::from_secs(5), stream.next())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(again.event, "snapshot");
    let snapshot: Value = serde_json::from_str(&again.data).unwrap();
    let state_of = |id: &str| {
        snapshot["jobs"]
            .as_array()
            .unwrap()
            .iter()
            .find(|j| j["id"] == id)
            .unwrap()["state"]
            .clone()
    };
    assert_eq!(state_of(&second), "paused");
    assert_eq!(state_of(&first), "running");
    // Nothing older than the snapshot follows it.
    api.state.queue.resume(&second).unwrap();
    expect_job(&mut stream, &second, "queued").await;
}

#[tokio::test]
async fn a_quiet_stream_gets_pings() {
    let interval = Duration::from_millis(200);
    let api = Api::start_with(Options {
        ping_interval: Some(interval),
        ..Options::default()
    })
    .await;
    let start = Instant::now();
    let mut sse = Sse::open(&api).await;
    let (name, snapshot) = sse.next_within("snapshot", Duration::from_secs(5)).await;
    assert_eq!(name, "snapshot");
    // Nothing else happens on this server: only pings follow, one per interval.
    // The first storage check after the start sends the storage state once, even
    // when it is the one in the snapshot: the stream can open before that check.
    let mut repeat_allowed = true;
    let mut n = 1;
    while n <= 3 {
        let (name, data) = sse.next_within("a ping", Duration::from_secs(5)).await;
        if repeat_allowed && name == "storage" && data == snapshot["storage"] {
            repeat_allowed = false;
            continue;
        }
        assert_eq!((name.as_str(), data), ("ping", json!({})));
        assert!(start.elapsed() >= interval * n, "ping {n} came too early");
        n += 1;
    }
}

#[tokio::test]
async fn pings_come_every_15_seconds_by_default() {
    assert_eq!(PING_INTERVAL, Duration::from_secs(15));
    let api = Api::start().await;
    assert_eq!(api.state.ping_interval, PING_INTERVAL);
}

#[tokio::test]
async fn a_busy_stream_gets_pings_too() {
    let api = Api::start().await;
    api.ready().await;
    api.net.always("big.bin", Reply::HangAfter(5000));
    let first = api.create_job(MODEL).await;
    api.net.set_model("org/second", &one_file());
    let second = api.create_job("org/second").await;
    api.wait_state(&first, "running").await;

    let interval = Duration::from_millis(100);
    let stop = CancellationToken::new();
    let queue = &api.state.queue;
    let mut stream = Box::pin(
        feed(queue.clone(), stop.clone(), interval, || true)
            .await
            .unwrap(),
    );
    assert_eq!(stream.next().await.unwrap().event, "snapshot");
    let (mut pings, mut jobs) = (0u32, 0u32);
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(1) {
        // Two more events before one is read: the stream is never without a job event.
        queue.pause(&second).unwrap();
        queue.resume(&second).unwrap();
        // The timer of this one thread needs a turn.
        tokio::time::sleep(Duration::from_millis(1)).await;
        let message = stream.next().await.unwrap();
        match message.event {
            "ping" => {
                assert_eq!(message.data, "{}");
                pings += 1;
            }
            "job" => jobs += 1,
            _ => {}
        }
    }
    assert!((3..=10).contains(&pings), "{pings} pings in 1 s");
    assert!(jobs > pings, "only {jobs} job events");
    // A ping that is due does not keep a stopped stream open.
    tokio::time::sleep(interval * 2).await;
    stop.cancel();
    assert!(stream.next().await.is_none());
}

#[tokio::test]
async fn a_reader_that_was_frozen_gets_one_ping_not_many() {
    let api = Api::start().await;
    let interval = Duration::from_millis(100);
    let queue = api.state.queue.clone();
    let mut stream = Box::pin(
        feed(queue, CancellationToken::new(), interval, || true)
            .await
            .unwrap(),
    );
    assert_eq!(stream.next().await.unwrap().event, "snapshot");
    tokio::time::sleep(interval * 8).await;
    let pings = async {
        let mut pings = 0;
        loop {
            if stream.next().await.unwrap().event == "ping" {
                pings += 1;
            }
            if pings == 2 {
                return;
            }
        }
    };
    let start = Instant::now();
    pings.await;
    // The second one is a whole interval after the first.
    assert!(start.elapsed() >= interval, "{:?}", start.elapsed());
}

/// Ends all database calls that were started before.
async fn flush(queue: &Queue) {
    queue.run(|_| Ok(())).await.unwrap();
}

/// The next event about this job has this state. Other events (free space, the
/// progress of another job) can come before it.
async fn expect_job(stream: &mut (impl Stream<Item = Message> + Unpin), id: &str, state: &str) {
    let job = async {
        loop {
            let message = stream.next().await.unwrap();
            let data: Value = serde_json::from_str(&message.data).unwrap();
            if message.event == "job" && data["id"] == id {
                return data;
            }
        }
    };
    let job = tokio::time::timeout(Duration::from_secs(5), job).await;
    assert_eq!(job.expect("the event was lost")["state"], state);
}

/// A change after the snapshot was read, but before its reader goes on.
#[tokio::test]
async fn a_change_right_after_the_first_snapshot_is_not_lost() {
    let api = Api::start().await;
    api.ready().await;
    api.net.always("big.bin", Reply::HangAfter(5000));
    let first = api.create_job(MODEL).await;
    api.net.set_model("org/second", &one_file());
    let second = api.create_job("org/second").await;
    api.wait_state(&first, "running").await;
    let queue = &api.state.queue;

    // Hold the call thread, so the snapshot cannot be read during the first poll: calls run
    // in order, one at a time. Without this a fast thread can answer before the poll ends.
    let (release, held) = std::sync::mpsc::channel::<()>();
    let mut blocker = Box::pin(queue.run(move |_| {
        let _ = held.recv();
        Ok(())
    }));
    assert!(poll!(&mut blocker).is_pending());
    let stop = CancellationToken::new();
    let mut opening = Box::pin(feed(queue.clone(), stop, PING_INTERVAL, || true));
    assert!(poll!(&mut opening).is_pending());
    release.send(()).unwrap();
    blocker.await.unwrap();
    flush(queue).await; // the snapshot was read
    queue.pause(&second).unwrap();
    let mut stream = Box::pin(opening.await.unwrap());
    let snapshot = stream.next().await.unwrap();
    assert_eq!(snapshot.event, "snapshot");
    assert!(!snapshot.data.contains("paused"), "read too late");
    expect_job(&mut stream, &second, "paused").await;
}

#[tokio::test]
async fn a_change_right_after_a_new_snapshot_is_not_lost() {
    let api = Api::start().await;
    api.ready().await;
    api.net.always("big.bin", Reply::HangAfter(5000));
    let first = api.create_job(MODEL).await;
    api.net.set_model("org/second", &one_file());
    let second = api.create_job("org/second").await;
    api.wait_state(&first, "running").await;
    let queue = &api.state.queue;

    let stop = CancellationToken::new();
    let stream = feed(queue.clone(), stop, PING_INTERVAL, || true).await;
    let mut stream = Box::pin(stream.unwrap());
    assert_eq!(stream.next().await.unwrap().event, "snapshot");
    for _ in 0..200 {
        queue.pause(&second).unwrap();
        queue.resume(&second).unwrap();
    }
    // The stream notices that it fell behind, and asks for a snapshot.
    let mut next = stream.next();
    assert!(poll!(&mut next).is_pending());
    flush(queue).await;
    queue.pause(&second).unwrap();
    let snapshot = next.await.unwrap();
    assert_eq!(snapshot.event, "snapshot");
    assert!(!snapshot.data.contains("paused"), "read too late");
    expect_job(&mut stream, &second, "paused").await;
}

/// The server has one thread here; the engine has its own runtime.
#[tokio::test]
async fn a_hanging_database_blocks_no_other_requests() {
    let engine = tokio::runtime::Runtime::new().unwrap();
    let mut api = Api::start_with(Options {
        ping_interval: Some(Duration::from_millis(100)),
        engine: Some(engine.handle().clone()),
        ..Options::default()
    })
    .await;
    api.ready().await;
    api.net.always("big.bin", Reply::HangAfter(5000));
    let id = api.create_job(MODEL).await;
    api.wait_state(&id, "running").await;
    let mut sse = Sse::open(&api).await;
    sse.next_within("snapshot", Duration::from_secs(5)).await;

    api.gate.hang();
    let ask = |method: reqwest::Method, path: String| {
        let request = api
            .client
            .request(method.clone(), api.url(&path))
            .header("cookie", &api.cookie);
        let request = match method {
            reqwest::Method::GET => request,
            _ => request.json(&json!({})),
        };
        tokio::spawn(async move { request.send().await.unwrap().status().as_u16() })
    };
    let mut waiting = vec![ask(reqwest::Method::POST, format!("/api/jobs/{id}/pause"))];
    for path in ["/api/jobs", "/api/settings", "/api/storage", "/api/events"] {
        for _ in 0..30 {
            waiting.push(ask(reqwest::Method::GET, path.to_owned()));
        }
    }
    waiting.push(ask(reqwest::Method::GET, format!("/api/jobs/{id}")));
    crate::support::eventually("the database hangs", || api.gate.waiting() > 0).await;

    let at = Instant::now();
    for _ in 0..3 {
        assert_eq!(api.get("/api/health").await.status(), 200);
        let model = api.get(&format!("/api/model?id={MODEL}")).await;
        assert_eq!(model.status(), 200);
        sse.until("a ping", |n, _| n == "ping").await;
    }
    assert!(at.elapsed() < Duration::from_secs(3), "{:?}", at.elapsed());
    assert!(waiting.iter().all(|w| !w.is_finished()));
    api.gate.release();
    for w in waiting {
        assert_eq!(w.await.unwrap(), 200);
    }
    api.wait_state(&id, "paused").await;

    // Stopping does not wait for a hanging database either.
    let at = Instant::now();
    api.gate.hang();
    tokio::join!(api.state.queue.shutdown(), async {
        let hung = api.client.get(api.url("/api/health")).send().await;
        assert_eq!(hung.unwrap().status(), 200);
    });
    assert!(at.elapsed() < Duration::from_secs(4), "{:?}", at.elapsed());
    api.gate.release();
    drop(sse);
    api.stop_server().await;
    engine.shutdown_background();
}

#[tokio::test]
async fn logout_ends_the_stream() {
    let api = Api::start().await;
    let mut sse = Sse::open(&api).await;
    sse.next_within("snapshot", Duration::from_secs(5)).await;
    let resp = api.post("/api/logout", json!({})).await;
    assert_eq!(resp.status(), 204);
    sse.ends_within(Duration::from_secs(5)).await;
    // A second session is not affected by the end of the first.
    let other = api.login().await;
    let resp = api
        .send(reqwest::Method::GET, "/api/events", None, Some(&other))
        .await;
    assert_eq!(resp.status(), 200);
}

#[tokio::test]
async fn logout_of_another_session_leaves_the_stream_open() {
    let api = Api::start().await;
    let mut sse = Sse::open(&api).await;
    sse.next_within("snapshot", Duration::from_secs(5)).await;
    let other = api.login().await;
    let resp = api
        .send(
            reqwest::Method::POST,
            "/api/logout",
            Some(json!({})),
            Some(&other),
        )
        .await;
    assert_eq!(resp.status(), 204);
    // Still open: the next job event arrives.
    api.ready().await;
    sse.until("storage", |n, _| n == "storage").await;
}

#[tokio::test]
async fn an_expired_session_ends_the_stream() {
    let api = Api::start_with(Options {
        session_ttl: Some(Duration::from_secs(2)),
        ..Options::default()
    })
    .await;
    let mut sse = Sse::open(&api).await;
    sse.next_within("snapshot", Duration::from_secs(5)).await;
    sse.ends_within(Duration::from_secs(6)).await;
    let resp = api.get("/api/events").await;
    assert_eq!(resp.status(), 401);
}

#[tokio::test]
async fn the_stop_signal_ends_streams_and_the_server_quickly() {
    let mut api = Api::start().await;
    api.ready().await;
    let mut streams = Vec::new();
    for _ in 0..3 {
        let mut sse = Sse::open(&api).await;
        sse.next_within("snapshot", Duration::from_secs(5)).await;
        streams.push(sse);
    }
    let took = api.stop_server().await;
    assert!(took < Duration::from_secs(2), "stopping took {took:?}");
    for mut sse in streams {
        sse.ends_within(Duration::from_secs(2)).await;
    }
}
