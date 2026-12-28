use sqlx::postgres::PgPoolOptions;
use sqlx::PgPool;
use crate::config::Config;
use anyhow::Result;

#[derive(Clone)]
pub struct AppState {
    pub db: PgPool,
    pub config: Config,
}

pub async fn create_pg_pool(database_url: &str) -> Result<PgPool> {
    let pool = PgPoolOptions::new()
        .max_connections(20)
        .connect(database_url)
        .await?;
    Ok(pool)
}

pub async fn init_state(config: Config) -> Result<AppState> {
    let db = create_pg_pool(&config.database_url).await?;

    Ok(AppState {
        db,
        config,
    })
}
