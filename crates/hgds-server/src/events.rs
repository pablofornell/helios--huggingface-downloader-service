//! `GET /api/events`: server-sent events for jobs and storage.
//!
//! A stream starts with a `snapshot`, then follows the queue. It ends when the
//! session ends or the server starts to stop, and sends a new snapshot to a
//! client that fell behind.

use std::convert::Infallible;
use std::time::{Duration, Instant};

use axum::extract::{Extension, State};
use axum::http::HeaderValue;
use axum::response::IntoResponse;
use axum::response::sse::{Event as SseEvent, Sse};
use futures_util::{Stream, StreamExt, stream};
use serde::Serialize;
use tokio::sync::broadcast::error::RecvError;
use tokio::time::{Interval, MissedTickBehavior};
use tokio_util::sync::CancellationToken;

use crate::api::{ApiError, AppState};
use crate::auth::SessionKey;
use crate::queue::{Event, Queue};

/// Time between two `ping` events. They show a client that the server still
/// works, and keep proxies from closing an idle stream.
pub const PING_INTERVAL: Duration = Duration::from_secs(15);
/// Time between two checks that the session is still valid.
const SESSION_CHECK: Duration = Duration::from_secs(1);

/// One event of the stream, before it is framed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Message {
    pub event: &'static str,
    pub data: String,
}

impl Message {
    fn new(event: &'static str, data: &impl Serialize) -> Result<Self, ApiError> {
        let data = serde_json::to_string(data).map_err(ApiError::internal)?;
        Ok(Self { event, data })
    }

    fn of(event: &Event) -> Result<Self, ApiError> {
        match event {
            Event::Job(detail) => Self::new("job", &**detail),
            Event::JobRemoved(id) => Self::new("job_removed", &serde_json::json!({ "id": id })),
            Event::Storage(status) => Self::new("storage", status),
        }
    }

    fn frame(self) -> SseEvent {
        SseEvent::default().event(self.event).data(self.data)
    }
}

async fn snapshot(queue: &Queue) -> Result<Message, ApiError> {
    queue
        .run(|q| {
            let jobs = q.list()?;
            Message::new(
                "snapshot",
                &serde_json::json!({ "jobs": jobs, "storage": q.storage() }),
            )
        })
        .await
}

/// The messages of one connection. It subscribes before it reads the snapshot,
/// so that a change in between arrives as an event (twice at worst; every event
/// carries the whole job, so repeating one does no harm). It ends when `alive`
/// returns false (checked every second) or `shutdown` is cancelled. A `ping` comes
/// every `ping_interval`, however many other messages there are.
pub async fn feed(
    queue: Queue,
    shutdown: CancellationToken,
    ping_interval: Duration,
    alive: impl Fn() -> bool + Send + 'static,
) -> Result<impl Stream<Item = Message> + Send + 'static, ApiError> {
    let rx = queue.subscribe();
    let first = snapshot(&queue).await?;
    let check = every(SESSION_CHECK);
    let ping = every(ping_interval);
    let state = (queue, shutdown, alive, rx, check, ping, Some(first));
    Ok(stream::unfold(
        state,
        |(queue, shutdown, alive, mut rx, mut check, mut ping, mut pending)| async move {
            if let Some(message) = pending.take() {
                return Some((message, (queue, shutdown, alive, rx, check, ping, None)));
            }
            let message = loop {
                tokio::select! {
                    biased;
                    () = shutdown.cancelled() => return None,
                    _ = check.tick() => {
                        if !alive() {
                            return None;
                        }
                    }
                    // Before the queue events, so that a busy queue cannot hold it back.
                    _ = ping.tick() => break Message { event: "ping", data: "{}".to_owned() },
                    received = rx.recv() => match received {
                        Ok(event) => match Message::of(&event) {
                            Ok(m) => break m,
                            Err(_) => return None,
                        },
                        Err(RecvError::Closed) => return None,
                        Err(RecvError::Lagged(missed)) => {
                            tracing::debug!(missed, "an event stream fell behind");
                            // Events still waiting may be older than the snapshot.
                            rx = queue.subscribe();
                            let wait = snapshot(&queue);
                            tokio::pin!(wait);
                            let fresh = loop {
                                tokio::select! {
                                    biased;
                                    () = shutdown.cancelled() => return None,
                                    _ = check.tick() => if !alive() {
                                        return None;
                                    },
                                    s = &mut wait => break s,
                                }
                            };
                            if !alive() {
                                return None;
                            }
                            match fresh {
                                Ok(m) => break m,
                                Err(_) => return None,
                            }
                        }
                    },
                }
            };
            Some((message, (queue, shutdown, alive, rx, check, ping, None)))
        },
    ))
}

/// Ticks after each period, the first time after one period. A late reader gets
/// one tick, not all that it missed.
fn every(period: Duration) -> Interval {
    let mut interval = tokio::time::interval_at(tokio::time::Instant::now() + period, period);
    interval.set_missed_tick_behavior(MissedTickBehavior::Delay);
    interval
}

pub async fn events(
    State(state): State<AppState>,
    Extension(key): Extension<SessionKey>,
) -> Result<impl IntoResponse, ApiError> {
    let auth = state.auth.clone();
    let alive = move || auth.is_active(key, Instant::now());
    let messages = feed(
        state.queue.clone(),
        state.shutdown.clone(),
        state.ping_interval,
        alive,
    )
    .await?;
    let frames = messages.map(|m| Ok::<_, Infallible>(m.frame()));
    Ok((
        // The proxy of a deployment must not hold the stream back.
        [("x-accel-buffering", HeaderValue::from_static("no"))],
        Sse::new(frames),
    ))
}
