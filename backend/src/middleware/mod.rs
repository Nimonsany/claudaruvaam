use axum::{async_trait, extract::FromRequestParts, http::{header, request::Parts}};
use uuid::Uuid;
use crate::db::AppState;
use crate::models::UserRole;
use crate::utils::{verify_jwt, AppError};

/// Add as a handler argument to require a logged-in user.
pub struct AuthUser {
    pub id: Uuid,
    pub role: UserRole,
}

#[async_trait]
impl FromRequestParts<AppState> for AuthUser {
    type Rejection = AppError;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, Self::Rejection> {
        let token = parts
            .headers
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.strip_prefix("Bearer "))
            .ok_or_else(|| AppError::unauthorized("Please sign in"))?;
        let claims = verify_jwt(token, &state.config.jwt_secret)
            .map_err(|_| AppError::unauthorized("Session expired, please sign in again"))?;
        // Read the role from the database so deactivation and role changes apply at once.
        let role = sqlx::query_scalar::<_, UserRole>(
            "SELECT role FROM users WHERE id = $1 AND is_active = true",
        )
        .bind(claims.sub)
        .fetch_optional(&state.db)
        .await?
        .ok_or_else(|| AppError::unauthorized("Account not available"))?;
        Ok(Self { id: claims.sub, role })
    }
}
