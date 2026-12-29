use argon2::{
    password_hash::{rand_core::OsRng, SaltString},
    Argon2, PasswordHash, PasswordHasher, PasswordVerifier,
};
use axum::{
    extract::{ConnectInfo, Path, Query, Request, State},
    http::{
        header::{AUTHORIZATION, CONTENT_TYPE},
        HeaderMap, HeaderValue, Method, StatusCode,
    },
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{get, patch, post},
    Json, Router,
};
use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::{postgres::PgPoolOptions, FromRow, PgPool};
use std::{
    collections::HashMap,
    net::SocketAddr,
    sync::{Arc, Mutex},
    time::{Duration as StdDuration, Instant},
};
use tower_http::{cors::CorsLayer, limit::RequestBodyLimitLayer, services::ServeDir};

mod account;
mod phase3;

#[derive(Clone)]
struct Config {
    database_url: String,
    jwt_secret: String,
    jwt_expiry_hours: i64,
    host: String,
    port: u16,
    cors_origins: Vec<String>,
    delivery_fee_paisa: i64,
    seed_demo: bool,
    public_web_url: String,
    public_api_url: String,
    free_delivery_threshold_paisa: i64,
    default_commission_bps: i64,
    payment_fee_bps: i64,
    settlement_reserve_days: i64,
    return_window_days: i64,
    product_moderation_required: bool,
    admin_email: Option<String>,
    admin_password: Option<String>,
    admin_name: String,
    esewa_env: String,
    esewa_product_code: String,
    esewa_secret_key: String,
    khalti_env: String,
    khalti_secret_key: String,
    smtp_host: Option<String>,
    smtp_port: u16,
    smtp_username: Option<String>,
    smtp_password: Option<String>,
    smtp_from: String,
    email_api_key: Option<String>,
    email_api_url: String,
    client_ip_header: Option<String>,
    frontend_dir: Option<String>,
}

#[derive(Clone)]
struct AppState {
    pool: PgPool,
    config: Arc<Config>,
    rate: Arc<Mutex<HashMap<String, (Instant, u32)>>>,
}

#[derive(Debug)]
enum ApiError {
    BadRequest(String),
    Unauthorized,
    NotFound,
    Conflict(String),
    TooManyRequests,
    Internal(String),
}

type ApiResult<T> = Result<T, ApiError>;

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let (status, code, message) = match self {
            ApiError::BadRequest(m) => (StatusCode::BAD_REQUEST, "bad_request", m),
            ApiError::Unauthorized => (StatusCode::UNAUTHORIZED, "unauthorized", "Sign in required".to_string()),
            ApiError::NotFound => (StatusCode::NOT_FOUND, "not_found", "Resource not found".to_string()),
            ApiError::Conflict(m) => (StatusCode::CONFLICT, "conflict", m),
            ApiError::TooManyRequests => (StatusCode::TOO_MANY_REQUESTS, "too_many_requests", "Too many requests, try again shortly".to_string()),
            ApiError::Internal(m) => {
                tracing::error!(error = %m, "internal error");
                (StatusCode::INTERNAL_SERVER_ERROR, "internal_error", "Something went wrong".to_string())
            }
        };
        (status, Json(json!({"error": {"code": code, "message": message}}))).into_response()
    }
}

impl std::fmt::Display for ApiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{self:?}")
    }
}
impl std::error::Error for ApiError {}

impl From<sqlx::Error> for ApiError {
    fn from(err: sqlx::Error) -> Self {
        match err {
            sqlx::Error::RowNotFound => ApiError::NotFound,
            sqlx::Error::Database(ref db) if db.is_unique_violation() => {
                ApiError::Conflict("That record already exists".to_string())
            }
            other => ApiError::Internal(other.to_string()),
        }
    }
}

#[derive(Clone, FromRow)]
struct UserRow {
    id: i64,
    email: String,
    password_hash: String,
    full_name: String,
    phone: Option<String>,
    role: String,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
}

#[derive(Serialize)]
struct UserPublic {
    id: i64,
    email: String,
    full_name: String,
    phone: Option<String>,
    role: String,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
}

impl From<UserRow> for UserPublic {
    fn from(u: UserRow) -> Self {
        Self { id: u.id, email: u.email, full_name: u.full_name, phone: u.phone, role: u.role, created_at: u.created_at, updated_at: u.updated_at }
    }
}

#[derive(Clone, Serialize, FromRow)]
struct ShopRow {
    id: i64, owner_id: i64, name: String, slug: String,
    description: Option<String>, phone: Option<String>, district: Option<String>,
    municipality: Option<String>, street_address: Option<String>, status: String,
    created_at: DateTime<Utc>, updated_at: DateTime<Utc>,
}

#[derive(Clone, Serialize, FromRow)]
struct CategoryRow {
    id: i64, name: String, slug: String,
    created_at: DateTime<Utc>, updated_at: DateTime<Utc>,
}

#[derive(Clone, Serialize, FromRow)]
struct ProductRow {
    id: i64, shop_id: i64, category_id: i64, name: String, slug: String,
    description: Option<String>, price_paisa: i64, stock: i32,
    image_url: Option<String>, status: String,
    created_at: DateTime<Utc>, updated_at: DateTime<Utc>,
    shop_name: Option<String>, category_name: Option<String>,
}

#[derive(Clone, Serialize, FromRow)]
struct OrderRow {
    id: i64, checkout_id: i64, customer_id: i64, shop_id: i64, status: String,
    subtotal_paisa: i64, delivery_fee_paisa: i64, total_paisa: i64,
    payment_method: String, payment_status: String,
    delivery_full_name: String, delivery_phone: String, delivery_district: String,
    delivery_municipality: String, delivery_street: String,
    delivery_landmark: Option<String>,
    discount_paisa: i64,
    commission_paisa: i64,
    payment_fee_paisa: i64,
    seller_net_paisa: i64,
    refunded_paisa: i64,
    delivered_at: Option<DateTime<Utc>>,
    created_at: DateTime<Utc>, updated_at: DateTime<Utc>,
    shop_name: Option<String>,
}

#[derive(Clone, Serialize, FromRow)]
struct OrderItemRow {
    id: i64, order_id: i64, product_id: i64, product_name: String,
    unit_price_paisa: i64, quantity: i32, line_total_paisa: i64,
    variant_id: Option<i64>, variant_name: Option<String>,
    created_at: DateTime<Utc>,
}

