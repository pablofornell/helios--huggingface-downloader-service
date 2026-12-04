//! HGDS server binary entry point.

use std::net::SocketAddr;
use std::process::ExitCode;
use std::time::Duration;

use hgds_server::api::{self, AppState};
use hgds_server::config::Config;
use hgds_server::db::Db;
use tokio::net::TcpListener;
use tokio::runtime::{Handle, Runtime};
use tokio::signal::unix::{SignalKind, signal};
use tracing_subscriber::EnvFilter;
use tracing_subscriber::util::SubscriberInitExt;

/// Open connections (event streams) get this long to end after a stop signal.
const SHUTDOWN_GRACE: Duration = Duration::from_secs(5);

fn main() -> ExitCode {
    // A preview worker reads one Parquet file and exits. It loads no configuration.
    let mut args = std::env::args_os().skip(1);
    if args
        .next()
        .is_some_and(|a| a == hgds_server::preview::WORKER_FLAG)
    {
        return hgds_server::preview::worker_main(args);
    }

    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    hgds_server::logging::subscriber(filter, std::io::stdout).init();

    // The engine waits for the database on its threads: requests get their own.
    let (engine, runtime) = match (Runtime::new(), Runtime::new()) {
        (Ok(e), Ok(r)) => (e, r),
        (Err(e), _) | (_, Err(e)) => {
            tracing::error!("cannot start the async runtime: {e}");
            return ExitCode::FAILURE;
        }
    };
    let result = runtime.block_on(run(engine.handle()));
    // Never wait for blocked threads: a name lookup, a storage call or the database
    // may hang.
    engine.shutdown_background();
    runtime.shutdown_background();
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            tracing::error!("{message}");
            ExitCode::FAILURE
        }
    }
}

async fn run(engine: &Handle) -> Result<(), String> {
    let config = Config::from_env().map_err(|e| format!("configuration error: {e}"))?;

    std::fs::create_dir_all(&config.data_dir)
        .map_err(|e| format!("cannot create data dir {}: {e}", config.data_dir.display()))?;
    let db_path = config.data_dir.join("hgds.db");
    let db = Db::open(&db_path).map_err(|e| format!("cannot open {}: {e}", db_path.display()))?;

    let bind = config.bind;
    tracing::info!(
        %bind,
        data_dir = %config.data_dir.display(),
        allowed_roots = ?config.allowed_roots,
        hf_base = %config.hf_base,
        hf_token_set = config.hf_token.is_some(),
        "starting hgds-server {}",
        api::VERSION
    );
    let state = AppState::new(config, db, engine).map_err(|e| e.to_string())?;
    let queue = state.queue.clone();
    // Cancelled first: event streams end, then the server and the queue stop.
    let stop = state.shutdown.clone();
    let app = api::router(state).into_make_service_with_connect_info::<SocketAddr>();

    let listener = TcpListener::bind(bind)
        .await
        .map_err(|e| format!("cannot listen on {bind}: {e}"))?;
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
