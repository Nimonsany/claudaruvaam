use sqlx::postgres::PgPoolOptions;
use sqlx::PgPool;
use mongodb::{Client as MongoClient, Database as MongoDatabase};
use redis::aio::ConnectionManager;
use redis::Client as RedisClient;
use crate::config::Config;
use anyhow::Result;

#[derive(Clone)]
pub struct AppState {
    pub db: PgPool,
    pub mongo: MongoDatabase,
    pub redis: ConnectionManager,
    pub config: Config,
}

pub async fn create_pg_pool(database_url: &str) -> Result<PgPool> {
    let pool = PgPoolOptions::new()
        .max_connections(20)
        .connect(database_url)
        .await?;
    Ok(pool)
}

pub async fn create_mongo_db(uri: &str) -> Result<MongoDatabase> {
    let client = MongoClient::with_uri_str(uri).await?;
    let db = client.database("aruvaam");
    Ok(db)
}

pub async fn create_redis(redis_url: &str) -> Result<ConnectionManager> {
    let client = RedisClient::open(redis_url)?;
    let manager = ConnectionManager::new(client).await?;
    Ok(manager)
}

pub async fn init_state(config: Config) -> Result<AppState> {
    let db = create_pg_pool(&config.database_url).await?;
    let mongo = create_mongo_db(&config.mongodb_uri).await?;
    let redis = create_redis(&config.redis_url).await?;

    Ok(AppState {
        db,
        mongo,
        redis,
        config,
    })
}