#[derive(Serialize)]
struct OrderResponse {
    #[serde(flatten)]
    order: OrderRow,
    items: Vec<OrderItemRow>,
}

#[derive(Serialize)]
struct ListResponse<T> { data: Vec<T>, page: i64, per_page: i64, total: i64 }

#[derive(Serialize, Deserialize)]
struct Claims { sub: i64, email: String, role: String, iat: usize, exp: usize }

#[derive(Deserialize)]
struct RegisterInput {
    email: String, password: String, full_name: String,
    phone: Option<String>, account_type: Option<String>,
}

#[derive(Deserialize)]
struct LoginInput { email: String, password: String }

#[derive(Deserialize)]
struct ShopInput {
    name: Option<String>, slug: Option<String>, description: Option<String>,
    phone: Option<String>, district: Option<String>, municipality: Option<String>,
    street_address: Option<String>,
    legal_name: Option<String>, pan_vat_number: Option<String>,
    payout_method: Option<String>, payout_account_name: Option<String>,
    payout_account_number: Option<String>, payout_bank_name: Option<String>,
}

#[derive(Deserialize)]
struct ProductInput {
    category_id: Option<i64>, name: Option<String>, slug: Option<String>,
    description: Option<String>, price_paisa: Option<i64>, stock: Option<i32>,
    image_url: Option<String>, status: Option<String>,
    brand: Option<String>, sku: Option<String>,
    compare_at_price_paisa: Option<i64>, sale_price_paisa: Option<i64>,
    sale_starts_at: Option<DateTime<Utc>>, sale_ends_at: Option<DateTime<Utc>>,
    highlights: Option<String>, specifications: Option<Value>,
    low_stock_threshold: Option<i32>,
}

#[derive(Deserialize)]
struct SellerOrderQuery { status: Option<String> }

fn bad(message: &str) -> ApiError { ApiError::BadRequest(message.to_string()) }

fn clean_required(value: Option<String>, field: &str, min: usize, max: usize) -> ApiResult<String> {
    let value = value.unwrap_or_default().trim().to_string();
    if value.chars().count() < min || value.chars().count() > max {
        return Err(bad(&format!("{field} must be {min} to {max} characters")));
    }
    Ok(value)
}

fn clean_optional(value: Option<String>, max: usize) -> ApiResult<Option<String>> {
    match value {
        Some(v) => {
            let v = v.trim().to_string();
            if v.is_empty() { Ok(None) }
            else if v.chars().count() > max { Err(bad("A field is too long")) }
            else { Ok(Some(v)) }
        }
        None => Ok(None),
    }
}

fn valid_email(email: &str) -> bool {
    let mut parts = email.split('@');
    match (parts.next(), parts.next(), parts.next()) {
        (Some(local), Some(domain), None) => {
            !local.is_empty() && domain.contains('.') && !email.contains(char::is_whitespace)
        }
        _ => false,
    }
}

fn valid_phone(phone: &str) -> bool {
    let digits: String = phone.chars().filter(|c| c.is_ascii_digit()).collect();
    (10..=13).contains(&digits.len())
}

fn slugify(input: &str) -> String {
    let mut out = String::new();
    let mut last_dash = false;
    for ch in input.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            last_dash = false;
        } else if !out.is_empty() && !last_dash {
            out.push('-');
            last_dash = true;
        }
    }
    out.trim_matches('-').chars().take(120).collect()
}

fn hash_password(password: &str) -> ApiResult<String> {
    let salt = SaltString::generate(&mut OsRng);
    Argon2::default().hash_password(password.as_bytes(), &salt)
        .map(|h| h.to_string())
        .map_err(|e| ApiError::Internal(e.to_string()))
}

fn verify_password(password: &str, hash: &str) -> bool {
    match PasswordHash::new(hash) {
        Ok(parsed) => Argon2::default().verify_password(password.as_bytes(), &parsed).is_ok(),
        Err(_) => false,
    }
}

fn make_token(state: &AppState, user: &UserRow) -> ApiResult<String> {
    let now = Utc::now();
    let claims = Claims {
        sub: user.id,
        email: user.email.clone(),
        role: user.role.clone(),
        iat: usize::try_from(now.timestamp()).unwrap_or(0),
        exp: usize::try_from((now + Duration::hours(state.config.jwt_expiry_hours)).timestamp()).unwrap_or(0),
    };
    jsonwebtoken::encode(
        &jsonwebtoken::Header::default(), &claims,
        &jsonwebtoken::EncodingKey::from_secret(state.config.jwt_secret.as_bytes()),
    ).map_err(|e| ApiError::Internal(e.to_string()))
}

async fn authenticate(state: &AppState, headers: &HeaderMap) -> ApiResult<UserRow> {
    let value = headers.get(AUTHORIZATION).and_then(|v| v.to_str().ok())
        .ok_or(ApiError::Unauthorized)?;
    let token = value.strip_prefix("Bearer ").ok_or(ApiError::Unauthorized)?;
    let data = jsonwebtoken::decode::<Claims>(
        token,
        &jsonwebtoken::DecodingKey::from_secret(state.config.jwt_secret.as_bytes()),
        &jsonwebtoken::Validation::default(),
    ).map_err(|_| ApiError::Unauthorized)?;
    let user = sqlx::query_as::<_, UserRow>("SELECT * FROM users WHERE id = $1")
        .bind(data.claims.sub)
        .fetch_optional(&state.pool).await?
        .ok_or(ApiError::Unauthorized)?;
    let (account_status, password_changed_at) = sqlx::query_as::<_, (String, Option<DateTime<Utc>>)>(
        "SELECT status, password_changed_at FROM users WHERE id = $1")
        .bind(user.id).fetch_one(&state.pool).await?;
    if account_status != "active" { return Err(ApiError::Unauthorized); }
    let issued_at = i64::try_from(data.claims.iat).unwrap_or(0);
    if password_changed_at.is_some_and(|changed| issued_at < changed.timestamp()) {
        return Err(ApiError::Unauthorized);
    }
    Ok(user)
}

async fn seller_shop(state: &AppState, user: &UserRow) -> ApiResult<ShopRow> {
    sqlx::query_as::<_, ShopRow>("SELECT * FROM shops WHERE owner_id = $1")
        .bind(user.id)
        .fetch_optional(&state.pool).await?
        .ok_or(ApiError::NotFound)
}

