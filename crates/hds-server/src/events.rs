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
use axum::response::sse::{Event as SseEvent, KeepAlive, Sse};
use futures_util::{Stream, StreamExt, stream};
use serde::Serialize;
use tokio::sync::broadcast::error::RecvError;
use tokio_util::sync::CancellationToken;

use crate::api::{ApiError, AppState};
use crate::auth::SessionKey;
use crate::queue::{Event, Queue};

/// Time between two comment lines that keep proxies from closing an idle stream.
const KEEP_ALIVE: Duration = Duration::from_secs(15);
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

fn snapshot(queue: &Queue) -> Result<Message, ApiError> {
    let jobs = queue.list()?;
    Message::new(
        "snapshot",
        &serde_json::json!({ "jobs": jobs, "storage": queue.storage() }),
    )
}

/// The messages of one connection. It subscribes before it reads the snapshot,
/// so that a change in between arrives as an event (twice at worst; every event
/// carries the whole job, so repeating one does no harm). It ends when `alive`
/// returns false (checked every second) or `shutdown` is cancelled.
pub fn feed(
    queue: Queue,
    shutdown: CancellationToken,
    alive: impl Fn() -> bool + Send + 'static,
) -> Result<impl Stream<Item = Message> + Send + 'static, ApiError> {
    let rx = queue.subscribe();
    let first = snapshot(&queue)?;
    let mut check =
        tokio::time::interval_at(tokio::time::Instant::now() + SESSION_CHECK, SESSION_CHECK);
    check.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let state = (queue, shutdown, alive, rx, check, Some(first));
    Ok(stream::unfold(
        state,
        |(queue, shutdown, alive, mut rx, mut check, mut pending)| async move {
            if let Some(message) = pending.take() {
                return Some((message, (queue, shutdown, alive, rx, check, None)));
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
                            match snapshot(&queue) {
                                Ok(m) => break m,
                                Err(_) => return None,
                            }
                        }
                    },
                }
            };
            Some((message, (queue, shutdown, alive, rx, check, None)))
        },
    ))
}

pub async fn events(
    State(state): State<AppState>,
    Extension(key): Extension<SessionKey>,
) -> Result<impl IntoResponse, ApiError> {
    let auth = state.auth.clone();
    let alive = move || auth.is_active(key, Instant::now());
    let messages = feed(state.queue.clone(), state.shutdown.clone(), alive)?;
    let frames = messages.map(|m| Ok::<_, Infallible>(m.frame()));
    Ok((
        // The proxy of a deployment must not hold the stream back.
        [("x-accel-buffering", HeaderValue::from_static("no"))],
        Sse::new(frames).keep_alive(KeepAlive::new().interval(KEEP_ALIVE)),
    ))
}
