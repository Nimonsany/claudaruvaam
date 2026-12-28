mod config;
mod db;
mod models;
mod handlers;
mod middleware;
mod services;
mod utils;
mod routes;

use tracing_subscriber::{layer::SubscriberExt, util::SubscriberInitExt};
use crate::config::Config;
use crate::db::init_state;
use crate::routes::create_router;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    // Initialize logging
    tracing_subscriber::registry()
        .with(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "aruvaam_api=debug,tower_http=debug".into()),
        )
        .with(tracing_subscriber::fmt::layer())
        .init();

    tracing::info!("Starting Aruvaam API...");

    // Load config
    let config = Config::from_env();
    tracing::info!("Config loaded. Server will run on {}:{}", config.server_host, config.server_port);

    // Initialize database connections
    let state = init_state(config.clone()).await?;
    tracing::info!("Database connections established (Postgres + MongoDB + Redis)");

    sqlx::migrate!("./migrations").run(&state.db).await?;

    // Build router
    let app = create_router(state);

    // Start server
    let addr = format!("{}:{}", config.server_host, config.server_port);
    let listener = tokio::net::TcpListener::bind(&addr).await?;
    tracing::info!("🚀 Aruvaam API listening on http://{}", addr);

    axum::serve(listener, app).await?;

    Ok(())
}
