//! HDS server binary entry point.

use std::net::SocketAddr;
use std::process::ExitCode;

use hds_server::api::{self, AppState};
use hds_server::config::Config;
use hds_server::db::Db;
use tokio::net::TcpListener;
use tokio::signal::unix::{SignalKind, signal};
use tracing_subscriber::EnvFilter;

#[tokio::main]
async fn main() -> ExitCode {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .init();

    match run().await {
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
    let app = api::router(state).into_make_service_with_connect_info::<SocketAddr>();

    let listener = TcpListener::bind(bind)
        .await
        .map_err(|e| format!("cannot listen on {bind}: {e}"))?;
    axum::serve(listener, app)
        .with_graceful_shutdown(shutdown_signal())
        .await
        .map_err(|e| format!("server error: {e}"))?;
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
