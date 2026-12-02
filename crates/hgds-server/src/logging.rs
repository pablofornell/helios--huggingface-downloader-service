//! Where log lines go, and which ones never do.

use tracing::Subscriber;
use tracing::level_filters::LevelFilter;
use tracing_subscriber::filter::Targets;
use tracing_subscriber::fmt::MakeWriter;
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::{EnvFilter, fmt, registry};

/// These libraries write signed download URLs, headers or request bodies to the
/// log at their detailed levels. A second filter caps them: `RUST_LOG` can only
/// make them quieter.
const CAPPED: [&str; 7] = [
    "axum",
    "h2",
    "hyper",
    "hyper_util",
    "reqwest",
    "rustls",
    "tokio_rustls",
];

/// The log of the server: `filter` (from `RUST_LOG`) and the cap above.
pub fn subscriber<W>(filter: EnvFilter, writer: W) -> impl Subscriber + Send + Sync
where
    W: for<'a> MakeWriter<'a> + Send + Sync + 'static,
{
    let cap = Targets::new()
        .with_default(LevelFilter::TRACE)
        .with_targets(CAPPED.map(|target| (target, LevelFilter::INFO)));
    registry()
        .with(filter)
        .with(cap)
        .with(fmt::layer().with_writer(writer))
}

#[cfg(test)]
mod tests {
    use std::io;
    use std::sync::{Arc, Mutex, PoisonError};

    use super::*;

    #[derive(Clone, Default)]
    struct Log(Arc<Mutex<Vec<u8>>>);

    impl io::Write for Log {
        fn write(&mut self, data: &[u8]) -> io::Result<usize> {
            let mut log = self.0.lock().unwrap_or_else(PoisonError::into_inner);
            log.extend_from_slice(data);
            Ok(data.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn rust_log_cannot_open_the_capped_libraries() {
        let log = Log::default();
        let out = log.clone();
        // What `RUST_LOG` could say, also for single modules.
        let filter = EnvFilter::new(
            "trace,h2=trace,h2::codec=trace,hyper=debug,hyper_util::client=trace,\
             reqwest::connect=trace,rustls::client=trace,axum::rejection=trace",
        );
        tracing::subscriber::with_default(subscriber(filter, move || out.clone()), || {
            tracing::trace!(target: "h2::codec::framed_read", "SECRET");
            tracing::debug!(target: "h2", "SECRET");
            tracing::debug!(target: "hyper::proto", "SECRET");
            tracing::trace!(target: "hyper_util::client::legacy", "SECRET");
            tracing::debug!(target: "reqwest::connect", "SECRET");
            tracing::debug!(target: "rustls::client::hs", "SECRET");
            tracing::trace!(target: "axum::rejection", "SECRET");
            tracing::warn!(target: "h2::proto", "a warning");
            tracing::trace!(target: "hgds_server::queue", "our trace line");
        });
        let log = log.0.lock().unwrap().clone();
        let log = String::from_utf8(log).unwrap();
        assert!(!log.contains("SECRET"), "{log}");
        assert!(
            log.contains("a warning") && log.contains("our trace line"),
            "{log}"
        );
    }

    #[test]
    fn rust_log_can_make_everything_quieter() {
        let log = Log::default();
        let out = log.clone();
        let filter = EnvFilter::new("warn,h2=error");
        tracing::subscriber::with_default(subscriber(filter, move || out.clone()), || {
            tracing::info!(target: "hgds_server", "QUIET");
            tracing::warn!(target: "h2", "QUIET");
            tracing::warn!(target: "hgds_server", "heard");
        });
        let log = String::from_utf8(log.0.lock().unwrap().clone()).unwrap();
        assert!(!log.contains("QUIET") && log.contains("heard"), "{log}");
    }
}
