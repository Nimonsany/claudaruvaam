use axum::{extract::State, Json};
use crate::db::AppState;
use crate::models::ApiResponse;
use serde_json::json;

pub async fn health_check(State(state): State<AppState>) -> Json<ApiResponse<serde_json::Value>> {
    // Simple health check - can expand to ping DB later
    let data = json!({
        "status": "ok",
        "service": "aruvaam-api",
        "version": "0.1.0"
    });
    Json(ApiResponse::success(data, "Service is healthy"))
}
