use axum::{
    extract::State,
    Json,
};
use crate::db::AppState;
use crate::models::{Category, CategoryResponse, ApiResponse};

pub async fn list_categories(
    State(state): State<AppState>,
) -> Result<Json<ApiResponse<Vec<CategoryResponse>>>, (axum::http::StatusCode, Json<ApiResponse<()>>)> {
    let categories = sqlx::query_as::<_, Category>(
        "SELECT * FROM categories WHERE is_active = true ORDER BY sort_order ASC, name ASC",
    )
    .fetch_all(&state.db)
    .await
    .map_err(|e| {
        (
            axum::http::StatusCode::INTERNAL_SERVER_ERROR,
            Json(ApiResponse::error(&format!("Database error: {}", e))),
        )
    })?;

    let responses: Vec<CategoryResponse> = categories
        .into_iter()
        .map(|c| CategoryResponse {
            id: c.id,
            name: c.name,
            slug: c.slug,
            description: c.description,
            image_url: c.image_url,
            parent_id: c.parent_id,
            children: None,
        })
        .collect();

    Ok(Json(ApiResponse::success(responses, "Categories fetched successfully")))
}
