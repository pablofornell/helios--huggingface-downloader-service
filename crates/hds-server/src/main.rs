//! HDS server binary entry point.

use std::net::SocketAddr;
use std::process::ExitCode;
use std::time::Duration;

use hds_server::api::{self, AppState};
use hds_server::config::Config;
use hds_server::db::Db;
use hds_server::queue::Queue;
use hds_server::storage::{Limits, Storage};
use tokio::net::TcpListener;
use tokio::signal::unix::{SignalKind, signal};
use tracing_subscriber::EnvFilter;

/// Open connections (event streams) get this long to end after a stop signal.
const SHUTDOWN_GRACE: Duration = Duration::from_secs(5);

/// The HTTP client logs signed download URLs at debug level: never let it.
fn log_filter() -> EnvFilter {
    let mut filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    for quiet in ["reqwest=info", "hyper=info", "hyper_util=info", "h2=info"] {
        if let Ok(directive) = quiet.parse() {
            filter = filter.add_directive(directive);
        }
    }
    filter
}

fn main() -> ExitCode {
    tracing_subscriber::fmt()
        .with_env_filter(log_filter())
        .init();

    let runtime = match tokio::runtime::Runtime::new() {
        Ok(r) => r,
        Err(e) => {
            tracing::error!("cannot start the async runtime: {e}");
            return ExitCode::FAILURE;
        }
    };
    let result = runtime.block_on(run());
    // Never wait for blocking threads: a name lookup or a storage call may hang.
    runtime.shutdown_background();
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            tracing::error!("{message}");
            ExitCode::FAILURE
        }
    }
}

async fn run() -> Result<(), String> {
    let config = Config::from_env().map_err(|e| format!("configuration error: {e}"))?;

    std::fs::create_dir_all(&config.data_dir)
        .map_err(|e| format!("cannot create data dir {}: {e}", config.data_dir.display()))?;
    let db_path = config.data_dir.join("hds.db");
    let db = Db::open(&db_path).map_err(|e| format!("cannot open {}: {e}", db_path.display()))?;

    let bind = config.bind;
    tracing::info!(
        %bind,
        data_dir = %config.data_dir.display(),
        allowed_roots = ?config.allowed_roots,
        hf_base = %config.hf_base,
        hf_token_set = config.hf_token.is_some(),
        "starting hds-server {}",
        api::VERSION
    );
    let state = AppState::new(config, db).map_err(|e| e.to_string())?;
    let storage = Storage::new(state.config.allowed_roots.clone(), Limits::default(), None);
    let queue = Queue::start(state.db.clone(), state.hub.clone(), storage)
        .map_err(|e| format!("cannot start the download queue: {e}"))?;
    let app = api::router(state).into_make_service_with_connect_info::<SocketAddr>();

    let listener = TcpListener::bind(bind)
        .await
        .map_err(|e| format!("cannot listen on {bind}: {e}"))?;
    let stop = tokio_util::sync::CancellationToken::new();
    let server = axum::serve(listener, app)
        .with_graceful_shutdown(stop.clone().cancelled_owned())
        .into_future();
    tokio::pin!(server);
    let result = tokio::select! {
        r = &mut server => r,
        () = shutdown_signal() => {
            stop.cancel();
            let (_, r) = tokio::join!(
                queue.shutdown(),
                tokio::time::timeout(SHUTDOWN_GRACE, &mut server),
            );
            r.unwrap_or(Ok(()))
        }
    };
    queue.shutdown().await;
    result.map_err(|e| format!("server error: {e}"))?;
    tracing::info!("shut down");
    Ok(())
}

async fn shutdown_signal() {
    let (Ok(mut term), Ok(mut int)) = (
        signal(SignalKind::terminate()),
        signal(SignalKind::interrupt()),
    ) else {
        tracing::error!("cannot install signal handlers; shutdown only by kill -9");
        std::future::pending::<()>().await;
        return;
    };
    tokio::select! {
        _ = term.recv() => tracing::info!("SIGTERM received"),
        _ = int.recv() => tracing::info!("SIGINT received"),
    }
}
