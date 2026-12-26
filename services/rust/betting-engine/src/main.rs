//! Betting Engine Service
//!
//! Handles bet placement, settlement, and cashout.
//! Critical path — p99 target: < 5ms.

use std::net::SocketAddr;

use betting_engine::api;
use betting_engine::config::AppConfig;
use betting_engine::grpc::server::start_grpc;
use betting_engine::state::AppState;
use tokio::signal;
use tracing::info;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    // Honour RUST_LOG: compose sets it on every service, but a plain `fmt()`
    // builder ignores it entirely, so the documented switch did nothing.
    let filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info"));
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_target(false)
        .with_level(true)
        .json()
        .init();

    let config = AppConfig::load()?;
    // Fail fast on a configuration that would let bets move no money.
    config.validate()?;

    info!(
        service = %config.service_name,
        http_port = config.http_port,
        grpc_port = config.grpc_port,
        "Starting Betting Engine"
    );

    let db_pool = sqlx::postgres::PgPoolOptions::new()
        .max_connections(config.db_max_connections)
        .connect(&config.database_url)
        .await?;

    info!("Database connected");

    let grpc_port = config.grpc_port;
    let state = AppState::new(config.clone(), db_pool);

    let app = api::build(state.clone());

    let addr = SocketAddr::from(([0, 0, 0, 0], config.http_port));
    info!(%addr, "HTTP server listening");

    // gRPC runs alongside HTTP and must use the SAME service instances: they
    // are the ones wired to wallet-core. Building fresh services here (as this
    // code used to do) silently dropped the wallet client on the gRPC path.
    let grpc_bet_service = state.bet_service().clone();
    let grpc_settlement_service = state.settlement_service().clone();

    let grpc_handle = tokio::spawn(async move {
        let result = start_grpc(grpc_port, grpc_bet_service, grpc_settlement_service).await;
        if let Err(e) = result {
            tracing::error!(error = %e, "gRPC server exited");
        }
    });

    let listener = tokio::net::TcpListener::bind(addr).await?;
    axum::serve(listener, app)
        .with_graceful_shutdown(shutdown_signal())
        .await?;

    grpc_handle.abort();
    info!("Betting Engine stopped");
    Ok(())
}

async fn shutdown_signal() {
    let ctrl_c = async {
        signal::ctrl_c()
            .await
            .expect("failed to install Ctrl+C handler");
    };

    #[cfg(unix)]
    let terminate = async {
        signal::unix::signal(signal::unix::SignalKind::terminate())
            .expect("failed to install signal handler")
            .recv()
            .await;
    };

    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        () = ctrl_c => info!("Received Ctrl+C"),
        () = terminate => info!("Received SIGTERM"),
    }
}