fn auth_response(state: &AppState, user: UserRow) -> ApiResult<Json<Value>> {
    let token = make_token(state, &user)?;
    Ok(Json(json!({"token": token, "user": UserPublic::from(user)})))
}

async fn health(State(state): State<AppState>) -> ApiResult<Json<Value>> {
    sqlx::query_scalar::<_, i32>("SELECT 1").fetch_one(&state.pool).await?;
    Ok(Json(json!({"status": "ok", "database": "ok"})))
}

async fn register(State(state): State<AppState>, Json(input): Json<RegisterInput>)
    -> ApiResult<(StatusCode, Json<Value>)> {
    let email = input.email.trim().to_lowercase();
    if !valid_email(&email) { return Err(bad("Enter a valid email address")); }
    if input.password.len() < 8 || input.password.len() > 128 {
        return Err(bad("Password must be 8 to 128 characters"));
    }
    let full_name = clean_required(Some(input.full_name), "Full name", 2, 100)?;
    let phone = clean_optional(input.phone, 20)?;
    if let Some(ref p) = phone {
        if !valid_phone(p) { return Err(bad("Enter a valid phone number")); }
    }
    let role = match input.account_type.as_deref() {
        Some("seller") => "seller",
        Some("customer") | None => "customer",
        _ => return Err(bad("account_type must be customer or seller")),
    };
    let user = sqlx::query_as::<_, UserRow>(
        "INSERT INTO users (email, password_hash, full_name, phone, role)
         VALUES ($1, $2, $3, $4, $5) RETURNING *")
        .bind(email).bind(hash_password(&input.password)?)
        .bind(full_name).bind(phone).bind(role)
        .fetch_one(&state.pool).await?;
    phase3::notify_best_effort(&state, user.id, "welcome", "Welcome to Aruvaam",
        "Your Aruvaam account is ready.", Some("/#/")).await;
    Ok((StatusCode::CREATED, auth_response(&state, user)?))
}

async fn login(State(state): State<AppState>, Json(input): Json<LoginInput>)
    -> ApiResult<Json<Value>> {
    let email = input.email.trim().to_lowercase();
    let user = sqlx::query_as::<_, UserRow>("SELECT * FROM users WHERE lower(email) = $1")
        .bind(email).fetch_optional(&state.pool).await?
        .ok_or(ApiError::Unauthorized)?;
    if !verify_password(&input.password, &user.password_hash) {
        return Err(ApiError::Unauthorized);
    }
    let account_status = sqlx::query_scalar::<_, String>(
        "SELECT status FROM users WHERE id = $1")
        .bind(user.id).fetch_one(&state.pool).await?;
    if account_status != "active" {
        return Err(ApiError::Conflict("This account is suspended".to_string()));
    }
    sqlx::query("UPDATE users SET last_login_at = now() WHERE id = $1")
        .bind(user.id).execute(&state.pool).await?;
    auth_response(&state, user)
}

async fn me(State(state): State<AppState>, headers: HeaderMap) -> ApiResult<Json<Value>> {
    let user = authenticate(&state, &headers).await?;
    Ok(Json(json!({"user": UserPublic::from(user)})))
}

async fn list_categories(State(state): State<AppState>) -> ApiResult<Json<Value>> {
    let rows = sqlx::query_as::<_, CategoryRow>("SELECT * FROM categories ORDER BY name ASC")
        .fetch_all(&state.pool).await?;
    Ok(Json(json!({"data": rows})))
}

const PRODUCT_SELECT: &str = "SELECT p.*, s.name AS shop_name, c.name AS category_name
    FROM products p JOIN shops s ON s.id = p.shop_id
    JOIN categories c ON c.id = p.category_id";

async fn list_shops(State(state): State<AppState>) -> ApiResult<Json<Value>> {
    let rows = sqlx::query_as::<_, ShopRow>(
        "SELECT * FROM shops WHERE status = 'active' ORDER BY created_at DESC LIMIT 100")
        .fetch_all(&state.pool).await?;
    Ok(Json(json!({"data": rows})))
}

/// What anyone may see on a seller's shop page. The owner's account is left out.
async fn get_shop(State(state): State<AppState>, Path(id): Path<i64>)
    -> ApiResult<Json<Value>> {
    let shop = sqlx::query_scalar::<_, Value>(
        "SELECT jsonb_build_object(
            'id', s.id, 'name', s.name, 'slug', s.slug, 'description', s.description,
            'phone', s.phone, 'district', s.district, 'municipality', s.municipality,
            'street_address', s.street_address, 'logo_url', s.logo_url, 'banner_url', s.banner_url,
            'return_policy', s.return_policy, 'shipping_policy', s.shipping_policy,
            'rating_avg', s.rating_avg::float8, 'rating_count', s.rating_count,
            'vacation_mode', s.vacation_mode, 'vacation_message', s.vacation_message,
            'product_count', (SELECT COUNT(*) FROM products p WHERE p.shop_id = s.id
                              AND p.status = 'active' AND p.moderation_status = 'approved'))
         FROM shops s WHERE s.id = $1 AND s.status = 'active'")
        .bind(id).fetch_optional(&state.pool).await?
        .ok_or(ApiError::NotFound)?;
    Ok(Json(shop))
}

async fn get_seller_shop(State(state): State<AppState>, headers: HeaderMap)
    -> ApiResult<Json<ShopRow>> {
    let user = authenticate(&state, &headers).await?;
    Ok(Json(seller_shop(&state, &user).await?))
}

async fn create_seller_shop(State(state): State<AppState>, headers: HeaderMap,
    Json(input): Json<ShopInput>) -> ApiResult<(StatusCode, Json<ShopRow>)> {
    let user = authenticate(&state, &headers).await?;
    let name = clean_required(input.name, "Shop name", 2, 120)?;
    let slug = slugify(input.slug.as_deref().unwrap_or(&name));
    if slug.is_empty() { return Err(bad("Shop slug could not be generated")); }
    let mut tx = state.pool.begin().await?;
    let shop = sqlx::query_as::<_, ShopRow>(
        "INSERT INTO shops
            (owner_id, name, slug, description, phone, district, municipality, street_address, status)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, 'pending') RETURNING *")
        .bind(user.id).bind(name).bind(slug)
        .bind(clean_optional(input.description, 2000)?)
        .bind(clean_optional(input.phone, 20)?)
        .bind(clean_optional(input.district, 100)?)
        .bind(clean_optional(input.municipality, 100)?)
        .bind(clean_optional(input.street_address, 300)?)
        .fetch_one(&mut *tx).await?;
    sqlx::query("UPDATE users SET role = 'seller' WHERE id = $1 AND role = 'customer'")
        .bind(user.id).execute(&mut *tx).await?;
    sqlx::query(
        "INSERT INTO seller_profiles (user_id, shop_id, legal_name, pan_vat_number, verification_status)
         VALUES ($1, $2, $3, $4, 'pending')
         ON CONFLICT (user_id) DO UPDATE SET shop_id = EXCLUDED.shop_id,
             legal_name = COALESCE(EXCLUDED.legal_name, seller_profiles.legal_name),
             pan_vat_number = COALESCE(EXCLUDED.pan_vat_number, seller_profiles.pan_vat_number)")
        .bind(user.id).bind(shop.id)
        .bind(clean_optional(input.legal_name.clone(), 160)?)
        .bind(clean_optional(input.pan_vat_number.clone(), 40)?)
        .execute(&mut *tx).await?;
    if input.payout_account_number.as_deref().map(str::trim).filter(|v| !v.is_empty()).is_some() {
        sqlx::query(
            "INSERT INTO payout_accounts
                (shop_id, method, account_name, account_number, bank_name, is_primary, verification_status)
             VALUES ($1, $2, $3, $4, $5, true, 'pending')")
            .bind(shop.id)
            .bind(clean_optional(input.payout_method.clone(), 30)?.unwrap_or_else(|| "bank".to_string()))
            .bind(clean_optional(input.payout_account_name.clone(), 160)?)
            .bind(clean_optional(input.payout_account_number.clone(), 80)?)
            .bind(clean_optional(input.payout_bank_name.clone(), 120)?)
            .execute(&mut *tx).await?;
    }
    tx.commit().await?;
    phase3::notify_admins_best_effort(&state, "seller_pending", "Seller awaiting approval",
        &format!("{} applied to sell on Aruvaam.", shop.name), Some("/#/admin")).await;
    Ok((StatusCode::CREATED, Json(shop)))
}

async fn update_seller_shop(State(state): State<AppState>, headers: HeaderMap,
    Json(input): Json<ShopInput>) -> ApiResult<Json<ShopRow>> {
    let user = authenticate(&state, &headers).await?;
    let existing = seller_shop(&state, &user).await?;
    let name = clean_required(input.name.or(Some(existing.name)), "Shop name", 2, 120)?;
    let slug = slugify(input.slug.as_deref().unwrap_or(&existing.slug));
    if slug.is_empty() { return Err(bad("Shop slug could not be generated")); }
    let shop = sqlx::query_as::<_, ShopRow>(
        "UPDATE shops SET name = $1, slug = $2, description = $3, phone = $4,
            district = $5, municipality = $6, street_address = $7
         WHERE id = $8 RETURNING *")
        .bind(name).bind(slug)
        .bind(clean_optional(input.description.or(existing.description), 2000)?)
        .bind(clean_optional(input.phone.or(existing.phone), 20)?)
        .bind(clean_optional(input.district.or(existing.district), 100)?)
        .bind(clean_optional(input.municipality.or(existing.municipality), 100)?)
        .bind(clean_optional(input.street_address.or(existing.street_address), 300)?)
        .bind(existing.id)
        .fetch_one(&state.pool).await?;
    if input.legal_name.is_some() || input.pan_vat_number.is_some() {
        sqlx::query(
            "INSERT INTO seller_profiles (user_id, shop_id, legal_name, pan_vat_number)
             VALUES ($1, $2, $3, $4)
             ON CONFLICT (user_id) DO UPDATE SET
                 legal_name = COALESCE(EXCLUDED.legal_name, seller_profiles.legal_name),
                 pan_vat_number = COALESCE(EXCLUDED.pan_vat_number, seller_profiles.pan_vat_number)")
            .bind(user.id).bind(shop.id)
            .bind(clean_optional(input.legal_name.clone(), 160)?)
            .bind(clean_optional(input.pan_vat_number.clone(), 40)?)
            .execute(&state.pool).await?;
    }
    Ok(Json(shop))
}

async fn list_seller_products(State(state): State<AppState>, headers: HeaderMap)
    -> ApiResult<Json<Value>> {
    let user = authenticate(&state, &headers).await?;
    let shop = seller_shop(&state, &user).await?;
    let rows = sqlx::query_as::<_, ProductRow>(&format!(
        "{PRODUCT_SELECT} WHERE p.shop_id = $1 AND p.status <> 'archived'
         ORDER BY p.created_at DESC LIMIT 200"))
        .bind(shop.id).fetch_all(&state.pool).await?;
    Ok(Json(json!({"data": rows})))
}

async fn ensure_category(state: &AppState, category_id: i64) -> ApiResult<()> {
    let exists = sqlx::query_scalar::<_, i64>("SELECT id FROM categories WHERE id = $1")
        .bind(category_id).fetch_optional(&state.pool).await?;
    if exists.is_none() { return Err(bad("Category does not exist")); }
    Ok(())
}

fn validate_product_fields(name: &str, price_paisa: i64, stock: i32, status: &str)
    -> ApiResult<()> {
    if name.chars().count() < 2 || name.chars().count() > 180 {
        return Err(bad("Product name must be 2 to 180 characters"));
    }
    if price_paisa < 0 { return Err(bad("Price cannot be negative")); }
    if stock < 0 { return Err(bad("Stock cannot be negative")); }
    if !matches!(status, "draft" | "active") {
        return Err(bad("Status must be draft or active"));
    }
    Ok(())
}

async fn create_seller_product(State(state): State<AppState>, headers: HeaderMap,
    Json(input): Json<ProductInput>) -> ApiResult<(StatusCode, Json<ProductRow>)> {
    let user = authenticate(&state, &headers).await?;
    let shop = seller_shop(&state, &user).await?;
    let category_id = input.category_id.ok_or_else(|| bad("Category is required"))?;
    ensure_category(&state, category_id).await?;
    let name = clean_required(input.name, "Product name", 2, 180)?;
    let slug = slugify(input.slug.as_deref().unwrap_or(&name));
    if slug.is_empty() { return Err(bad("Product slug could not be generated")); }
    let price_paisa = input.price_paisa.ok_or_else(|| bad("Price is required"))?;
    let stock = input.stock.unwrap_or(0);
    let status = input.status.unwrap_or_else(|| "active".to_string());
    validate_product_fields(&name, price_paisa, stock, &status)?;
    if status == "active" && shop.status != "active" {
        return Err(ApiError::Conflict(
            "Your shop must be approved before products can go live. Save this as a draft for now.".to_string()));
    }
    let image_url = clean_optional(input.image_url.clone(), 1000)?;
    let moderation_status = if state.config.product_moderation_required { "pending" } else { "approved" };
    let id = sqlx::query_scalar::<_, i64>(
        "INSERT INTO products
            (shop_id, category_id, name, slug, description, price_paisa, stock, image_url, status,
             brand, sku, compare_at_price_paisa, sale_price_paisa, sale_starts_at, sale_ends_at,
             highlights, specifications, low_stock_threshold, moderation_status)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16, $17, $18, $19)
         RETURNING id")
        .bind(shop.id).bind(category_id).bind(name).bind(slug)
        .bind(clean_optional(input.description.clone(), 5000)?)
        .bind(price_paisa).bind(stock)
        .bind(&image_url)
        .bind(status)
        .bind(clean_optional(input.brand.clone(), 120)?)
        .bind(clean_optional(input.sku.clone(), 80)?)
        .bind(input.compare_at_price_paisa)
        .bind(input.sale_price_paisa)
        .bind(input.sale_starts_at).bind(input.sale_ends_at)
        .bind(clean_optional(input.highlights.clone(), 2000)?)
        .bind(input.specifications.clone().unwrap_or_else(|| json!({})))
        .bind(input.low_stock_threshold.unwrap_or(5).max(0))
        .bind(moderation_status)
        .fetch_one(&state.pool).await?;
    if stock != 0 {
        sqlx::query(
            "INSERT INTO inventory_movements (shop_id, product_id, delta, reason, reference_type, created_by)
             VALUES ($1, $2, $3, 'initial_stock', 'product', $4)")
            .bind(shop.id).bind(id).bind(stock).bind(user.id)
            .execute(&state.pool).await?;
    }
    if let Some(url) = image_url {
        sqlx::query(
            "INSERT INTO product_images (product_id, url, sort_order, is_primary)
             VALUES ($1, $2, 0, true) ON CONFLICT DO NOTHING")
            .bind(id).bind(url).execute(&state.pool).await?;
    }
    let row = sqlx::query_as::<_, ProductRow>(&format!("{PRODUCT_SELECT} WHERE p.id = $1"))
        .bind(id).fetch_one(&state.pool).await?;
    Ok((StatusCode::CREATED, Json(row)))
}

async fn update_seller_product(State(state): State<AppState>, headers: HeaderMap,
    Path(id): Path<i64>, Json(input): Json<ProductInput>) -> ApiResult<Json<ProductRow>> {
    let user = authenticate(&state, &headers).await?;
    let shop = seller_shop(&state, &user).await?;
    let existing = sqlx::query_as::<_, ProductRow>(&format!(
        "{PRODUCT_SELECT} WHERE p.id = $1 AND p.shop_id = $2"))
        .bind(id).bind(shop.id).fetch_optional(&state.pool).await?
        .ok_or(ApiError::NotFound)?;
    let category_id = input.category_id.unwrap_or(existing.category_id);
    ensure_category(&state, category_id).await?;
    let name = clean_required(input.name.or(Some(existing.name)), "Product name", 2, 180)?;
    let slug = slugify(input.slug.as_deref().unwrap_or(&existing.slug));
    if slug.is_empty() { return Err(bad("Product slug could not be generated")); }
    let price_paisa = input.price_paisa.unwrap_or(existing.price_paisa);
    let stock = input.stock.unwrap_or(existing.stock);
    let status = input.status.unwrap_or_else(|| existing.status.clone());
    validate_product_fields(&name, price_paisa, stock, &status)?;
    if status == "active" && shop.status != "active" {
        return Err(ApiError::Conflict(
            "Your shop must be approved before products can go live.".to_string()));
    }
    sqlx::query(
        "UPDATE products SET category_id = $1, name = $2, slug = $3, description = $4,
            price_paisa = $5, stock = $6, image_url = $7, status = $8,
            brand = COALESCE($9, brand), sku = COALESCE($10, sku),
            compare_at_price_paisa = COALESCE($11, compare_at_price_paisa),
            sale_price_paisa = COALESCE($12, sale_price_paisa),
            sale_starts_at = COALESCE($13, sale_starts_at),
            sale_ends_at = COALESCE($14, sale_ends_at),
            highlights = COALESCE($15, highlights),
            specifications = COALESCE($16, specifications),
            low_stock_threshold = COALESCE($17, low_stock_threshold)
         WHERE id = $18 AND shop_id = $19")
        .bind(category_id).bind(name).bind(slug)
        .bind(clean_optional(input.description.clone().or(existing.description.clone()), 5000)?)
        .bind(price_paisa).bind(stock)
        .bind(clean_optional(input.image_url.clone().or(existing.image_url.clone()), 1000)?)
        .bind(status)
        .bind(clean_optional(input.brand.clone(), 120)?)
        .bind(clean_optional(input.sku.clone(), 80)?)
        .bind(input.compare_at_price_paisa)
        .bind(input.sale_price_paisa)
        .bind(input.sale_starts_at).bind(input.sale_ends_at)
        .bind(clean_optional(input.highlights.clone(), 2000)?)
        .bind(input.specifications.clone())
        .bind(input.low_stock_threshold.map(|v| v.max(0)))
        .bind(id).bind(shop.id)
        .execute(&state.pool).await?;
    if stock != existing.stock {
        sqlx::query(
            "INSERT INTO inventory_movements (shop_id, product_id, delta, reason, reference_type, created_by)
             VALUES ($1, $2, $3, 'manual_adjustment', 'product', $4)")
            .bind(shop.id).bind(id).bind(stock - existing.stock).bind(user.id)
            .execute(&state.pool).await?;
    }
    let row = sqlx::query_as::<_, ProductRow>(&format!("{PRODUCT_SELECT} WHERE p.id = $1"))
        .bind(id).fetch_one(&state.pool).await?;
    Ok(Json(row))
}

async fn delete_seller_product(State(state): State<AppState>, headers: HeaderMap,
    Path(id): Path<i64>) -> ApiResult<Json<Value>> {
    let user = authenticate(&state, &headers).await?;
    let shop = seller_shop(&state, &user).await?;
    let result = sqlx::query(
        "UPDATE products SET status = 'archived' WHERE id = $1 AND shop_id = $2")
        .bind(id).bind(shop.id).execute(&state.pool).await?;
    if result.rows_affected() == 0 { return Err(ApiError::NotFound); }
    Ok(Json(json!({"ok": true})))
}

const ORDER_SELECT: &str = "SELECT o.*, s.name AS shop_name
    FROM orders o JOIN shops s ON s.id = o.shop_id";

async fn orders_with_items(pool: &PgPool, orders: Vec<OrderRow>)
    -> ApiResult<Vec<OrderResponse>> {
    let mut out = Vec::with_capacity(orders.len());
    for order in orders {
        let items = sqlx::query_as::<_, OrderItemRow>(
            "SELECT * FROM order_items WHERE order_id = $1 ORDER BY id ASC")
            .bind(order.id).fetch_all(pool).await?;
        out.push(OrderResponse { order, items });
    }
    Ok(out)
}

async fn order_response(pool: &PgPool, order_id: i64) -> ApiResult<OrderResponse> {
    let order = sqlx::query_as::<_, OrderRow>(&format!("{ORDER_SELECT} WHERE o.id = $1"))
        .bind(order_id).fetch_optional(pool).await?
        .ok_or(ApiError::NotFound)?;
    let mut rows = orders_with_items(pool, vec![order]).await?;
    Ok(rows.remove(0))
}

async fn list_customer_orders(State(state): State<AppState>, headers: HeaderMap)
    -> ApiResult<Json<Value>> {
    let user = authenticate(&state, &headers).await?;
    let orders = sqlx::query_as::<_, OrderRow>(&format!(
        "{ORDER_SELECT} WHERE o.customer_id = $1 ORDER BY o.created_at DESC LIMIT 100"))
        .bind(user.id).fetch_all(&state.pool).await?;
    Ok(Json(json!({"data": orders_with_items(&state.pool, orders).await?})))
}

async fn get_customer_order(State(state): State<AppState>, headers: HeaderMap,
    Path(id): Path<i64>) -> ApiResult<Json<OrderResponse>> {
    let user = authenticate(&state, &headers).await?;
    let order = order_response(&state.pool, id).await?;
    if order.order.customer_id != user.id { return Err(ApiError::NotFound); }
    Ok(Json(order))
}

async fn restore_stock(tx: &mut sqlx::Transaction<'_, sqlx::Postgres>, order_id: i64)
    -> ApiResult<()> {
    let items = sqlx::query_as::<_, (i64, Option<i64>, i32)>(
        "SELECT product_id, variant_id, quantity FROM order_items WHERE order_id = $1")
        .bind(order_id).fetch_all(&mut **tx).await?;
    for (product_id, variant_id, quantity) in items {
        if let Some(variant_id) = variant_id {
            sqlx::query("UPDATE product_variants SET stock = stock + $1 WHERE id = $2")
                .bind(quantity).bind(variant_id)
                .execute(&mut **tx).await?;
        } else {
            sqlx::query("UPDATE products SET stock = stock + $1 WHERE id = $2")
                .bind(quantity).bind(product_id)
                .execute(&mut **tx).await?;
        }
        sqlx::query(
            "UPDATE products SET sold_count = GREATEST(sold_count - $1, 0) WHERE id = $2")
            .bind(i64::from(quantity)).bind(product_id)
            .execute(&mut **tx).await?;
    }
    Ok(())
}

async fn list_seller_orders(State(state): State<AppState>, headers: HeaderMap,
    Query(query): Query<SellerOrderQuery>) -> ApiResult<Json<Value>> {
    let user = authenticate(&state, &headers).await?;
    let shop = seller_shop(&state, &user).await?;
    let status = query.status.map(|v| v.trim().to_string()).filter(|v| !v.is_empty());
    if let Some(ref s) = status {
        if !matches!(s.as_str(), "pending_payment" | "pending" | "confirmed" | "packed" | "shipped" | "out_for_delivery" | "delivered" | "failed_delivery" | "cancelled" | "return_requested" | "returned") {
            return Err(bad("Invalid order status"));
        }
    }
    let orders = sqlx::query_as::<_, OrderRow>(&format!(
        "{ORDER_SELECT} WHERE o.shop_id = $1
         AND ($2::text IS NULL OR o.status = $2)
         ORDER BY o.created_at DESC LIMIT 200"))
        .bind(shop.id).bind(status).fetch_all(&state.pool).await?;
    Ok(Json(json!({"data": orders_with_items(&state.pool, orders).await?})))
}

fn valid_transition(current: &str, next: &str) -> bool {
    matches!((current, next),
        ("pending_payment", "pending") | ("pending_payment", "cancelled")
        | ("pending", "confirmed") | ("pending", "packed") | ("pending", "cancelled")
        | ("confirmed", "packed") | ("confirmed", "shipped") | ("confirmed", "cancelled")
        | ("packed", "shipped") | ("packed", "cancelled")
        | ("shipped", "out_for_delivery") | ("shipped", "delivered")
        | ("out_for_delivery", "delivered") | ("out_for_delivery", "failed_delivery")
        | ("failed_delivery", "out_for_delivery") | ("failed_delivery", "returned")
        | ("delivered", "return_requested") | ("delivered", "returned")
        | ("return_requested", "returned"))
}

/// Behind a proxy every connection comes from the proxy, so the address it reports is used instead.
/// Only set CLIENT_IP_HEADER to a header that the proxy itself writes.
fn client_ip(header: Option<&str>, headers: &HeaderMap, peer: SocketAddr) -> String {
    header
        .and_then(|name| headers.get(name))
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.rsplit(',').next())
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map_or_else(|| peer.ip().to_string(), str::to_string)
}

async fn rate_limit(State(state): State<AppState>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    request: Request, next: Next) -> Result<Response, ApiError> {
    let path = request.uri().path();
    let is_photo = request.method() == Method::GET && path.starts_with("/api/uploads/");
    if !path.starts_with("/api/") || is_photo {
        return Ok(next.run(request).await);
    }
    let (group, limit) = if path.starts_with("/api/auth") { ("auth", 30) } else { ("api", 300) };
    let ip = client_ip(state.config.client_ip_header.as_deref(), request.headers(), addr);
    let key = format!("{ip}:{group}");
    {
        let mut guard = state.rate.lock()
            .map_err(|_| ApiError::Internal("rate limiter lock poisoned".to_string()))?;
        let now = Instant::now();
        let window = StdDuration::from_secs(60);
        if guard.len() > 10_000 {
            guard.retain(|_, entry| now.duration_since(entry.0) < window);
        }
        let entry = guard.entry(key).or_insert((now, 0));
        if now.duration_since(entry.0) >= window {
            *entry = (now, 0);
        }
        entry.1 += 1;
        if entry.1 > limit { return Err(ApiError::TooManyRequests); }
    }
    Ok(next.run(request).await)
}

async fn seed_demo(pool: &PgPool) -> Result<(), Box<dyn std::error::Error>> {
    let email = "demo-seller@aruvaam.com";
    let existing = sqlx::query_scalar::<_, i64>(
        "SELECT id FROM users WHERE lower(email) = $1")
        .bind(email).fetch_optional(pool).await?;
    let seller_id = match existing {
        Some(id) => id,
        None => {
            let password = std::env::var("DEMO_SELLER_PASSWORD")
                .unwrap_or_else(|_| "demo-password-change-me".to_string());
            let hash = hash_password(&password)
                .map_err(|_| "could not hash demo seller password")?;
            sqlx::query_scalar::<_, i64>(
                "INSERT INTO users (email, password_hash, full_name, phone, role)
                 VALUES ($1, $2, 'Aruvaam Demo Seller', '9800000000', 'seller')
                 RETURNING id")
                .bind(email).bind(hash).fetch_one(pool).await?
        }
    };
    let shop_id = match sqlx::query_scalar::<_, i64>(
        "SELECT id FROM shops WHERE slug = 'aruvaam-demo-store'")
        .fetch_optional(pool).await? {
        Some(id) => id,
        None => sqlx::query_scalar::<_, i64>(
            "INSERT INTO shops
                (owner_id, name, slug, description, phone, district, municipality, street_address, status)
             VALUES ($1, 'Aruvaam Demo Store', 'aruvaam-demo-store',
                     'Demo catalog for local development only.',
                     '9800000000', 'Chitwan', 'Bharatpur', 'Demo Street', 'active')
             RETURNING id")
            .bind(seller_id).fetch_one(pool).await?,
    };
    sqlx::query(
        "INSERT INTO seller_profiles (user_id, shop_id, legal_name, pan_vat_number, verification_status, verified_at)
         VALUES ($1, $2, 'Aruvaam Demo Seller', 'DEMO-PAN', 'verified', now())
         ON CONFLICT (user_id) DO UPDATE SET verification_status = 'verified', verified_at = now()")
        .bind(seller_id).bind(shop_id).execute(pool).await?;
    sqlx::query(
        "INSERT INTO payout_accounts (shop_id, method, account_name, account_number, bank_name, is_primary, verification_status)
         SELECT $1, 'bank', 'Aruvaam Demo Seller', 'DEMO-ACCOUNT', 'Demo Bank', true, 'verified'
         WHERE NOT EXISTS (SELECT 1 FROM payout_accounts WHERE shop_id = $1)")
        .bind(shop_id).execute(pool).await?;
    let products = [
        ("groceries", "Organic Honey 500g", "organic-honey-500g", "Raw honey from local producers.", 65000_i64, 40_i32),
        ("handicrafts", "Handwoven Dhaka Topi", "handwoven-dhaka-topi", "Traditional handwoven topi.", 120000, 25),
        ("groceries", "Mustard Oil 1L", "mustard-oil-1l", "Cold pressed mustard oil.", 42000, 60),
        ("electronics", "Wireless Earbuds", "wireless-earbuds", "Bluetooth earbuds with charging case.", 249900, 30),
        ("home-living", "Bamboo Storage Basket", "bamboo-storage-basket", "Handmade bamboo basket.", 85000, 35),
        ("beauty", "Herbal Face Wash 100ml", "herbal-face-wash-100ml", "Gentle herbal face wash.", 35000, 80),
    ];
    for (category_slug, name, slug, description, price_paisa, stock) in products {
        let category_id = sqlx::query_scalar::<_, i64>(
            "SELECT id FROM categories WHERE slug = $1")
            .bind(category_slug).fetch_one(pool).await?;
        sqlx::query(
            "INSERT INTO products
                (shop_id, category_id, name, slug, description, price_paisa, stock, status)
             VALUES ($1, $2, $3, $4, $5, $6, $7, 'active')
             ON CONFLICT (shop_id, slug) DO NOTHING")
            .bind(shop_id).bind(category_id).bind(name).bind(slug)
            .bind(description).bind(price_paisa).bind(stock)
            .execute(pool).await?;
    }
    Ok(())
}

fn env_opt(name: &str) -> Option<String> {
    std::env::var(name).ok().map(|v| v.trim().to_string()).filter(|v| !v.is_empty())
}

fn env_i64(name: &str, default: i64) -> i64 {
    std::env::var(name).ok().and_then(|v| v.parse().ok()).unwrap_or(default)
}

fn env_url(name: &str, default: &str) -> String {
    env_opt(name).unwrap_or_else(|| default.to_string())
        .trim_end_matches('/').to_string()
}

fn config_from_env() -> Result<Config, Box<dyn std::error::Error>> {
    let database_url = std::env::var("DATABASE_URL")
        .map_err(|_| "DATABASE_URL is required")?;
    let jwt_secret = std::env::var("JWT_SECRET")
        .map_err(|_| "JWT_SECRET is required")?;
    if jwt_secret.len() < 32 {
        return Err("JWT_SECRET must be at least 32 characters".into());
    }
    // Render sets RENDER_EXTERNAL_URL to the public address of the service.
    let hosted_url = env_opt("RENDER_EXTERNAL_URL");
    Ok(Config {
        database_url,
        jwt_secret,
        jwt_expiry_hours: std::env::var("JWT_EXPIRY_HOURS").ok()
            .and_then(|v| v.parse().ok()).unwrap_or(24),
        host: std::env::var("HOST").unwrap_or_else(|_| "0.0.0.0".to_string()),
        port: std::env::var("PORT").ok()
            .and_then(|v| v.parse().ok()).unwrap_or(8080),
        cors_origins: std::env::var("CORS_ORIGINS")
            .unwrap_or_else(|_| "http://localhost:3000,http://localhost".to_string())
            .split(',').map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty()).collect(),
        delivery_fee_paisa: std::env::var("DELIVERY_FEE_PAISA").ok()
            .and_then(|v| v.parse().ok()).unwrap_or(10000),
        seed_demo: std::env::var("SEED_DEMO")
            .map(|v| v.eq_ignore_ascii_case("true")).unwrap_or(false),
        public_web_url: env_url("PUBLIC_WEB_URL", hosted_url.as_deref().unwrap_or("http://localhost:3000")),
        public_api_url: env_url("PUBLIC_API_URL", hosted_url.as_deref().unwrap_or("http://localhost:8080")),
        free_delivery_threshold_paisa: env_i64("FREE_DELIVERY_THRESHOLD_PAISA", 200000).max(0),
        default_commission_bps: env_i64("DEFAULT_COMMISSION_BPS", 800).clamp(0, 5000),
        payment_fee_bps: env_i64("PAYMENT_FEE_BPS", 0).clamp(0, 2000),
        settlement_reserve_days: env_i64("SETTLEMENT_RESERVE_DAYS", 7).clamp(0, 90),
        return_window_days: env_i64("RETURN_WINDOW_DAYS", 7).clamp(0, 90),
        product_moderation_required: std::env::var("PRODUCT_MODERATION_REQUIRED")
            .map(|v| v.eq_ignore_ascii_case("true")).unwrap_or(false),
        admin_email: env_opt("ADMIN_EMAIL"),
        admin_password: env_opt("ADMIN_PASSWORD"),
        admin_name: std::env::var("ADMIN_NAME").unwrap_or_else(|_| "Aruvaam Admin".to_string()),
        esewa_env: std::env::var("ESEWA_ENV").unwrap_or_else(|_| "sandbox".to_string()).to_lowercase(),
        esewa_product_code: env_opt("ESEWA_PRODUCT_CODE").unwrap_or_default(),
        esewa_secret_key: env_opt("ESEWA_SECRET_KEY").unwrap_or_default(),
        khalti_env: std::env::var("KHALTI_ENV").unwrap_or_else(|_| "sandbox".to_string()).to_lowercase(),
        khalti_secret_key: env_opt("KHALTI_SECRET_KEY").unwrap_or_default(),
        smtp_host: env_opt("SMTP_HOST"),
        smtp_port: std::env::var("SMTP_PORT").ok().and_then(|v| v.parse().ok()).unwrap_or(587),
        smtp_username: env_opt("SMTP_USERNAME"),
        smtp_password: env_opt("SMTP_PASSWORD"),
        smtp_from: env_opt("SMTP_FROM")
            .unwrap_or_else(|| "Aruvaam <no-reply@aruvaam.example>".to_string()),
        email_api_key: env_opt("RESEND_API_KEY"),
        email_api_url: env_url("EMAIL_API_URL", "https://api.resend.com/emails"),
        client_ip_header: env_opt("CLIENT_IP_HEADER").map(|v| v.to_ascii_lowercase()),
        frontend_dir: env_opt("FRONTEND_DIR"),
    })
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    dotenvy::dotenv().ok();
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::try_from_default_env()
            .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")))
        .init();

    let config = Arc::new(config_from_env()?);
    let pool = PgPoolOptions::new().max_connections(10)
        .connect(&config.database_url).await?;
    sqlx::migrate!("./migrations").run(&pool).await?;
    if config.seed_demo {
        seed_demo(&pool).await?;
        tracing::info!("demo catalog seeded");
    }

    phase3::bootstrap_admin(&pool, &config).await?;

    let state = AppState {
        pool,
        config: config.clone(),
        rate: Arc::new(Mutex::new(HashMap::new())),
    };

    phase3::spawn_worker(state.clone());

    let origins: Vec<HeaderValue> = config.cors_origins.iter()
        .filter_map(|o| o.parse::<HeaderValue>().ok()).collect();
    let cors = CorsLayer::new()
        .allow_origin(origins)
        .allow_methods([Method::GET, Method::POST, Method::PUT, Method::PATCH, Method::DELETE, Method::OPTIONS])
        .allow_headers([AUTHORIZATION, CONTENT_TYPE]);

    let app = Router::new()
        .route("/health", get(health))
        .route("/api/auth/register", post(register))
        .route("/api/auth/login", post(login))
        .route("/api/auth/me", get(me))
        .route("/api/categories", get(list_categories))
        .route("/api/shops", get(list_shops))
        .route("/api/shops/{id}", get(get_shop))
        .route("/api/seller/shop",
            get(get_seller_shop).post(create_seller_shop).patch(update_seller_shop))
        .route("/api/seller/products",
            get(list_seller_products).post(create_seller_product))
        .route("/api/seller/products/{id}",
            patch(update_seller_product).delete(delete_seller_product))
        .route("/api/orders", get(list_customer_orders))
        .route("/api/orders/{id}", get(get_customer_order))
        .route("/api/seller/orders", get(list_seller_orders))
        .merge(phase3::router())
        .merge(account::router());
    // With FRONTEND_DIR set, one service serves both the website and the API.
    let app = match &config.frontend_dir {
        Some(dir) => app.fallback_service(ServeDir::new(dir)),
        None => app,
    };
    let app = app
        .layer(RequestBodyLimitLayer::new(1_048_576))
        .layer(middleware::from_fn_with_state(state.clone(), rate_limit))
        .layer(cors)
        .with_state(state);

    let addr: SocketAddr = format!("{}:{}", config.host, config.port).parse()?;
    let listener = tokio::net::TcpListener::bind(addr).await?;
    tracing::info!(%addr, "aruvaam api listening");
    axum::serve(listener, app.into_make_service_with_connect_info::<SocketAddr>()).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slugify_works() {
        assert_eq!(slugify("Handwoven Dhaka Topi!"), "handwoven-dhaka-topi");
        assert_eq!(slugify("  --Hello--  "), "hello");
    }

    #[test]
    fn email_validation_works() {
        assert!(valid_email("test@aruvaam.com"));
        assert!(!valid_email("test@aruvaam"));
        assert!(!valid_email("test aruvaam.com"));
    }

    #[test]
    fn order_transitions_are_strict() {
        assert!(valid_transition("pending", "confirmed"));
        assert!(valid_transition("shipped", "delivered"));
        assert!(!valid_transition("pending", "delivered"));
        assert!(!valid_transition("delivered", "cancelled"));
    }
}
