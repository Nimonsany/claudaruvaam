use axum::{extract::State, http::StatusCode, Json};
use validator::Validate;
use crate::db::AppState;
use crate::middleware::AuthUser;
use crate::models::{ApiResponse, AuthResponse, LoginRequest, RegisterRequest, User, UserResponse};
use crate::utils::{create_jwt, hash_password, ok, verify_password, ApiResult, AppError};

fn session(state: &AppState, user: User) -> Result<AuthResponse, AppError> {
    let token = create_jwt(user.id, &user.email, &user.role, &state.config.jwt_secret)
        .map_err(AppError::internal)?;
    Ok(AuthResponse { token, user: user.into() })
}

pub async fn register(
    State(state): State<AppState>,
    Json(payload): Json<RegisterRequest>,
) -> Result<(StatusCode, Json<ApiResponse<AuthResponse>>), AppError> {
    payload.validate().map_err(|e| AppError::bad(&e.to_string()))?;
    let email = payload.email.trim().to_lowercase();
    let hash = hash_password(&payload.password).map_err(AppError::internal)?;

    // Every new account is a CUSTOMER. Sellers upgrade through POST /api/seller.
    let user = sqlx::query_as::<_, User>(
        "INSERT INTO users (email, password_hash, full_name, phone) VALUES ($1, $2, $3, $4)
         ON CONFLICT (email) DO NOTHING RETURNING *",
    )
    .bind(email)
    .bind(hash)
    .bind(&payload.full_name)
    .bind(&payload.phone)
    .fetch_optional(&state.db)
    .await?
    .ok_or_else(|| AppError::conflict("Email already registered"))?;

    let data = session(&state, user)?;
    Ok((StatusCode::CREATED, Json(ApiResponse::success(data, "Registration successful"))))
}

pub async fn login(
    State(state): State<AppState>,
    Json(payload): Json<LoginRequest>,
) -> ApiResult<AuthResponse> {
    let invalid = || AppError::unauthorized("Invalid email or password");
    let user = sqlx::query_as::<_, User>("SELECT * FROM users WHERE email = $1")
        .bind(payload.email.trim().to_lowercase())
        .fetch_optional(&state.db)
        .await?
        .ok_or_else(invalid)?;

    // An unreadable hash (demo accounts) counts as a wrong password.
    if !verify_password(&payload.password, &user.password_hash).unwrap_or(false) {
        return Err(invalid());
    }
    if !user.is_active {
        return Err(AppError::forbidden("Account is deactivated"));
    }
    ok(session(&state, user)?, "Login successful")
}

pub async fn me(State(state): State<AppState>, auth: AuthUser) -> ApiResult<UserResponse> {
    let user = sqlx::query_as::<_, User>("SELECT * FROM users WHERE id = $1")
        .bind(auth.id)
        .fetch_one(&state.db)
        .await?;
    ok(user.into(), "Profile")
}
