//! Product photo uploads and forgot-password by email.

use super::*;
use argon2::password_hash::rand_core::RngCore;
use axum::{body::Bytes, http::header};
use sha2::{Digest, Sha256};

const MAX_UPLOADS_PER_USER: i64 = 200;
const RESET_MINUTES: i32 = 30;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/uploads", post(create_upload))
        .route("/api/uploads/{key}", get(get_upload))
        .route("/api/auth/forgot", post(forgot_password))
        .route("/api/auth/reset", post(reset_password))
}

fn random_hex(bytes: usize) -> String {
    let mut buffer = vec![0_u8; bytes];
    OsRng.fill_bytes(&mut buffer);
    buffer.iter().map(|b| format!("{b:02x}")).collect()
}

fn token_hash(token: &str) -> String {
    Sha256::digest(token.as_bytes()).iter().map(|b| format!("{b:02x}")).collect()
}

/// The type is read from the file itself; the Content-Type sent by the client is ignored.
fn image_mime(data: &[u8]) -> Option<&'static str> {
    if data.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("image/jpeg")
    } else if data.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]) {
        Some("image/png")
    } else if data.len() > 12 && &data[..4] == b"RIFF" && &data[8..12] == b"WEBP" {
        Some("image/webp")
    } else {
        None
    }
}

async fn create_upload(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> ApiResult<(StatusCode, Json<Value>)> {
    let user = authenticate(&state, &headers).await?;
    if user.role != "admin" {
        seller_shop(&state, &user).await?;
    }
    let mime = image_mime(&body).ok_or_else(|| bad("Photo must be a JPEG, PNG or WebP image"))?;
    let used = sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM uploads WHERE owner_id = $1")
        .bind(user.id)
        .fetch_one(&state.pool)
        .await?;
    if used >= MAX_UPLOADS_PER_USER {
        return Err(ApiError::Conflict("Photo limit reached".to_string()));
    }
    let key = random_hex(16);
    sqlx::query("INSERT INTO uploads (key, owner_id, mime, data) VALUES ($1, $2, $3, $4)")
        .bind(&key)
        .bind(user.id)
        .bind(mime)
        .bind(body.to_vec())
        .execute(&state.pool)
        .await?;
    // A path, not a full address, so photos keep working when the site moves to a new domain.
    Ok((StatusCode::CREATED, Json(json!({"url": format!("/api/uploads/{key}")}))))
}

async fn get_upload(
    State(state): State<AppState>,
    Path(key): Path<String>,
) -> ApiResult<Response> {
    let (mime, data) = sqlx::query_as::<_, (String, Vec<u8>)>(
        "SELECT mime, data FROM uploads WHERE key = $1",
    )
    .bind(key)
    .fetch_optional(&state.pool)
    .await?
    .ok_or(ApiError::NotFound)?;
    Ok((
        [
            (header::CONTENT_TYPE, mime),
            (header::CACHE_CONTROL, "public, max-age=31536000, immutable".to_string()),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff".to_string()),
        ],
        data,
    )
        .into_response())
}

#[derive(Deserialize)]
struct ForgotInput {
    email: String,
}

/// Answers the same way whether or not the address has an account.
async fn forgot_password(
    State(state): State<AppState>,
    Json(input): Json<ForgotInput>,
) -> ApiResult<Json<Value>> {
    if !phase3::email_configured(&state) {
        return Err(ApiError::Conflict(
            "Password reset email is not set up on this server".to_string(),
        ));
    }
    let email = input.email.trim().to_lowercase();
    if !valid_email(&email) {
        return Err(bad("Enter a valid email address"));
    }
    let user_id = sqlx::query_scalar::<_, i64>(
        "SELECT id FROM users u WHERE lower(email) = $1 AND status = 'active'
           AND NOT EXISTS (SELECT 1 FROM password_resets r
                           WHERE r.user_id = u.id AND r.created_at > now() - interval '2 minutes')",
    )
    .bind(&email)
    .fetch_optional(&state.pool)
    .await?;
    if let Some(user_id) = user_id {
        let token = random_hex(32);
        sqlx::query(
            "INSERT INTO password_resets (token_hash, user_id, expires_at)
             VALUES ($1, $2, now() + make_interval(mins => $3))",
        )
        .bind(token_hash(&token))
        .bind(user_id)
        .bind(RESET_MINUTES)
        .execute(&state.pool)
        .await?;
        let body = format!(
            "Open this link to choose a new password. It works once, for {RESET_MINUTES} minutes.\n\n\
             {}/#/reset?token={token}\n\n\
             नयाँ पासवर्ड राख्न माथिको लिङ्क खोल्नुहोस्।\n\n\
             If you did not ask for this, ignore this email.",
            state.config.public_web_url
        );
        // Sent directly, not through the outbox, so the link is never written to the database.
        tokio::spawn(async move {
            if let Err(error) =
                phase3::send_email(&state, &email, "Reset your Aruvaam password", &body).await
            {
                tracing::warn!(%error, "password reset email failed");
            }
        });
    }
    Ok(Json(json!({"ok": true})))
}

#[derive(Deserialize)]
struct ResetInput {
    token: String,
    password: String,
}

async fn reset_password(
    State(state): State<AppState>,
    Json(input): Json<ResetInput>,
) -> ApiResult<Json<Value>> {
    if input.password.len() < 8 || input.password.len() > 128 {
        return Err(bad("Password must be 8 to 128 characters"));
    }
    let new_hash = hash_password(&input.password)?;
    let mut tx = state.pool.begin().await?;
    let user_id = sqlx::query_scalar::<_, i64>(
        "UPDATE password_resets SET used_at = now()
         WHERE token_hash = $1 AND used_at IS NULL AND expires_at > now()
         RETURNING user_id",
    )
    .bind(token_hash(input.token.trim()))
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(|| bad("This reset link is invalid or has expired"))?;
    // password_changed_at signs out every session opened before the reset.
    sqlx::query("UPDATE users SET password_hash = $1, password_changed_at = now() WHERE id = $2")
        .bind(new_hash)
        .bind(user_id)
        .execute(&mut *tx)
        .await?;
    sqlx::query("UPDATE password_resets SET used_at = now() WHERE user_id = $1 AND used_at IS NULL")
        .bind(user_id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(Json(json!({"ok": true})))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_real_images_are_accepted() {
        assert_eq!(image_mime(&[0xFF, 0xD8, 0xFF, 0xE0]), Some("image/jpeg"));
        assert_eq!(image_mime(b"RIFF\0\0\0\0WEBPVP8 "), Some("image/webp"));
        assert_eq!(image_mime(b"<svg onload=alert(1)>"), None);
        assert_eq!(image_mime(b""), None);
    }
}
