use axum::{http::StatusCode, response::{IntoResponse, Response}, Json};
use crate::models::ApiResponse;

pub struct AppError(pub StatusCode, pub String);

impl AppError {
    pub fn bad(msg: &str) -> Self { Self(StatusCode::BAD_REQUEST, msg.into()) }
    pub fn unauthorized(msg: &str) -> Self { Self(StatusCode::UNAUTHORIZED, msg.into()) }
    pub fn forbidden(msg: &str) -> Self { Self(StatusCode::FORBIDDEN, msg.into()) }
    pub fn not_found(msg: &str) -> Self { Self(StatusCode::NOT_FOUND, msg.into()) }
    pub fn conflict(msg: &str) -> Self { Self(StatusCode::CONFLICT, msg.into()) }
    pub fn internal<E: std::fmt::Display>(e: E) -> Self {
        tracing::error!("internal error: {e}");
        Self(StatusCode::INTERNAL_SERVER_ERROR, "Something went wrong".into())
    }
}

impl From<sqlx::Error> for AppError {
    fn from(e: sqlx::Error) -> Self { Self::internal(e) }
}

impl IntoResponse for AppError {
    fn into_response(self) -> Response {
        (self.0, Json(ApiResponse::error(&self.1))).into_response()
    }
}

pub type ApiResult<T> = Result<Json<ApiResponse<T>>, AppError>;

pub fn ok<T>(data: T, msg: &str) -> ApiResult<T> {
    Ok(Json(ApiResponse::success(data, msg)))
}
