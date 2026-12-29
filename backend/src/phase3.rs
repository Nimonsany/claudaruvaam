//! Phase 3 marketplace module: payments, seller operations, admin, trust and growth.
//! Money is always integer paisa. Gateway redirects are never trusted on their own:
//! eSewa is confirmed through its status API and Khalti through lookup by stored pidx.

use crate::*;
use axum::{
    extract::{Path, Query, State},
    http::HeaderMap,
    response::Redirect,
    routing::{delete, get, patch, post, put},
    Json, Router,
};
use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
use hmac::{Hmac, Mac};
use lettre::{
    message::Mailbox,
    transport::smtp::authentication::Credentials,
    AsyncSmtpTransport, AsyncTransport, Message, Tokio1Executor,
};
use sha2::Sha256;
use sqlx::PgConnection;
use std::collections::{BTreeMap, HashMap, HashSet};

type HmacSha256 = Hmac<Sha256>;

// ---------------------------------------------------------------------------
// Small helpers
// ---------------------------------------------------------------------------

async fn require_roles(
    state: &AppState,
    headers: &HeaderMap,
    roles: &[&str],
) -> ApiResult<UserRow> {
    let user = authenticate(state, headers).await?;
    if roles.contains(&user.role.as_str()) {
        Ok(user)
    } else {
        Err(ApiError::Unauthorized)
    }
}

async fn optional_auth(state: &AppState, headers: &HeaderMap) -> Option<UserRow> {
    authenticate(state, headers).await.ok()
}

fn clean_required(value: Option<String>, max: usize, label: &str) -> ApiResult<String> {
    let value = value.unwrap_or_default().trim().to_string();
    if value.is_empty() || value.chars().count() > max {
        return Err(bad(&format!("{label} is required")));
    }
    Ok(value)
}

fn rupees_text(paisa: i64) -> String {
    let sign = if paisa < 0 { "-" } else { "" };
    let abs = paisa.abs();
    if abs % 100 == 0 {
        format!("{sign}{}", abs / 100)
    } else {
        format!("{sign}{}.{:02}", abs / 100, abs % 100)
    }
}

fn parse_money_value(value: &Value) -> Option<i64> {
    match value {
        Value::Number(n) => n.as_f64().map(|v| (v * 100.0).round() as i64),
        Value::String(s) => {
            let cleaned = s.replace(',', "");
            cleaned.parse::<f64>().ok().map(|v| (v * 100.0).round() as i64)
        }
        _ => None,
    }
}

fn esewa_sign(secret: &str, message: &str) -> ApiResult<String> {
    let mut mac = HmacSha256::new_from_slice(secret.as_bytes())
        .map_err(|e| ApiError::Internal(e.to_string()))?;
    mac.update(message.as_bytes());
    Ok(BASE64.encode(mac.finalize().into_bytes()))
}

fn constant_time_eq(a: &str, b: &str) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.bytes().zip(b.bytes()) {
        diff |= x ^ y;
    }
    diff == 0
}

fn allocate_discount(total_discount: i64, weights: &[i64]) -> Vec<i64> {
    let total_weight: i64 = weights.iter().sum();
    if total_discount <= 0 || total_weight <= 0 {
        return vec![0; weights.len()];
    }
    let mut allocated = Vec::with_capacity(weights.len());
    let mut remaining = total_discount;
    for (index, weight) in weights.iter().enumerate() {
        if index + 1 == weights.len() {
            allocated.push(remaining);
        } else {
            let share = total_discount * weight / total_weight;
            allocated.push(share);
            remaining -= share;
        }
    }
    allocated
}

async fn audit_conn(
    conn: &mut PgConnection,
    actor_id: Option<i64>,
    action: &str,
    entity_type: &str,
    entity_id: Option<i64>,
    metadata: Value,
) -> ApiResult<()> {
    sqlx::query(
        "INSERT INTO audit_logs (actor_id, action, entity_type, entity_id, metadata)
         VALUES ($1, $2, $3, $4, $5)",
    )
    .bind(actor_id)
    .bind(action)
    .bind(entity_type)
    .bind(entity_id)
    .bind(metadata)
    .execute(&mut *conn)
    .await?;
    Ok(())
}

async fn audit_best_effort(
    state: &AppState,
    actor_id: Option<i64>,
    action: &str,
    entity_type: &str,
    entity_id: Option<i64>,
    metadata: Value,
) {
    if let Ok(mut conn) = state.pool.acquire().await {
        if let Err(e) = audit_conn(&mut conn, actor_id, action, entity_type, entity_id, metadata).await {
            tracing::warn!("audit log failed: {e:?}");
        }
    }
}

async fn notify_conn(
    conn: &mut PgConnection,
    user_id: i64,
    kind: &str,
    title: &str,
    body: &str,
    link: Option<&str>,
    metadata: Value,
) -> ApiResult<()> {
    let notification_id = sqlx::query_scalar::<_, i64>(
        "INSERT INTO notifications (user_id, type, title, body, link, metadata)
         VALUES ($1, $2, $3, $4, $5, $6) RETURNING id",
    )
    .bind(user_id)
    .bind(kind)
    .bind(title)
    .bind(body)
    .bind(link)
    .bind(&metadata)
    .fetch_one(&mut *conn)
    .await?;

    let recipient = sqlx::query_as::<_, (String, Option<bool>)>(
        "SELECT u.email, p.email_enabled
         FROM users u LEFT JOIN notification_preferences p ON p.user_id = u.id
         WHERE u.id = $1",
    )
    .bind(user_id)
    .fetch_optional(&mut *conn)
    .await?;
    if let Some((email, email_enabled)) = recipient {
        if email_enabled.unwrap_or(true) {
            sqlx::query(
                "INSERT INTO outbox_events
                    (event_type, aggregate_type, aggregate_id, user_id, channel, recipient, subject, body, payload)
                 VALUES ($1, 'notification', $2, $3, 'email', $4, $5, $6, $7)",
            )
            .bind(kind)
            .bind(notification_id)
            .bind(user_id)
            .bind(email)
            .bind(title)
            .bind(body)
            .bind(json!({ "notification_id": notification_id, "link": link, "metadata": metadata }))
            .execute(&mut *conn)
            .await?;
        }
    }
    Ok(())
}

pub async fn notify_best_effort(
    state: &AppState,
    user_id: i64,
    kind: &str,
    title: &str,
    body: &str,
    link: Option<&str>,
) {
    notify_meta_best_effort(state, user_id, kind, title, body, link, json!({})).await;
}

async fn notify_meta_best_effort(
    state: &AppState,
    user_id: i64,
    kind: &str,
    title: &str,
    body: &str,
    link: Option<&str>,
    metadata: Value,
) {
    match state.pool.acquire().await {
        Ok(mut conn) => {
            if let Err(e) = notify_conn(&mut conn, user_id, kind, title, body, link, metadata).await {
                tracing::warn!("notification failed for user {user_id}: {e:?}");
            }
        }
        Err(e) => tracing::warn!("notification pool acquire failed: {e}"),
    }
}

pub async fn notify_admins_best_effort(
    state: &AppState,
    kind: &str,
    title: &str,
    body: &str,
    link: Option<&str>,
) {
    let admins = sqlx::query_scalar::<_, i64>(
        "SELECT id FROM users WHERE role IN ('admin', 'moderator', 'support') AND status = 'active'",
    )
    .fetch_all(&state.pool)
    .await
    .unwrap_or_default();
    for admin_id in admins {
        notify_best_effort(state, admin_id, kind, title, body, link).await;
    }
}

async fn order_event_conn(
    conn: &mut PgConnection,
    order_id: i64,
    actor_id: Option<i64>,
    event_type: &str,
    from_status: Option<&str>,
    to_status: Option<&str>,
    message: &str,
) -> ApiResult<()> {
    sqlx::query(
        "INSERT INTO order_events (order_id, actor_id, event_type, from_status, to_status, message)
         VALUES ($1, $2, $3, $4, $5, $6)",
    )
    .bind(order_id)
    .bind(actor_id)
    .bind(event_type)
    .bind(from_status)
    .bind(to_status)
    .bind(message)
    .execute(&mut *conn)
    .await?;
    Ok(())
}

pub async fn bootstrap_admin(pool: &PgPool, config: &Config) -> ApiResult<()> {
    let (Some(email), Some(password)) = (&config.admin_email, &config.admin_password) else {
        return Ok(());
    };
    let email = email.trim().to_lowercase();
    if !valid_email(&email) || password.chars().count() < 10 {
        return Err(ApiError::Internal(
            "ADMIN_EMAIL must be valid and ADMIN_PASSWORD at least 10 characters".to_string(),
        ));
    }
    let existing = sqlx::query_scalar::<_, i64>("SELECT id FROM users WHERE lower(email) = $1")
        .bind(&email)
        .fetch_optional(pool)
        .await?;
    if let Some(id) = existing {
        sqlx::query("UPDATE users SET role = 'admin', status = 'active', password_hash = CASE WHEN role = 'admin' THEN password_hash ELSE $2 END WHERE id = $1")
            .bind(id)
            .bind(hash_password(password)?)
            .execute(pool)
            .await?;
        tracing::info!("existing user promoted to admin from ADMIN_EMAIL");
    } else {
        sqlx::query(
            "INSERT INTO users (email, password_hash, full_name, role, status)
             VALUES ($1, $2, $3, 'admin', 'active')",
        )
        .bind(&email)
        .bind(hash_password(password)?)
        .bind(&config.admin_name)
        .execute(pool)
        .await?;
        tracing::info!("admin user bootstrapped from ADMIN_EMAIL");
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Catalog search, homepage and product detail
// ---------------------------------------------------------------------------

fn effective_price_expr() -> &'static str {
    "LEAST(
        CASE WHEN p.sale_price_paisa IS NOT NULL
              AND (p.sale_starts_at IS NULL OR p.sale_starts_at <= now())
              AND (p.sale_ends_at IS NULL OR p.sale_ends_at >= now())
             THEN p.sale_price_paisa ELSE p.price_paisa END,
        COALESCE((
            SELECT MIN(fsi.sale_price_paisa)
            FROM flash_sale_items fsi
            JOIN flash_sales fs ON fs.id = fsi.flash_sale_id
            WHERE fsi.product_id = p.id AND fs.is_active
              AND fs.starts_at <= now() AND fs.ends_at >= now()
        ), 9223372036854775807)
    )"
}

fn product_json_expr() -> String {
    format!(
        "jsonb_build_object(
            'id', p.id,
            'shop_id', p.shop_id,
            'shop_name', s.name,
            'shop_slug', s.slug,
            'shop_district', s.district,
            'shop_rating_avg', s.rating_avg::float8,
            'shop_rating_count', s.rating_count,
            'category_id', p.category_id,
            'category_name', c.name,
            'category_slug', c.slug,
            'name', p.name,
            'slug', p.slug,
            'description', p.description,
            'brand', p.brand,
            'sku', p.sku,
            'price_paisa', {price},
            'base_price_paisa', p.price_paisa,
            'compare_at_price_paisa', p.compare_at_price_paisa,
            'sale_price_paisa', p.sale_price_paisa,
            'discount_percent', CASE
                WHEN COALESCE(p.compare_at_price_paisa, p.price_paisa) > {price}
                THEN ROUND((1 - ({price})::numeric / COALESCE(p.compare_at_price_paisa, p.price_paisa)) * 100)::int
                ELSE 0 END,
            'stock', CASE WHEN EXISTS (
                    SELECT 1 FROM product_variants v WHERE v.product_id = p.id AND v.is_active)
                THEN COALESCE((SELECT SUM(v.stock)::int FROM product_variants v
                               WHERE v.product_id = p.id AND v.is_active), 0)
                ELSE p.stock END,
            'image_url', COALESCE((
                SELECT pi.url FROM product_images pi WHERE pi.product_id = p.id
                ORDER BY pi.is_primary DESC, pi.sort_order, pi.id LIMIT 1), p.image_url),
            'status', p.status,
            'moderation_status', p.moderation_status,
            'rating_avg', p.rating_avg::float8,
            'rating_count', p.rating_count,
            'sold_count', p.sold_count,
            'highlights', p.highlights,
            'specifications', p.specifications,
            'created_at', p.created_at,
            'updated_at', p.updated_at
        )",
        price = effective_price_expr()
    )
}

fn product_from_join() -> &'static str {
    "FROM products p
     JOIN shops s ON s.id = p.shop_id
     JOIN categories c ON c.id = p.category_id"
}

#[derive(Deserialize)]
struct ProductSearchQuery {
    q: Option<String>,
    category_id: Option<i64>,
    category: Option<String>,
    shop_id: Option<i64>,
    min_price_paisa: Option<i64>,
    max_price_paisa: Option<i64>,
    min_rating: Option<f64>,
    in_stock: Option<bool>,
    district: Option<String>,
    discount: Option<bool>,
    sort: Option<String>,
    page: Option<i64>,
    per_page: Option<i64>,
}

async fn list_products_v2(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<ProductSearchQuery>,
) -> ApiResult<Json<Value>> {
    let page = query.page.unwrap_or(1).max(1);
    let per_page = query.per_page.unwrap_or(24).clamp(1, 60);
    let offset = (page - 1) * per_page;
    let q = query.q.as_deref().map(str::trim).filter(|v| !v.is_empty()).map(str::to_string);
    let sort = query.sort.unwrap_or_else(|| {
        if q.is_some() { "relevance".to_string() } else { "newest".to_string() }
    });
    if !matches!(sort.as_str(), "relevance" | "newest" | "price_asc" | "price_desc" | "rating" | "best_selling") {
        return Err(bad("Unknown sort option"));
    }
    let category_slug = query.category.as_deref().map(str::trim).filter(|v| !v.is_empty()).map(str::to_string);
    let district = query.district.as_deref().map(str::trim).filter(|v| !v.is_empty()).map(str::to_string);
    let price = effective_price_expr();
    let sql = format!(
        "SELECT jsonb_build_object(
            'data', COALESCE(jsonb_agg(item ORDER BY sort_key DESC, created_at DESC), '[]'::jsonb),
            'total', COALESCE(MAX(total_count), 0)
         )
         FROM (
            SELECT {product} AS item,
                   p.created_at,
                   COUNT(*) OVER () AS total_count,
                   CASE $10
                       WHEN 'price_asc' THEN -({price})::float8
                       WHEN 'price_desc' THEN ({price})::float8
                       WHEN 'rating' THEN p.rating_avg::float8 * 1000 + p.rating_count
                       WHEN 'best_selling' THEN p.sold_count::float8
                       WHEN 'relevance' THEN
                           CASE WHEN $1::text IS NULL THEN 0
                                ELSE ts_rank(p.search_vector, plainto_tsquery('english', $1)) * 100
                                     + similarity(p.name, $1) * 20 END
                           + LN(1 + p.sold_count) + p.rating_avg::float8
                       ELSE EXTRACT(EPOCH FROM p.created_at)
                   END AS sort_key
            {from_join}
            WHERE p.status = 'active'
              AND p.moderation_status = 'approved'
              AND s.status = 'active'
              AND s.vacation_mode = false
              AND ($1::text IS NULL
                   OR p.search_vector @@ plainto_tsquery('english', $1)
                   OR p.name ILIKE '%' || $1 || '%'
                   OR COALESCE(p.brand, '') ILIKE '%' || $1 || '%'
                   OR similarity(p.name, $1) > 0.18)
              AND ($2::bigint IS NULL OR p.category_id = $2)
              AND ($3::text IS NULL OR c.slug = $3)
              AND ($4::bigint IS NULL OR p.shop_id = $4)
              AND ($5::bigint IS NULL OR ({price}) >= $5)
              AND ($6::bigint IS NULL OR ({price}) <= $6)
              AND ($7::float8 IS NULL OR p.rating_avg >= $7::numeric)
              AND ($8::boolean IS NOT TRUE OR p.stock > 0 OR EXISTS (
                    SELECT 1 FROM product_variants v
                    WHERE v.product_id = p.id AND v.is_active AND v.stock > 0))
              AND ($9::text IS NULL OR lower(COALESCE(s.district, '')) = lower($9))
              AND ($11::boolean IS NOT TRUE OR ({price}) < COALESCE(p.compare_at_price_paisa, p.price_paisa))
            ORDER BY sort_key DESC, p.created_at DESC
            LIMIT $12 OFFSET $13
         ) ranked",
        product = product_json_expr(),
        from_join = product_from_join(),
        price = price,
    );
    let mut result = sqlx::query_scalar::<_, Value>(&sql)
        .bind(&q)
        .bind(query.category_id)
        .bind(&category_slug)
        .bind(query.shop_id)
        .bind(query.min_price_paisa)
        .bind(query.max_price_paisa)
        .bind(query.min_rating)
        .bind(query.in_stock)
        .bind(&district)
        .bind(&sort)
        .bind(query.discount)
        .bind(per_page)
        .bind(offset)
        .fetch_one(&state.pool)
        .await?;
    let total = result.get("total").and_then(Value::as_i64).unwrap_or(0);
    if let Some(search_text) = &q {
        let user = optional_auth(&state, &headers).await;
        let count = result.get("data").and_then(Value::as_array).map(|a| a.len() as i32).unwrap_or(0);
        let _ = sqlx::query(
            "INSERT INTO search_logs (user_id, query, result_count) VALUES ($1, $2, $3)",
        )
        .bind(user.map(|u| u.id))
        .bind(search_text)
        .bind(count)
        .execute(&state.pool)
        .await;
    }
    if let Some(obj) = result.as_object_mut() {
        obj.insert("page".to_string(), json!(page));
        obj.insert("per_page".to_string(), json!(per_page));
        obj.insert("total".to_string(), json!(total));
    }
    Ok(Json(result))
}

async fn product_list_json(state: &AppState, order_by: &str, limit: i64, extra_where: &str) -> ApiResult<Value> {
    let sql = format!(
        "SELECT COALESCE(jsonb_agg(item), '[]'::jsonb) FROM (
            SELECT {product} AS item
            {from_join}
            WHERE p.status = 'active' AND p.moderation_status = 'approved'
              AND s.status = 'active' AND s.vacation_mode = false
              {extra_where}
            ORDER BY {order_by}
            LIMIT $1
         ) x",
        product = product_json_expr(),
        from_join = product_from_join(),
    );
    Ok(sqlx::query_scalar::<_, Value>(&sql)
        .bind(limit)
        .fetch_one(&state.pool)
        .await?)
}

async fn home(State(state): State<AppState>) -> ApiResult<Json<Value>> {
    let banners = sqlx::query_scalar::<_, Value>(
        "SELECT COALESCE(jsonb_agg(to_jsonb(b) ORDER BY b.sort_order, b.id), '[]'::jsonb)
         FROM banners b
         WHERE b.is_active
           AND (b.starts_at IS NULL OR b.starts_at <= now())
           AND (b.ends_at IS NULL OR b.ends_at >= now())",
    )
    .fetch_one(&state.pool)
    .await?;
    let categories = sqlx::query_scalar::<_, Value>(
        "SELECT COALESCE(jsonb_agg(to_jsonb(c) ORDER BY c.sort_order, c.name), '[]'::jsonb)
         FROM categories c WHERE c.is_active",
    )
    .fetch_one(&state.pool)
    .await?;
    let flash_products = product_list_json(
        &state,
        "p.sold_count DESC, p.created_at DESC",
        12,
        "AND EXISTS (SELECT 1 FROM flash_sale_items fsi
                     JOIN flash_sales fs ON fs.id = fsi.flash_sale_id
                     WHERE fsi.product_id = p.id AND fs.is_active
                       AND fs.starts_at <= now() AND fs.ends_at >= now())",
    )
    .await?;
    let flash_sale = sqlx::query_scalar::<_, Option<Value>>(
        "SELECT to_jsonb(fs) || jsonb_build_object('title', fs.name) FROM flash_sales fs
         WHERE fs.is_active AND fs.starts_at <= now() AND fs.ends_at >= now()
         ORDER BY fs.ends_at LIMIT 1",
    )
    .fetch_one(&state.pool)
    .await?;
    let best_sellers = product_list_json(&state, "p.sold_count DESC, p.rating_avg DESC", 12, "").await?;
    let new_arrivals = product_list_json(&state, "p.created_at DESC", 12, "").await?;
    let top_rated = product_list_json(&state, "p.rating_avg DESC, p.rating_count DESC", 12, "").await?;
    let shops = sqlx::query_scalar::<_, Value>(
        "SELECT COALESCE(jsonb_agg(item ORDER BY rating_avg DESC, product_count DESC), '[]'::jsonb)
         FROM (
            SELECT jsonb_build_object(
                'id', s.id, 'name', s.name, 'slug', s.slug, 'description', s.description,
                'district', s.district, 'municipality', s.municipality,
                'rating_avg', s.rating_avg::float8, 'rating_count', s.rating_count,
                'product_count', COUNT(p.id)
            ) AS item, s.rating_avg, COUNT(p.id) AS product_count
            FROM shops s
            LEFT JOIN products p ON p.shop_id = s.id AND p.status = 'active'
            WHERE s.status = 'active'
            GROUP BY s.id
            ORDER BY s.rating_avg DESC, COUNT(p.id) DESC
            LIMIT 8
         ) x",
    )
    .fetch_one(&state.pool)
    .await?;
    Ok(Json(json!({
        "banners": banners,
        "categories": categories,
        "flash_sale": flash_sale,
        "flash_products": flash_products,
        "best_sellers": best_sellers,
        "new_arrivals": new_arrivals,
        "top_rated": top_rated,
        "shops": shops
    })))
}

async fn product_detail(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<i64>,
) -> ApiResult<Json<Value>> {
    let sql = format!(
        "SELECT {product} {from_join}
         WHERE p.id = $1 AND p.status = 'active'
           AND p.moderation_status = 'approved' AND s.status = 'active'",
        product = product_json_expr(),
        from_join = product_from_join(),
    );
    let mut product = sqlx::query_scalar::<_, Option<Value>>(&sql)
        .bind(id)
        .fetch_one(&state.pool)
        .await?
        .ok_or(ApiError::NotFound)?;
    let images = sqlx::query_scalar::<_, Value>(
        "SELECT COALESCE(jsonb_agg(to_jsonb(pi) ORDER BY pi.is_primary DESC, pi.sort_order, pi.id), '[]'::jsonb)
         FROM product_images pi WHERE pi.product_id = $1",
    )
    .bind(id)
    .fetch_one(&state.pool)
    .await?;
    let variants = sqlx::query_scalar::<_, Value>(
        "SELECT COALESCE(jsonb_agg(to_jsonb(v) ORDER BY v.id), '[]'::jsonb)
         FROM product_variants v WHERE v.product_id = $1 AND v.is_active",
    )
    .bind(id)
    .fetch_one(&state.pool)
    .await?;
    let review_summary = sqlx::query_scalar::<_, Value>(
        "SELECT jsonb_build_object(
            'average', COALESCE(AVG(rating), 0)::float8,
            'count', COUNT(*),
            'breakdown', jsonb_build_object(
                '5', COUNT(*) FILTER (WHERE rating = 5),
                '4', COUNT(*) FILTER (WHERE rating = 4),
                '3', COUNT(*) FILTER (WHERE rating = 3),
                '2', COUNT(*) FILTER (WHERE rating = 2),
                '1', COUNT(*) FILTER (WHERE rating = 1)
            )
         ) FROM reviews WHERE product_id = $1 AND status = 'published'",
    )
    .bind(id)
    .fetch_one(&state.pool)
    .await?;
    let category_id = product.get("category_id").and_then(Value::as_i64).unwrap_or(0);
    let related_sql = format!(
        "SELECT COALESCE(jsonb_agg(item), '[]'::jsonb) FROM (
            SELECT {product} AS item {from_join}
            WHERE p.id <> $1 AND p.category_id = $2
              AND p.status = 'active' AND p.moderation_status = 'approved'
              AND s.status = 'active'
            ORDER BY p.sold_count DESC, p.rating_avg DESC
            LIMIT 8
         ) x",
        product = product_json_expr(),
        from_join = product_from_join(),
    );
    let related = sqlx::query_scalar::<_, Value>(&related_sql)
        .bind(id)
        .bind(category_id)
        .fetch_one(&state.pool)
        .await?;
    let question_count = sqlx::query_scalar::<_, i64>(
        "SELECT COUNT(*) FROM product_questions WHERE product_id = $1 AND status = 'published'",
    )
    .bind(id)
    .fetch_one(&state.pool)
    .await?;
    let user = optional_auth(&state, &headers).await;
    let _ = sqlx::query("INSERT INTO product_views (product_id, user_id) VALUES ($1, $2)")
        .bind(id)
        .bind(user.map(|u| u.id))
        .execute(&state.pool)
        .await;
    if let Some(obj) = product.as_object_mut() {
        obj.insert("images".to_string(), images);
        obj.insert("variants".to_string(), variants);
        obj.insert("review_summary".to_string(), review_summary);
        obj.insert("related".to_string(), related);
        obj.insert("question_count".to_string(), json!(question_count));
        obj.insert(
            "delivery_promise".to_string(),
            json!("Delivery fee and estimate are calculated at checkout by district."),
        );
    }
    Ok(Json(product))
}

// ---------------------------------------------------------------------------
// Reviews and Q&A
// ---------------------------------------------------------------------------

async fn recompute_ratings_conn(conn: &mut PgConnection, product_id: i64, shop_id: i64) -> ApiResult<()> {
    sqlx::query(
        "UPDATE products SET
            rating_avg = COALESCE((SELECT AVG(rating)::numeric(3,2) FROM reviews
                                   WHERE product_id = $1 AND status = 'published'), 0),
            rating_count = (SELECT COUNT(*)::int FROM reviews
                            WHERE product_id = $1 AND status = 'published')
         WHERE id = $1",
    )
    .bind(product_id)
    .execute(&mut *conn)
    .await?;
    sqlx::query(
        "UPDATE shops SET
            rating_avg = COALESCE((SELECT AVG(rating)::numeric(3,2) FROM reviews
                                   WHERE shop_id = $1 AND status = 'published'), 0),
            rating_count = (SELECT COUNT(*)::int FROM reviews
                            WHERE shop_id = $1 AND status = 'published')
         WHERE id = $1",
    )
    .bind(shop_id)
    .execute(&mut *conn)
    .await?;
    Ok(())
}

async fn list_reviews(State(state): State<AppState>, Path(product_id): Path<i64>) -> ApiResult<Json<Value>> {
    let data = sqlx::query_scalar::<_, Value>(
        "SELECT COALESCE(jsonb_agg(item ORDER BY created_at DESC), '[]'::jsonb)
         FROM (
            SELECT jsonb_build_object(
                'id', r.id, 'order_id', r.order_id, 'order_item_id', r.order_item_id,
                'product_id', r.product_id, 'shop_id', r.shop_id,
                'customer_name', u.full_name, 'rating', r.rating,
                'title', r.title, 'body', r.body, 'image_urls', r.image_urls,
                'helpful_count', r.helpful_count, 'seller_response', r.seller_response,
                'seller_responded_at', r.seller_responded_at, 'created_at', r.created_at,
                'verified_purchase', true
            ) AS item, r.created_at
            FROM reviews r JOIN users u ON u.id = r.customer_id
            WHERE r.product_id = $1 AND r.status = 'published'
            ORDER BY r.helpful_count DESC, r.created_at DESC
            LIMIT 100
         ) x",
    )
    .bind(product_id)
    .fetch_one(&state.pool)
    .await?;
    Ok(Json(json!({ "data": data })))
}

#[derive(Deserialize)]
struct ReviewInput {
    order_item_id: i64,
    rating: i32,
    title: Option<String>,
    body: Option<String>,
    image_urls: Option<Value>,
}

async fn create_review(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(product_id): Path<i64>,
    Json(input): Json<ReviewInput>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    let user = authenticate(&state, &headers).await?;
    if !(1..=5).contains(&input.rating) {
        return Err(bad("Rating must be between 1 and 5"));
    }
    let row = sqlx::query_as::<_, (i64, i64, i64)>(
        "SELECT o.id, o.shop_id, s.owner_id
         FROM order_items oi
         JOIN orders o ON o.id = oi.order_id
         JOIN shops s ON s.id = o.shop_id
         WHERE oi.id = $1 AND oi.product_id = $2
           AND o.customer_id = $3 AND o.status = 'delivered'",
    )
    .bind(input.order_item_id)
    .bind(product_id)
    .bind(user.id)
    .fetch_optional(&state.pool)
    .await?
    .ok_or_else(|| bad("Only a delivered purchase can be reviewed"))?;
    let mut tx = state.pool.begin().await?;
    let review_id = sqlx::query_scalar::<_, i64>(
        "INSERT INTO reviews
            (order_id, order_item_id, product_id, shop_id, customer_id, rating, title, body, image_urls)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)
         ON CONFLICT (order_item_id) DO UPDATE SET
            rating = EXCLUDED.rating, title = EXCLUDED.title, body = EXCLUDED.body,
            image_urls = EXCLUDED.image_urls, status = 'published'
         RETURNING id",
    )
    .bind(row.0)
    .bind(input.order_item_id)
    .bind(product_id)
    .bind(row.1)
    .bind(user.id)
    .bind(input.rating)
    .bind(clean_optional(input.title, 160)?)
    .bind(clean_optional(input.body, 4000)?)
    .bind(input.image_urls.unwrap_or_else(|| json!([])))
    .fetch_one(&mut *tx)
    .await?;
    recompute_ratings_conn(&mut tx, product_id, row.1).await?;
    tx.commit().await?;
    notify_best_effort(
        &state,
        row.2,
        "new_review",
        "New product review",
        &format!("A customer left a {} star review.", input.rating),
        Some("/#/seller"),
    )
    .await;
    Ok((StatusCode::CREATED, Json(json!({ "id": review_id }))))
}

async fn helpful_review(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<i64>,
) -> ApiResult<Json<Value>> {
    let user = authenticate(&state, &headers).await?;
    let inserted = sqlx::query(
        "INSERT INTO review_helpful_votes (review_id, user_id) VALUES ($1, $2)
         ON CONFLICT DO NOTHING",
    )
    .bind(id)
    .bind(user.id)
    .execute(&state.pool)
    .await?;
    if inserted.rows_affected() > 0 {
        sqlx::query("UPDATE reviews SET helpful_count = helpful_count + 1 WHERE id = $1")
            .bind(id)
            .execute(&state.pool)
            .await?;
    }
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
struct ReportInput {
    reason: String,
}

async fn report_review(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<i64>,
    Json(input): Json<ReportInput>,
) -> ApiResult<Json<Value>> {
    let user = authenticate(&state, &headers).await?;
    let reason = clean_required(Some(input.reason), 500, "Reason")?;
    let inserted = sqlx::query(
        "INSERT INTO review_reports (review_id, reporter_id, reason) VALUES ($1, $2, $3)
         ON CONFLICT DO NOTHING",
    )
    .bind(id)
    .bind(user.id)
    .bind(reason)
    .execute(&state.pool)
    .await?;
    if inserted.rows_affected() > 0 {
        sqlx::query(
            "UPDATE reviews SET report_count = report_count + 1,
                status = CASE WHEN report_count + 1 >= 3 THEN 'reported' ELSE status END
             WHERE id = $1",
        )
        .bind(id)
        .execute(&state.pool)
        .await?;
    }
    Ok(Json(json!({ "ok": true })))
}

async fn list_questions(State(state): State<AppState>, Path(product_id): Path<i64>) -> ApiResult<Json<Value>> {
    let data = sqlx::query_scalar::<_, Value>(
        "SELECT COALESCE(jsonb_agg(item ORDER BY created_at DESC), '[]'::jsonb)
         FROM (
            SELECT jsonb_build_object(
                'id', q.id, 'product_id', q.product_id, 'customer_name', u.full_name,
                'question', q.question, 'created_at', q.created_at,
                'answers', COALESCE((
                    SELECT jsonb_agg(jsonb_build_object(
                        'id', a.id, 'answer', a.answer, 'created_at', a.created_at,
                        'seller_name', su.full_name) ORDER BY a.created_at)
                    FROM product_answers a JOIN users su ON su.id = a.seller_id
                    WHERE a.question_id = q.id), '[]'::jsonb)
            ) AS item, q.created_at
            FROM product_questions q JOIN users u ON u.id = q.customer_id
            WHERE q.product_id = $1 AND q.status = 'published'
            ORDER BY q.created_at DESC LIMIT 100
         ) x",
    )
    .bind(product_id)
    .fetch_one(&state.pool)
    .await?;
    Ok(Json(json!({ "data": data })))
}

#[derive(Deserialize)]
struct QuestionInput {
    question: String,
}

async fn create_question(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(product_id): Path<i64>,
    Json(input): Json<QuestionInput>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    let user = authenticate(&state, &headers).await?;
    let question = clean_required(Some(input.question), 1000, "Question")?;
    if question.chars().count() < 3 {
        return Err(bad("Question is too short"));
    }
    let owner_id = sqlx::query_scalar::<_, i64>(
        "SELECT s.owner_id FROM products p JOIN shops s ON s.id = p.shop_id
         WHERE p.id = $1 AND p.status = 'active' AND s.status = 'active'",
    )
    .bind(product_id)
    .fetch_optional(&state.pool)
    .await?
    .ok_or(ApiError::NotFound)?;
    let id = sqlx::query_scalar::<_, i64>(
        "INSERT INTO product_questions (product_id, customer_id, question)
         VALUES ($1, $2, $3) RETURNING id",
    )
    .bind(product_id)
    .bind(user.id)
    .bind(question)
    .fetch_one(&state.pool)
    .await?;
    notify_best_effort(
        &state,
        owner_id,
        "product_question",
        "New product question",
        "A customer asked a question about your product.",
        Some("/#/seller"),
    )
    .await;
    Ok((StatusCode::CREATED, Json(json!({ "id": id }))))
}

// ---------------------------------------------------------------------------
// Customer account: addresses, server cart, wishlist, notifications
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
struct AddressInput {
    label: Option<String>,
    full_name: String,
    phone: String,
    district: String,
    municipality: String,
    ward: Option<String>,
    street_address: String,
    landmark: Option<String>,
    is_default: Option<bool>,
}

fn validate_address(input: &AddressInput) -> ApiResult<()> {
    for (value, label) in [
        (&input.full_name, "Full name"),
        (&input.phone, "Phone"),
        (&input.district, "District"),
        (&input.municipality, "Municipality"),
        (&input.street_address, "Street address"),
    ] {
        if value.trim().is_empty() || value.chars().count() > 200 {
            return Err(bad(&format!("{label} is required")));
        }
    }
    if input.phone.trim().chars().filter(|c| c.is_ascii_digit()).count() < 7 {
        return Err(bad("Enter a valid phone number"));
    }
    Ok(())
}

async fn list_addresses(State(state): State<AppState>, headers: HeaderMap) -> ApiResult<Json<Value>> {
    let user = authenticate(&state, &headers).await?;
    let data = sqlx::query_scalar::<_, Value>(
        "SELECT COALESCE(jsonb_agg(to_jsonb(a) ORDER BY a.is_default DESC, a.id), '[]'::jsonb)
         FROM addresses a WHERE a.user_id = $1",
    )
    .bind(user.id)
    .fetch_one(&state.pool)
    .await?;
    Ok(Json(json!({ "data": data })))
}

async fn create_address(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(input): Json<AddressInput>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    let user = authenticate(&state, &headers).await?;
    validate_address(&input)?;
    let mut tx = state.pool.begin().await?;
    let is_default = input.is_default.unwrap_or(false);
    if is_default {
        sqlx::query("UPDATE addresses SET is_default = false WHERE user_id = $1")
            .bind(user.id)
            .execute(&mut *tx)
            .await?;
    }
    let address = sqlx::query_scalar::<_, Value>(
        "INSERT INTO addresses
            (user_id, label, full_name, phone, district, municipality, ward, street_address, landmark, is_default)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)
         RETURNING to_jsonb(addresses.*)",
    )
    .bind(user.id)
    .bind(clean_optional(input.label, 60)?.unwrap_or_else(|| "Home".to_string()))
    .bind(input.full_name.trim())
    .bind(input.phone.trim())
    .bind(input.district.trim())
    .bind(input.municipality.trim())
    .bind(clean_optional(input.ward, 40)?)
    .bind(input.street_address.trim())
    .bind(clean_optional(input.landmark, 200)?)
    .bind(is_default)
    .fetch_one(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok((StatusCode::CREATED, Json(address)))
}

async fn update_address(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<i64>,
    Json(input): Json<AddressInput>,
) -> ApiResult<Json<Value>> {
    let user = authenticate(&state, &headers).await?;
    validate_address(&input)?;
    let mut tx = state.pool.begin().await?;
    if input.is_default.unwrap_or(false) {
        sqlx::query("UPDATE addresses SET is_default = false WHERE user_id = $1")
            .bind(user.id)
            .execute(&mut *tx)
            .await?;
    }
    let address = sqlx::query_scalar::<_, Option<Value>>(
        "UPDATE addresses SET label = $1, full_name = $2, phone = $3, district = $4,
            municipality = $5, ward = $6, street_address = $7, landmark = $8,
            is_default = COALESCE($9, is_default)
         WHERE id = $10 AND user_id = $11
         RETURNING to_jsonb(addresses.*)",
    )
    .bind(clean_optional(input.label, 60)?.unwrap_or_else(|| "Home".to_string()))
    .bind(input.full_name.trim())
    .bind(input.phone.trim())
    .bind(input.district.trim())
    .bind(input.municipality.trim())
    .bind(clean_optional(input.ward, 40)?)
    .bind(input.street_address.trim())
    .bind(clean_optional(input.landmark, 200)?)
    .bind(input.is_default)
    .bind(id)
    .bind(user.id)
    .fetch_one(&mut *tx)
    .await?
    .ok_or(ApiError::NotFound)?;
    tx.commit().await?;
    Ok(Json(address))
}

async fn delete_address(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<i64>,
) -> ApiResult<Json<Value>> {
    let user = authenticate(&state, &headers).await?;
    let result = sqlx::query("DELETE FROM addresses WHERE id = $1 AND user_id = $2")
        .bind(id)
        .bind(user.id)
        .execute(&state.pool)
        .await?;
    if result.rows_affected() == 0 {
        return Err(ApiError::NotFound);
    }
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize, Clone)]
struct CartLineInput {
    product_id: i64,
    variant_id: Option<i64>,
    quantity: i32,
}

#[derive(Deserialize)]
struct CartInput {
    items: Vec<CartLineInput>,
}

async fn cart_json(state: &AppState, user_id: i64) -> ApiResult<Value> {
    let sql = format!(
        "SELECT COALESCE(jsonb_agg(item ORDER BY created_at), '[]'::jsonb)
         FROM (
            SELECT jsonb_build_object(
                'product_id', p.id,
                'variant_id', v.id,
                'variant_name', v.name,
                'quantity', ci.quantity,
                'name', p.name,
                'shop_id', p.shop_id,
                'shop_name', s.name,
                'price_paisa', COALESCE(v.price_paisa, {price}),
                'stock', COALESCE(v.stock, p.stock),
                'image_url', COALESCE(v.image_url, (
                    SELECT pi.url FROM product_images pi WHERE pi.product_id = p.id
                    ORDER BY pi.is_primary DESC, pi.sort_order, pi.id LIMIT 1), p.image_url)
            ) AS item, ci.created_at
            FROM carts cart
            JOIN cart_items ci ON ci.cart_id = cart.id
            JOIN products p ON p.id = ci.product_id
            JOIN shops s ON s.id = p.shop_id
            LEFT JOIN product_variants v ON v.id = ci.variant_id
            WHERE cart.user_id = $1
         ) x",
        price = effective_price_expr()
    );
    let items = sqlx::query_scalar::<_, Value>(&sql)
        .bind(user_id)
        .fetch_one(&state.pool)
        .await?;
    Ok(json!({ "items": items }))
}

async fn get_cart(State(state): State<AppState>, headers: HeaderMap) -> ApiResult<Json<Value>> {
    let user = authenticate(&state, &headers).await?;
    Ok(Json(cart_json(&state, user.id).await?))
}

async fn replace_cart(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(input): Json<CartInput>,
) -> ApiResult<Json<Value>> {
    let user = authenticate(&state, &headers).await?;
    if input.items.len() > 100 {
        return Err(bad("Cart has too many items"));
    }
    let mut merged: BTreeMap<(i64, i64), i32> = BTreeMap::new();
    for item in input.items {
        if !(1..=99).contains(&item.quantity) {
            return Err(bad("Quantity must be between 1 and 99"));
        }
        *merged.entry((item.product_id, item.variant_id.unwrap_or(0))).or_default() += item.quantity;
    }
    let mut tx = state.pool.begin().await?;
    let cart_id = sqlx::query_scalar::<_, i64>(
        "INSERT INTO carts (user_id) VALUES ($1)
         ON CONFLICT (user_id) DO UPDATE SET updated_at = now()
         RETURNING id",
    )
    .bind(user.id)
    .fetch_one(&mut *tx)
    .await?;
    sqlx::query("DELETE FROM cart_items WHERE cart_id = $1")
        .bind(cart_id)
        .execute(&mut *tx)
        .await?;
    for ((product_id, variant_key), quantity) in merged {
        let variant_id = if variant_key == 0 { None } else { Some(variant_key) };
        let exists = sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS (
                SELECT 1 FROM products p
                LEFT JOIN product_variants v ON v.id = $2 AND v.product_id = p.id AND v.is_active
                WHERE p.id = $1 AND p.status = 'active'
                  AND ($2::bigint IS NULL OR v.id IS NOT NULL))",
        )
        .bind(product_id)
        .bind(variant_id)
        .fetch_one(&mut *tx)
        .await?;
        if !exists {
            return Err(bad("A cart item is no longer available"));
        }
        sqlx::query(
            "INSERT INTO cart_items (cart_id, product_id, variant_id, quantity)
             VALUES ($1, $2, $3, $4)",
        )
        .bind(cart_id)
        .bind(product_id)
        .bind(variant_id)
        .bind(quantity.min(99))
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok(Json(cart_json(&state, user.id).await?))
}

async fn clear_cart(State(state): State<AppState>, headers: HeaderMap) -> ApiResult<Json<Value>> {
    let user = authenticate(&state, &headers).await?;
    sqlx::query(
        "DELETE FROM cart_items WHERE cart_id IN (SELECT id FROM carts WHERE user_id = $1)",
    )
    .bind(user.id)
    .execute(&state.pool)
    .await?;
    Ok(Json(json!({ "items": [] })))
}

async fn list_wishlist(State(state): State<AppState>, headers: HeaderMap) -> ApiResult<Json<Value>> {
    let user = authenticate(&state, &headers).await?;
    let sql = format!(
        "SELECT COALESCE(jsonb_agg(item ORDER BY saved_at DESC), '[]'::jsonb)
         FROM (
            SELECT {product} AS item, w.created_at AS saved_at
            FROM wishlists w
            JOIN products p ON p.id = w.product_id
            JOIN shops s ON s.id = p.shop_id
            JOIN categories c ON c.id = p.category_id
            WHERE w.user_id = $1
         ) x",
        product = product_json_expr()
    );
    let data = sqlx::query_scalar::<_, Value>(&sql)
        .bind(user.id)
        .fetch_one(&state.pool)
        .await?;
    Ok(Json(json!({ "data": data })))
}

async fn add_wishlist(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(product_id): Path<i64>,
) -> ApiResult<Json<Value>> {
    let user = authenticate(&state, &headers).await?;
    sqlx::query(
        "INSERT INTO wishlists (user_id, product_id) VALUES ($1, $2)
         ON CONFLICT DO NOTHING",
    )
    .bind(user.id)
    .bind(product_id)
    .execute(&state.pool)
    .await?;
    Ok(Json(json!({ "ok": true, "wishlisted": true })))
}

async fn remove_wishlist(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(product_id): Path<i64>,
) -> ApiResult<Json<Value>> {
    let user = authenticate(&state, &headers).await?;
    sqlx::query("DELETE FROM wishlists WHERE user_id = $1 AND product_id = $2")
        .bind(user.id)
        .bind(product_id)
        .execute(&state.pool)
        .await?;
    Ok(Json(json!({ "ok": true, "wishlisted": false })))
}

async fn list_notifications(State(state): State<AppState>, headers: HeaderMap) -> ApiResult<Json<Value>> {
    let user = authenticate(&state, &headers).await?;
    let data = sqlx::query_scalar::<_, Value>(
        "SELECT jsonb_build_object(
            'data', COALESCE((
                SELECT jsonb_agg(to_jsonb(n) ORDER BY n.created_at DESC)
                FROM (SELECT * FROM notifications WHERE user_id = $1
                      ORDER BY created_at DESC LIMIT 100) n), '[]'::jsonb),
            'unread_count', (SELECT COUNT(*) FROM notifications
                             WHERE user_id = $1 AND is_read = false)
         )",
    )
    .bind(user.id)
    .fetch_one(&state.pool)
    .await?;
    Ok(Json(data))
}

async fn read_notification(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<i64>,
) -> ApiResult<Json<Value>> {
    let user = authenticate(&state, &headers).await?;
    sqlx::query(
        "UPDATE notifications SET is_read = true, read_at = now()
         WHERE id = $1 AND user_id = $2",
    )
    .bind(id)
    .bind(user.id)
    .execute(&state.pool)
    .await?;
    Ok(Json(json!({ "ok": true })))
}

async fn read_all_notifications(State(state): State<AppState>, headers: HeaderMap) -> ApiResult<Json<Value>> {
    let user = authenticate(&state, &headers).await?;
    sqlx::query(
        "UPDATE notifications SET is_read = true, read_at = now()
         WHERE user_id = $1 AND is_read = false",
    )
    .bind(user.id)
    .execute(&state.pool)
    .await?;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
struct NotificationPrefsInput {
    email_enabled: Option<bool>,
    order_updates: Option<bool>,
    promotions: Option<bool>,
    seller_alerts: Option<bool>,
}

async fn get_notification_prefs(State(state): State<AppState>, headers: HeaderMap) -> ApiResult<Json<Value>> {
    let user = authenticate(&state, &headers).await?;
    let prefs = sqlx::query_scalar::<_, Value>(
        "INSERT INTO notification_preferences (user_id) VALUES ($1)
         ON CONFLICT (user_id) DO UPDATE SET user_id = EXCLUDED.user_id
         RETURNING to_jsonb(notification_preferences.*)",
    )
    .bind(user.id)
    .fetch_one(&state.pool)
    .await?;
    Ok(Json(prefs))
}

async fn update_notification_prefs(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(input): Json<NotificationPrefsInput>,
) -> ApiResult<Json<Value>> {
    let user = authenticate(&state, &headers).await?;
    let prefs = sqlx::query_scalar::<_, Value>(
        "INSERT INTO notification_preferences
            (user_id, email_enabled, order_updates, promotions, seller_alerts)
         VALUES ($1, COALESCE($2, true), COALESCE($3, true), COALESCE($4, false), COALESCE($5, true))
         ON CONFLICT (user_id) DO UPDATE SET
            email_enabled = COALESCE($2, notification_preferences.email_enabled),
            order_updates = COALESCE($3, notification_preferences.order_updates),
            promotions = COALESCE($4, notification_preferences.promotions),
            seller_alerts = COALESCE($5, notification_preferences.seller_alerts)
         RETURNING to_jsonb(notification_preferences.*)",
    )
    .bind(user.id)
    .bind(input.email_enabled)
    .bind(input.order_updates)
    .bind(input.promotions)
    .bind(input.seller_alerts)
    .fetch_one(&state.pool)
    .await?;
    Ok(Json(prefs))
}

// ---------------------------------------------------------------------------
// Checkout: per-seller orders, delivery zones, coupons, commission snapshots
// ---------------------------------------------------------------------------

#[derive(Deserialize, Clone)]
struct DeliveryInput {
    full_name: String,
    phone: String,
    district: String,
    municipality: String,
    ward: Option<String>,
    street_address: String,
    landmark: Option<String>,
}

#[derive(Deserialize)]
struct CheckoutInput {
    items: Vec<CartLineInput>,
    delivery: Option<DeliveryInput>,
    address_id: Option<i64>,
    payment_method: Option<String>,
    coupon_code: Option<String>,
    idempotency_key: String,
}

#[derive(Deserialize)]
struct QuoteInput {
    items: Vec<CartLineInput>,
    delivery: Option<DeliveryInput>,
    address_id: Option<i64>,
    district: Option<String>,
    municipality: Option<String>,
    payment_method: Option<String>,
    coupon_code: Option<String>,
}

#[derive(Clone)]
struct ResolvedDelivery {
    full_name: String,
    phone: String,
    district: String,
    municipality: String,
    ward: Option<String>,
    street_address: String,
    landmark: Option<String>,
    address_id: Option<i64>,
}

async fn resolve_delivery(
    state: &AppState,
    user: &UserRow,
    delivery: Option<DeliveryInput>,
    address_id: Option<i64>,
) -> ApiResult<ResolvedDelivery> {
    if let Some(address_id) = address_id {
        let row = sqlx::query_as::<_, (String, String, String, String, Option<String>, String, Option<String>)>(
            "SELECT full_name, phone, district, municipality, ward, street_address, landmark
             FROM addresses WHERE id = $1 AND user_id = $2",
        )
        .bind(address_id)
        .bind(user.id)
        .fetch_optional(&state.pool)
        .await?
        .ok_or(ApiError::NotFound)?;
        return Ok(ResolvedDelivery {
            full_name: row.0,
            phone: row.1,
            district: row.2,
            municipality: row.3,
            ward: row.4,
            street_address: row.5,
            landmark: row.6,
            address_id: Some(address_id),
        });
    }
    let delivery = delivery.ok_or_else(|| bad("Delivery details or a saved address are required"))?;
    for (value, label) in [
        (&delivery.full_name, "Full name"),
        (&delivery.phone, "Phone"),
        (&delivery.district, "District"),
        (&delivery.municipality, "Municipality"),
        (&delivery.street_address, "Street address"),
    ] {
        if value.trim().is_empty() || value.chars().count() > 200 {
            return Err(bad(&format!("{label} is required")));
        }
    }
    if delivery.phone.trim().chars().filter(|c| c.is_ascii_digit()).count() < 7 {
        return Err(bad("Enter a valid phone number"));
    }
    Ok(ResolvedDelivery {
        full_name: delivery.full_name.trim().to_string(),
        phone: delivery.phone.trim().to_string(),
        district: delivery.district.trim().to_string(),
        municipality: delivery.municipality.trim().to_string(),
        ward: clean_optional(delivery.ward, 40)?,
        street_address: delivery.street_address.trim().to_string(),
        landmark: clean_optional(delivery.landmark, 200)?,
        address_id: None,
    })
}

#[derive(sqlx::FromRow)]
struct CheckoutProductRow {
    id: i64,
    shop_id: i64,
    category_id: i64,
    name: String,
    price_paisa: i64,
    sale_price_paisa: Option<i64>,
    sale_starts_at: Option<DateTime<Utc>>,
    sale_ends_at: Option<DateTime<Utc>>,
    stock: i32,
    status: String,
    moderation_status: String,
    shop_name: String,
    shop_status: String,
    vacation_mode: bool,
    variant_name: Option<String>,
    variant_price_paisa: Option<i64>,
    variant_stock: Option<i32>,
    variant_active: Option<bool>,
    flash_price_paisa: Option<i64>,
}

#[derive(sqlx::FromRow, Clone)]
struct CouponRow {
    id: i64,
    code: String,
    scope: String,
    shop_id: Option<i64>,
    discount_type: String,
    discount_value: i64,
    max_discount_paisa: Option<i64>,
    min_spend_paisa: i64,
    starts_at: Option<DateTime<Utc>>,
    ends_at: Option<DateTime<Utc>>,
    usage_limit: Option<i32>,
    per_user_limit: i32,
    used_count: i32,
    is_active: bool,
}

#[derive(Clone)]
struct PreparedLine {
    product_id: i64,
    variant_id: Option<i64>,
    variant_name: Option<String>,
    product_name: String,
    category_id: i64,
    unit_price_paisa: i64,
    quantity: i32,
}

#[derive(Clone)]
struct PreparedShop {
    shop_id: i64,
    shop_name: String,
    lines: Vec<PreparedLine>,
    subtotal_paisa: i64,
    discount_paisa: i64,
    delivery_fee_paisa: i64,
    eta_min_days: i32,
    eta_max_days: i32,
    cod_available: bool,
    commission_paisa: i64,
    payment_fee_paisa: i64,
    total_paisa: i64,
    seller_net_paisa: i64,
}

struct PreparedCheckout {
    shops: Vec<PreparedShop>,
    subtotal_paisa: i64,
    discount_paisa: i64,
    delivery_fee_paisa: i64,
    total_paisa: i64,
    coupon: Option<CouponRow>,
}

async fn delivery_quote_conn(
    conn: &mut PgConnection,
    config: &Config,
    district: &str,
    municipality: &str,
    shop_subtotal_paisa: i64,
) -> ApiResult<(i64, i32, i32, bool)> {
    let rate = sqlx::query_as::<_, (i64, Option<i64>, i32, i32, bool)>(
        "SELECT fee_paisa, free_threshold_paisa, eta_min_days, eta_max_days, cod_available
         FROM delivery_rates
         WHERE is_active AND lower(district) = lower($1)
           AND (municipality IS NULL OR lower(municipality) = lower($2))
         ORDER BY (municipality IS NOT NULL) DESC
         LIMIT 1",
    )
    .bind(district)
    .bind(municipality)
    .fetch_optional(&mut *conn)
    .await?;
    let (fee, threshold, eta_min, eta_max, cod_available) = match rate {
        Some((fee, threshold, eta_min, eta_max, cod)) => (
            fee,
            threshold.unwrap_or(config.free_delivery_threshold_paisa),
            eta_min,
            eta_max,
            cod,
        ),
        None => (
            config.delivery_fee_paisa,
            config.free_delivery_threshold_paisa,
            2,
            5,
            true,
        ),
    };
    let fee = if threshold > 0 && shop_subtotal_paisa >= threshold { 0 } else { fee };
    Ok((fee, eta_min, eta_max, cod_available))
}

async fn commission_rule_conn(
    conn: &mut PgConnection,
    config: &Config,
    category_id: i64,
) -> ApiResult<(i64, i64)> {
    let row = sqlx::query_as::<_, (i32, i32)>(
        "SELECT commission_bps, payment_fee_bps FROM commission_rules
         WHERE is_active AND (category_id = $1 OR category_id IS NULL)
         ORDER BY (category_id IS NOT NULL) DESC LIMIT 1",
    )
    .bind(category_id)
    .fetch_optional(&mut *conn)
    .await?;
    Ok(match row {
        Some((commission, fee)) => (i64::from(commission), i64::from(fee)),
        None => (config.default_commission_bps, config.payment_fee_bps),
    })
}

async fn prepare_checkout(
    conn: &mut PgConnection,
    config: &Config,
    user_id: i64,
    items: &[CartLineInput],
    district: &str,
    municipality: &str,
    payment_method: &str,
    coupon_code: Option<&str>,
    lock_rows: bool,
) -> ApiResult<PreparedCheckout> {
    if items.is_empty() || items.len() > 100 {
        return Err(bad("Your cart is empty"));
    }
    let mut merged: BTreeMap<(i64, i64), i32> = BTreeMap::new();
    for item in items {
        if !(1..=99).contains(&item.quantity) {
            return Err(bad("Quantity must be between 1 and 99"));
        }
        let entry = merged.entry((item.product_id, item.variant_id.unwrap_or(0))).or_default();
        *entry += item.quantity;
        if *entry > 99 {
            return Err(bad("Quantity must be between 1 and 99"));
        }
    }

    let mut shops_map: BTreeMap<i64, PreparedShop> = BTreeMap::new();
    let mut commission_cache: HashMap<i64, (i64, i64)> = HashMap::new();
    let now = Utc::now();

    for ((product_id, variant_key), quantity) in merged {
        let variant_id = if variant_key == 0 { None } else { Some(variant_key) };
        let lock_clause = if lock_rows { "FOR UPDATE OF p" } else { "" };
        let sql = format!(
            "SELECT p.id, p.shop_id, p.category_id, p.name, p.price_paisa,
                    p.sale_price_paisa, p.sale_starts_at, p.sale_ends_at,
                    p.stock, p.status, p.moderation_status,
                    s.name AS shop_name, s.status AS shop_status, s.vacation_mode,
                    v.name AS variant_name, v.price_paisa AS variant_price_paisa,
                    v.stock AS variant_stock, v.is_active AS variant_active,
                    (SELECT MIN(fsi.sale_price_paisa)
                     FROM flash_sale_items fsi
                     JOIN flash_sales fs ON fs.id = fsi.flash_sale_id
                     WHERE fsi.product_id = p.id AND fs.is_active
                       AND fs.starts_at <= now() AND fs.ends_at >= now()) AS flash_price_paisa
             FROM products p
             JOIN shops s ON s.id = p.shop_id
             LEFT JOIN product_variants v ON v.id = $2 AND v.product_id = p.id
             WHERE p.id = $1 {lock_clause}"
        );
        let row = sqlx::query_as::<_, CheckoutProductRow>(&sql)
            .bind(product_id)
            .bind(variant_id)
            .fetch_optional(&mut *conn)
            .await?
            .ok_or_else(|| bad("A product in your cart is no longer available"))?;
        if variant_id.is_some() {
            if lock_rows {
                sqlx::query("SELECT id FROM product_variants WHERE id = $1 FOR UPDATE")
                    .bind(variant_id)
                    .fetch_optional(&mut *conn)
                    .await?;
            }
            if row.variant_name.is_none() || row.variant_active != Some(true) {
                return Err(bad("A selected variant is no longer available"));
            }
        }
        if row.status != "active" || row.moderation_status != "approved" {
            return Err(bad(&format!("{} is not available for purchase", row.name)));
        }
        if row.shop_status != "active" {
            return Err(bad(&format!("{} is not accepting orders right now", row.shop_name)));
        }
        if row.vacation_mode {
            return Err(bad(&format!("{} is on vacation and not accepting orders", row.shop_name)));
        }
        let available_stock = if variant_id.is_some() {
            row.variant_stock.unwrap_or(0)
        } else {
            row.stock
        };
        if available_stock < quantity {
            return Err(ApiError::Conflict(format!(
                "Only {available_stock} left of {}",
                row.variant_name.as_deref().unwrap_or(&row.name)
            )));
        }
        let mut unit_price = row.price_paisa;
        if let Some(sale) = row.sale_price_paisa {
            let started = row.sale_starts_at.map(|t| t <= now).unwrap_or(true);
            let not_ended = row.sale_ends_at.map(|t| t >= now).unwrap_or(true);
            if started && not_ended {
                unit_price = unit_price.min(sale);
            }
        }
        if let Some(flash) = row.flash_price_paisa {
            unit_price = unit_price.min(flash);
        }
        if let Some(variant_price) = row.variant_price_paisa {
            unit_price = variant_price;
        }
        if !commission_cache.contains_key(&row.category_id) {
            let rule = commission_rule_conn(conn, config, row.category_id).await?;
            commission_cache.insert(row.category_id, rule);
        }
        let shop = shops_map.entry(row.shop_id).or_insert_with(|| PreparedShop {
            shop_id: row.shop_id,
            shop_name: row.shop_name.clone(),
            lines: Vec::new(),
            subtotal_paisa: 0,
            discount_paisa: 0,
            delivery_fee_paisa: 0,
            eta_min_days: 1,
            eta_max_days: 3,
            cod_available: true,
            commission_paisa: 0,
            payment_fee_paisa: 0,
            total_paisa: 0,
            seller_net_paisa: 0,
        });
        shop.subtotal_paisa += unit_price * i64::from(quantity);
        shop.lines.push(PreparedLine {
            product_id: row.id,
            variant_id,
            variant_name: row.variant_name,
            product_name: row.name,
            category_id: row.category_id,
            unit_price_paisa: unit_price,
            quantity,
        });
    }

    let subtotal: i64 = shops_map.values().map(|s| s.subtotal_paisa).sum();

    let mut coupon: Option<CouponRow> = None;
    let mut total_discount = 0i64;
    if let Some(code) = coupon_code.map(str::trim).filter(|v| !v.is_empty()) {
        let lock_clause = if lock_rows { "FOR UPDATE" } else { "" };
        let sql = format!("SELECT * FROM coupons WHERE lower(code) = lower($1) {lock_clause}");
        let found = sqlx::query_as::<_, CouponRow>(&sql)
            .bind(code)
            .fetch_optional(&mut *conn)
            .await?
            .ok_or_else(|| bad("Coupon code is not valid"))?;
        if !found.is_active {
            return Err(bad("Coupon code is not active"));
        }
        if found.starts_at.map(|t| t > now).unwrap_or(false)
            || found.ends_at.map(|t| t < now).unwrap_or(false)
        {
            return Err(bad("Coupon code is not valid at this time"));
        }
        if let Some(limit) = found.usage_limit {
            if found.used_count >= limit {
                return Err(bad("Coupon usage limit has been reached"));
            }
        }
        let user_uses = sqlx::query_scalar::<_, i64>(
            "SELECT COUNT(*) FROM coupon_redemptions WHERE coupon_id = $1 AND user_id = $2",
        )
        .bind(found.id)
        .bind(user_id)
        .fetch_one(&mut *conn)
        .await?;
        if user_uses >= i64::from(found.per_user_limit) {
            return Err(bad("You have already used this coupon"));
        }
        let eligible_subtotal = if found.scope == "shop" {
            shops_map
                .get(&found.shop_id.unwrap_or(0))
                .map(|s| s.subtotal_paisa)
                .unwrap_or(0)
        } else {
            subtotal
        };
        if eligible_subtotal <= 0 {
            return Err(bad("Coupon does not apply to items in your cart"));
        }
        if eligible_subtotal < found.min_spend_paisa {
            return Err(bad(&format!(
                "Coupon needs a minimum spend of Rs {}",
                rupees_text(found.min_spend_paisa)
            )));
        }
        total_discount = if found.discount_type == "percent" {
            eligible_subtotal * found.discount_value / 100
        } else {
            found.discount_value
        };
        if let Some(cap) = found.max_discount_paisa {
            total_discount = total_discount.min(cap);
        }
        total_discount = total_discount.min(eligible_subtotal);
        coupon = Some(found);
    }

    let shop_ids: Vec<i64> = shops_map.keys().copied().collect();
    let weights: Vec<i64> = shop_ids
        .iter()
        .map(|shop_id| {
            if let Some(c) = &coupon {
                if c.scope == "shop" && c.shop_id != Some(*shop_id) {
                    return 0;
                }
            }
            shops_map[shop_id].subtotal_paisa
        })
        .collect();
    let discounts = allocate_discount(total_discount, &weights);

    let mut delivery_total = 0i64;
    for (index, shop_id) in shop_ids.iter().enumerate() {
        let shop = shops_map.get_mut(shop_id).expect("shop exists");
        shop.discount_paisa = discounts[index];
        let (fee, eta_min, eta_max, cod_available) = delivery_quote_conn(
            conn,
            config,
            district,
            municipality,
            shop.subtotal_paisa - shop.discount_paisa,
        )
        .await?;
        shop.delivery_fee_paisa = fee;
        shop.eta_min_days = eta_min;
        shop.eta_max_days = eta_max;
        shop.cod_available = cod_available;
        delivery_total += fee;
        shop.total_paisa = shop.subtotal_paisa + shop.delivery_fee_paisa - shop.discount_paisa;

        let taxable = shop.subtotal_paisa - shop.discount_paisa;
        let mut commission_numerator = 0i64;
        let mut fee_numerator = 0i64;
        for line in &shop.lines {
            let (commission_bps, fee_bps) = commission_cache[&line.category_id];
            let line_total = line.unit_price_paisa * i64::from(line.quantity);
            commission_numerator += line_total * commission_bps;
            fee_numerator += line_total * fee_bps;
        }
        shop.commission_paisa = if shop.subtotal_paisa > 0 {
            (taxable * commission_numerator + shop.subtotal_paisa * 5000)
                / (shop.subtotal_paisa * 10000)
        } else {
            0
        };
        shop.payment_fee_paisa = if payment_method == "cod" || shop.subtotal_paisa == 0 {
            0
        } else {
            let weighted_fee_bps = fee_numerator / shop.subtotal_paisa;
            let fee_bps = config.payment_fee_bps.max(weighted_fee_bps);
            (shop.total_paisa * fee_bps + 5000) / 10000
        };
        shop.seller_net_paisa = shop.total_paisa - shop.commission_paisa - shop.payment_fee_paisa;
    }

    Ok(PreparedCheckout {
        shops: shops_map.into_values().collect(),
        subtotal_paisa: subtotal,
        discount_paisa: total_discount,
        delivery_fee_paisa: delivery_total,
        total_paisa: subtotal + delivery_total - total_discount,
        coupon,
    })
}

fn prepared_checkout_json(prepared: &PreparedCheckout, payment_method: &str) -> Value {
    json!({
        "payment_method": payment_method,
        "subtotal_paisa": prepared.subtotal_paisa,
        "discount_paisa": prepared.discount_paisa,
        "delivery_fee_paisa": prepared.delivery_fee_paisa,
        "total_paisa": prepared.total_paisa,
        "coupon": prepared.coupon.as_ref().map(|c| json!({
            "code": c.code, "scope": c.scope, "discount_paisa": prepared.discount_paisa
        })),
        "shops": prepared.shops.iter().map(|shop| json!({
            "shop_id": shop.shop_id,
            "shop_name": shop.shop_name,
            "subtotal_paisa": shop.subtotal_paisa,
            "discount_paisa": shop.discount_paisa,
            "delivery_fee_paisa": shop.delivery_fee_paisa,
            "total_paisa": shop.total_paisa,
            "eta_min_days": shop.eta_min_days,
            "eta_max_days": shop.eta_max_days,
            "cod_available": shop.cod_available,
            "items": shop.lines.iter().map(|line| json!({
                "product_id": line.product_id,
                "variant_id": line.variant_id,
                "variant_name": line.variant_name,
                "product_name": line.product_name,
                "unit_price_paisa": line.unit_price_paisa,
                "quantity": line.quantity,
                "line_total_paisa": line.unit_price_paisa * i64::from(line.quantity)
            })).collect::<Vec<_>>()
        })).collect::<Vec<_>>()
    })
}

async fn checkout_quote(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(input): Json<QuoteInput>,
) -> ApiResult<Json<Value>> {
    let user = authenticate(&state, &headers).await?;
    let payment_method = input.payment_method.unwrap_or_else(|| "cod".to_string());
    if !matches!(payment_method.as_str(), "cod" | "esewa" | "khalti") {
        return Err(bad("Unknown payment method"));
    }
    let (district, municipality) = if input.address_id.is_some() || input.delivery.is_some() {
        let resolved = resolve_delivery(&state, &user, input.delivery, input.address_id).await?;
        (resolved.district, resolved.municipality)
    } else {
        (
            input.district.unwrap_or_else(|| "Chitwan".to_string()),
            input.municipality.unwrap_or_else(|| "Bharatpur".to_string()),
        )
    };
    let mut tx = state.pool.begin().await?;
    let prepared = prepare_checkout(
        &mut tx,
        &state.config,
        user.id,
        &input.items,
        &district,
        &municipality,
        &payment_method,
        input.coupon_code.as_deref(),
        false,
    )
    .await?;
    tx.rollback().await?;
    Ok(Json(prepared_checkout_json(&prepared, &payment_method)))
}

async fn checkout_orders_json(state: &AppState, checkout_id: i64) -> ApiResult<Value> {
    let orders = sqlx::query_as::<_, OrderRow>(&format!(
        "{ORDER_SELECT} WHERE o.checkout_id = $1 ORDER BY o.id"
    ))
    .bind(checkout_id)
    .fetch_all(&state.pool)
    .await?;
    Ok(serde_json::to_value(orders_with_items(&state.pool, orders).await?)
        .unwrap_or_else(|_| json!([])))
}

async fn create_checkout(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(input): Json<CheckoutInput>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    let user = authenticate(&state, &headers).await?;
    let payment_method = input.payment_method.clone().unwrap_or_else(|| "cod".to_string());
    if !matches!(payment_method.as_str(), "cod" | "esewa" | "khalti") {
        return Err(bad("Unknown payment method"));
    }
    let idempotency_key = input.idempotency_key.trim().to_string();
    if !(8..=120).contains(&idempotency_key.chars().count()) {
        return Err(bad("Invalid idempotency key"));
    }

    let existing = sqlx::query_as::<_, (i64, String, String, i64, Option<DateTime<Utc>>)>(
        "SELECT id, payment_method, payment_status, total_paisa, expires_at
         FROM checkout_groups WHERE customer_id = $1 AND idempotency_key = $2",
    )
    .bind(user.id)
    .bind(&idempotency_key)
    .fetch_optional(&state.pool)
    .await?;
    if let Some((checkout_id, existing_method, payment_status, _total, expires_at)) = existing {
        let orders = checkout_orders_json(&state, checkout_id).await?;
        let mut payment = Value::Null;
        let mut payment_error = Value::Null;
        let expired = expires_at.map(|t| t < Utc::now()).unwrap_or(false);
        if existing_method != "cod" && payment_status != "paid" && !expired {
            match start_payment(&state, &user, checkout_id, &existing_method).await {
                Ok(value) => payment = value,
                Err(e) => payment_error = json!(format!("{e:?}")),
            }
        }
        return Ok((
            StatusCode::OK,
            Json(json!({
                "checkout_id": checkout_id,
                "orders": orders,
                "payment": payment,
                "payment_error": payment_error,
                "idempotent_replay": true
            })),
        ));
    }

    let delivery = resolve_delivery(&state, &user, input.delivery.clone(), input.address_id).await?;
    let mut tx = state.pool.begin().await?;
    let prepared = prepare_checkout(
        &mut tx,
        &state.config,
        user.id,
        &input.items,
        &delivery.district,
        &delivery.municipality,
        &payment_method,
        input.coupon_code.as_deref(),
        true,
    )
    .await?;
    if payment_method == "cod" && prepared.shops.iter().any(|s| !s.cod_available) {
        return Err(bad("Cash on Delivery is not available for this delivery area"));
    }
    if prepared.total_paisa <= 0 {
        return Err(bad("Order total must be greater than zero"));
    }

    let expires_at = if payment_method == "cod" {
        None
    } else {
        Some(Utc::now() + Duration::minutes(30))
    };
    let checkout_id = sqlx::query_scalar::<_, i64>(
        "INSERT INTO checkout_groups
            (customer_id, idempotency_key, payment_method, payment_status,
             subtotal_paisa, discount_paisa, delivery_fee_paisa, total_paisa, coupon_id, expires_at)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)
         RETURNING id",
    )
    .bind(user.id)
    .bind(&idempotency_key)
    .bind(&payment_method)
    .bind(if payment_method == "cod" { "cod_pending" } else { "pending" })
    .bind(prepared.subtotal_paisa)
    .bind(prepared.discount_paisa)
    .bind(prepared.delivery_fee_paisa)
    .bind(prepared.total_paisa)
    .bind(prepared.coupon.as_ref().map(|c| c.id))
    .bind(expires_at)
    .fetch_one(&mut *tx)
    .await?;

    if let Some(coupon) = &prepared.coupon {
        sqlx::query(
            "INSERT INTO coupon_redemptions (coupon_id, user_id, checkout_id, discount_paisa)
             VALUES ($1, $2, $3, $4)",
        )
        .bind(coupon.id)
        .bind(user.id)
        .bind(checkout_id)
        .bind(prepared.discount_paisa)
        .execute(&mut *tx)
        .await?;
        sqlx::query("UPDATE coupons SET used_count = used_count + 1 WHERE id = $1")
            .bind(coupon.id)
            .execute(&mut *tx)
            .await?;
    }

    let order_status = if payment_method == "cod" { "pending" } else { "pending_payment" };
    let order_payment_status = if payment_method == "cod" { "cod_pending" } else { "pending" };
    let mut seller_notifications: Vec<(i64, i64, String)> = Vec::new();

    for shop in &prepared.shops {
        let order_id = sqlx::query_scalar::<_, i64>(
            "INSERT INTO orders
                (checkout_id, customer_id, shop_id, status, subtotal_paisa, discount_paisa,
                 delivery_fee_paisa, total_paisa, payment_method, payment_status,
                 delivery_full_name, delivery_phone, delivery_district, delivery_municipality,
                 delivery_street, delivery_landmark, coupon_id, address_id,
                 estimated_delivery_days, commission_paisa, payment_fee_paisa, seller_net_paisa)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10,
                     $11, $12, $13, $14, $15, $16, $17, $18, $19, $20, $21, $22)
             RETURNING id",
        )
        .bind(checkout_id)
        .bind(user.id)
        .bind(shop.shop_id)
        .bind(order_status)
        .bind(shop.subtotal_paisa)
        .bind(shop.discount_paisa)
        .bind(shop.delivery_fee_paisa)
        .bind(shop.total_paisa)
        .bind(&payment_method)
        .bind(order_payment_status)
        .bind(&delivery.full_name)
        .bind(&delivery.phone)
        .bind(&delivery.district)
        .bind(&delivery.municipality)
        .bind(match &delivery.ward {
            Some(ward) => format!("Ward {ward}, {}", delivery.street_address),
            None => delivery.street_address.clone(),
        })
        .bind(&delivery.landmark)
        .bind(prepared.coupon.as_ref().map(|c| c.id))
        .bind(delivery.address_id)
        .bind(shop.eta_max_days)
        .bind(shop.commission_paisa)
        .bind(shop.payment_fee_paisa)
        .bind(shop.seller_net_paisa)
        .fetch_one(&mut *tx)
        .await?;

        for line in &shop.lines {
            sqlx::query(
                "INSERT INTO order_items
                    (order_id, product_id, product_name, unit_price_paisa, quantity,
                     line_total_paisa, variant_id, variant_name)
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
            )
            .bind(order_id)
            .bind(line.product_id)
            .bind(&line.product_name)
            .bind(line.unit_price_paisa)
            .bind(line.quantity)
            .bind(line.unit_price_paisa * i64::from(line.quantity))
            .bind(line.variant_id)
            .bind(&line.variant_name)
            .execute(&mut *tx)
            .await?;

            if let Some(variant_id) = line.variant_id {
                sqlx::query("UPDATE product_variants SET stock = stock - $1 WHERE id = $2")
                    .bind(line.quantity)
                    .bind(variant_id)
                    .execute(&mut *tx)
                    .await?;
            } else {
                sqlx::query("UPDATE products SET stock = stock - $1 WHERE id = $2")
                    .bind(line.quantity)
                    .bind(line.product_id)
                    .execute(&mut *tx)
                    .await?;
            }
            sqlx::query("UPDATE products SET sold_count = sold_count + $1 WHERE id = $2")
                .bind(i64::from(line.quantity))
                .bind(line.product_id)
                .execute(&mut *tx)
                .await?;
            sqlx::query(
                "UPDATE flash_sale_items SET sold_count = sold_count + $1
                 WHERE product_id = $2 AND flash_sale_id IN (
                    SELECT id FROM flash_sales
                    WHERE is_active AND starts_at <= now() AND ends_at >= now())",
            )
            .bind(line.quantity)
            .bind(line.product_id)
            .execute(&mut *tx)
            .await?;
            sqlx::query(
                "INSERT INTO inventory_movements
                    (shop_id, product_id, variant_id, delta, reason, reference_type, reference_id, created_by)
                 VALUES ($1, $2, $3, $4, 'order_reserved', 'order', $5, $6)",
            )
            .bind(shop.shop_id)
            .bind(line.product_id)
            .bind(line.variant_id)
            .bind(-line.quantity)
            .bind(order_id)
            .bind(user.id)
            .execute(&mut *tx)
            .await?;
            if let Some(expires) = expires_at {
                sqlx::query(
                    "INSERT INTO stock_reservations
                        (checkout_id, order_id, product_id, variant_id, quantity, expires_at)
                     VALUES ($1, $2, $3, $4, $5, $6)",
                )
                .bind(checkout_id)
                .bind(order_id)
                .bind(line.product_id)
                .bind(line.variant_id)
                .bind(line.quantity)
                .bind(expires)
                .execute(&mut *tx)
                .await?;
            }
        }

        sqlx::query("INSERT INTO shipments (order_id, status) VALUES ($1, 'pending')")
            .bind(order_id)
            .execute(&mut *tx)
            .await?;
        order_event_conn(
            &mut tx,
            order_id,
            Some(user.id),
            "created",
            None,
            Some(order_status),
            if payment_method == "cod" {
                "Order placed with Cash on Delivery"
            } else {
                "Order created, waiting for online payment"
            },
        )
        .await?;

        let owner_id = sqlx::query_scalar::<_, i64>("SELECT owner_id FROM shops WHERE id = $1")
            .bind(shop.shop_id)
            .fetch_one(&mut *tx)
            .await?;
        seller_notifications.push((owner_id, order_id, shop.shop_name.clone()));
    }

    if payment_method == "cod" {
        sqlx::query(
            "DELETE FROM cart_items WHERE cart_id IN (SELECT id FROM carts WHERE user_id = $1)",
        )
        .bind(user.id)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;

    if payment_method == "cod" {
        for (owner_id, order_id, _shop_name) in &seller_notifications {
            notify_best_effort(
                &state,
                *owner_id,
                "new_order",
                "New COD order",
                &format!("Order #{order_id} is waiting for confirmation."),
                Some("/#/seller"),
            )
            .await;
        }
        notify_best_effort(
            &state,
            user.id,
            "order_placed",
            "Order placed",
            "Your Cash on Delivery order has been placed.",
            Some("/#/orders"),
        )
        .await;
    } else {
        notify_best_effort(
            &state,
            user.id,
            "payment_pending",
            "Complete your payment",
            "Your order is reserved for 30 minutes while payment completes.",
            Some("/#/orders"),
        )
        .await;
    }

    let orders = checkout_orders_json(&state, checkout_id).await?;
    let mut payment = Value::Null;
    let mut payment_error = Value::Null;
    if payment_method != "cod" {
        match start_payment(&state, &user, checkout_id, &payment_method).await {
            Ok(value) => payment = value,
            Err(e) => {
                payment_error = json!(match e {
                    ApiError::BadRequest(m) | ApiError::Conflict(m) => m,
                    _ => "Payment could not be started. You can retry from your orders.".to_string(),
                });
            }
        }
    }
    Ok((
        StatusCode::CREATED,
        Json(json!({
            "checkout_id": checkout_id,
            "orders": orders,
            "subtotal_paisa": prepared.subtotal_paisa,
            "discount_paisa": prepared.discount_paisa,
            "delivery_fee_paisa": prepared.delivery_fee_paisa,
            "total_paisa": prepared.total_paisa,
            "payment": payment,
            "payment_error": payment_error
        })),
    ))
}

// ---------------------------------------------------------------------------
// Ledger helpers
// ---------------------------------------------------------------------------

async fn insert_ledger_conn(
    conn: &mut PgConnection,
    shop_id: i64,
    order_id: Option<i64>,
    entry_type: &str,
    amount_paisa: i64,
    status: &str,
    reference_type: &str,
    reference_id: i64,
    available_at: Option<DateTime<Utc>>,
    note: Option<&str>,
) -> ApiResult<bool> {
    let result = sqlx::query(
        "INSERT INTO seller_ledger_entries
            (shop_id, order_id, entry_type, amount_paisa, status,
             reference_type, reference_id, available_at, note)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)
         ON CONFLICT (shop_id, entry_type, reference_type, reference_id) DO NOTHING",
    )
    .bind(shop_id)
    .bind(order_id)
    .bind(entry_type)
    .bind(amount_paisa)
    .bind(status)
    .bind(reference_type)
    .bind(reference_id)
    .bind(available_at)
    .bind(note)
    .execute(&mut *conn)
    .await?;
    Ok(result.rows_affected() > 0)
}

async fn refresh_seller_balance_conn(conn: &mut PgConnection, shop_id: i64) -> ApiResult<()> {
    sqlx::query(
        "INSERT INTO seller_balances
            (shop_id, pending_paisa, available_paisa, settled_unpaid_paisa, paid_out_paisa)
         SELECT $1,
            COALESCE(SUM(amount_paisa) FILTER (WHERE status = 'pending_reserve'), 0),
            COALESCE(SUM(amount_paisa) FILTER (WHERE status = 'available'), 0),
            COALESCE(SUM(amount_paisa) FILTER (WHERE status = 'settled'), 0),
            COALESCE(-SUM(amount_paisa) FILTER (WHERE entry_type IN ('payout_debit', 'payout_reversal')), 0)
         FROM seller_ledger_entries WHERE shop_id = $1
         ON CONFLICT (shop_id) DO UPDATE SET
            pending_paisa = EXCLUDED.pending_paisa,
            available_paisa = EXCLUDED.available_paisa,
            settled_unpaid_paisa = EXCLUDED.settled_unpaid_paisa,
            paid_out_paisa = EXCLUDED.paid_out_paisa,
            updated_at = now()",
    )
    .bind(shop_id)
    .execute(&mut *conn)
    .await?;
    Ok(())
}

async fn ensure_sale_credit_conn(
    conn: &mut PgConnection,
    config: &Config,
    order_id: i64,
    delivered: bool,
) -> ApiResult<()> {
    let order = sqlx::query_as::<_, (i64, i64, Option<DateTime<Utc>>)>(
        "SELECT shop_id, seller_net_paisa, delivered_at FROM orders WHERE id = $1",
    )
    .bind(order_id)
    .fetch_optional(&mut *conn)
    .await?;
    let Some((shop_id, seller_net, delivered_at)) = order else {
        return Ok(());
    };
    let available_at = if delivered {
        Some(
            delivered_at.unwrap_or_else(Utc::now)
                + Duration::days(config.settlement_reserve_days),
        )
    } else {
        None
    };
    let inserted = insert_ledger_conn(
        conn,
        shop_id,
        Some(order_id),
        "sale_credit",
        seller_net,
        "pending_reserve",
        "order",
        order_id,
        available_at,
        Some("Seller net after commission and payment fee"),
    )
    .await?;
    if !inserted && delivered {
        sqlx::query(
            "UPDATE seller_ledger_entries SET available_at = COALESCE(available_at, $1)
             WHERE shop_id = $2 AND order_id = $3
               AND entry_type IN ('sale_credit', 'refund_debit')
               AND status = 'pending_reserve'",
        )
        .bind(available_at)
        .bind(shop_id)
        .bind(order_id)
        .execute(&mut *conn)
        .await?;
    }
    refresh_seller_balance_conn(conn, shop_id).await?;
    Ok(())
}

async fn apply_refund_ledger_conn(
    conn: &mut PgConnection,
    refund_id: i64,
    order_id: i64,
    refund_amount_paisa: i64,
) -> ApiResult<()> {
    let order = sqlx::query_as::<_, (i64, i64, i64)>(
        "SELECT shop_id, total_paisa, seller_net_paisa FROM orders WHERE id = $1",
    )
    .bind(order_id)
    .fetch_optional(&mut *conn)
    .await?;
    let Some((shop_id, total, seller_net)) = order else {
        return Ok(());
    };
    if total <= 0 || refund_amount_paisa <= 0 {
        return Ok(());
    }
    let debit = (seller_net * refund_amount_paisa + total / 2) / total;
    // While the sale is still on hold, the refund comes out of the held money
    // and is released together with it.
    let held = sqlx::query_as::<_, (Option<DateTime<Utc>>,)>(
        "SELECT available_at FROM seller_ledger_entries
         WHERE shop_id = $1 AND order_id = $2 AND entry_type = 'sale_credit'
           AND status = 'pending_reserve' FOR UPDATE",
    )
    .bind(shop_id)
    .bind(order_id)
    .fetch_optional(&mut *conn)
    .await?;
    let (status, available_at) = match held {
        Some((release_at,)) => ("pending_reserve", release_at),
        None => ("available", Some(Utc::now())),
    };
    insert_ledger_conn(
        conn,
        shop_id,
        Some(order_id),
        "refund_debit",
        -debit,
        status,
        "refund",
        refund_id,
        available_at,
        Some("Refund debit against seller balance"),
    )
    .await?;
    refresh_seller_balance_conn(conn, shop_id).await?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Online payments: eSewa ePay v2 and Khalti ePayment
// ---------------------------------------------------------------------------

#[derive(sqlx::FromRow, Clone)]
struct PaymentAttemptRow {
    id: i64,
    attempt_ref: String,
    checkout_id: i64,
    customer_id: i64,
    provider: String,
    amount_paisa: i64,
    status: String,
    provider_ref: Option<String>,
    provider_transaction_id: Option<String>,
    expires_at: Option<DateTime<Utc>>,
    created_at: DateTime<Utc>,
}

fn attempt_json(attempt: &PaymentAttemptRow) -> Value {
    json!({
        "id": attempt.id,
        "attempt_ref": attempt.attempt_ref,
        "checkout_id": attempt.checkout_id,
        "provider": attempt.provider,
        "amount_paisa": attempt.amount_paisa,
        "status": attempt.status,
        "provider_ref": attempt.provider_ref,
        "provider_transaction_id": attempt.provider_transaction_id,
        "expires_at": attempt.expires_at,
        "created_at": attempt.created_at
    })
}

fn esewa_settings(config: &Config) -> ApiResult<(String, String, String, String)> {
    if config.esewa_env == "production" {
        if config.esewa_product_code.is_empty() || config.esewa_secret_key.is_empty() {
            return Err(ApiError::Conflict(
                "eSewa production credentials are not configured".to_string(),
            ));
        }
        Ok((
            "https://epay.esewa.com.np/api/epay/main/v2/form".to_string(),
            "https://epay.esewa.com.np/api/epay/transaction/status/".to_string(),
            config.esewa_product_code.clone(),
            config.esewa_secret_key.clone(),
        ))
    } else {
        Ok((
            "https://rc-epay.esewa.com.np/api/epay/main/v2/form".to_string(),
            "https://rc.esewa.com.np/api/epay/transaction/status/".to_string(),
            if config.esewa_product_code.is_empty() {
                "EPAYTEST".to_string()
            } else {
                config.esewa_product_code.clone()
            },
            if config.esewa_secret_key.is_empty() {
                "8gBm/:&EnhH.1/q".to_string()
            } else {
                config.esewa_secret_key.clone()
            },
        ))
    }
}

fn khalti_settings(config: &Config) -> ApiResult<(String, String)> {
    if config.khalti_secret_key.is_empty() {
        return Err(ApiError::Conflict(
            "Khalti secret key is not configured. Add KHALTI_SECRET_KEY to enable Khalti.".to_string(),
        ));
    }
    let base = if config.khalti_env == "production" {
        "https://khalti.com/api/v2"
    } else {
        "https://dev.khalti.com/api/v2"
    };
    Ok((base.to_string(), config.khalti_secret_key.clone()))
}

fn http_client() -> ApiResult<reqwest::Client> {
    reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(20))
        .build()
        .map_err(|e| ApiError::Internal(e.to_string()))
}

async fn start_payment(
    state: &AppState,
    user: &UserRow,
    checkout_id: i64,
    method: &str,
) -> ApiResult<Value> {
    if !matches!(method, "esewa" | "khalti") {
        return Err(bad("Payment method must be eSewa or Khalti"));
    }
    let checkout = sqlx::query_as::<_, (i64, i64, String, Option<DateTime<Utc>>)>(
        "SELECT customer_id, total_paisa, payment_status, expires_at
         FROM checkout_groups WHERE id = $1",
    )
    .bind(checkout_id)
    .fetch_optional(&state.pool)
    .await?
    .ok_or(ApiError::NotFound)?;
    if checkout.0 != user.id && user.role != "admin" {
        return Err(ApiError::NotFound);
    }
    if checkout.2 == "paid" {
        return Err(ApiError::Conflict("This checkout is already paid".to_string()));
    }
    if checkout.3.map(|t| t < Utc::now()).unwrap_or(false) {
        return Err(ApiError::Conflict(
            "This checkout has expired. Please place the order again.".to_string(),
        ));
    }
    let amount = checkout.1;
    let expires_at = Utc::now() + Duration::minutes(30);

    let mut tx = state.pool.begin().await?;
    sqlx::query(
        "UPDATE checkout_groups SET payment_method = $1, payment_status = 'pending',
            expires_at = GREATEST(COALESCE(expires_at, $2), $2)
         WHERE id = $3",
    )
    .bind(method)
    .bind(expires_at)
    .bind(checkout_id)
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "UPDATE orders SET payment_method = $1, payment_status = 'pending'
         WHERE checkout_id = $2 AND status = 'pending_payment'",
    )
    .bind(method)
    .bind(checkout_id)
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "UPDATE stock_reservations SET expires_at = GREATEST(expires_at, $1)
         WHERE checkout_id = $2 AND status = 'reserved'",
    )
    .bind(expires_at)
    .bind(checkout_id)
    .execute(&mut *tx)
    .await?;
    let attempt = sqlx::query_as::<_, PaymentAttemptRow>(
        "INSERT INTO payment_attempts (checkout_id, customer_id, provider, amount_paisa, expires_at)
         VALUES ($1, $2, $3, $4, $5)
         RETURNING id, attempt_ref, checkout_id, customer_id, provider, amount_paisa,
                   status, provider_ref, provider_transaction_id, expires_at, created_at",
    )
    .bind(checkout_id)
    .bind(checkout.0)
    .bind(method)
    .bind(amount)
    .bind(expires_at)
    .fetch_one(&mut *tx)
    .await?;
    tx.commit().await?;

    if method == "esewa" {
        let (form_url, _status_url, product_code, secret) = esewa_settings(&state.config)?;
        let total_amount = rupees_text(amount);
        let signed_message = format!(
            "total_amount={total_amount},transaction_uuid={},product_code={product_code}",
            attempt.attempt_ref
        );
        let signature = esewa_sign(&secret, &signed_message)?;
        let return_url = format!(
            "{}/api/payments/esewa/return/{}",
            state.config.public_api_url, attempt.attempt_ref
        );
        return Ok(json!({
            "provider": "esewa",
            "attempt_ref": attempt.attempt_ref,
            "amount_paisa": amount,
            "form_url": form_url,
            "fields": {
                "amount": total_amount,
                "tax_amount": "0",
                "total_amount": total_amount,
                "transaction_uuid": attempt.attempt_ref,
                "product_code": product_code,
                "product_service_charge": "0",
                "product_delivery_charge": "0",
                "success_url": return_url,
                "failure_url": return_url,
                "signed_field_names": "total_amount,transaction_uuid,product_code",
                "signature": signature
            }
        }));
    }

    // Khalti initiate.
    let (base, secret) = khalti_settings(&state.config)?;
    let phone = sqlx::query_scalar::<_, Option<String>>(
        "SELECT delivery_phone FROM orders WHERE checkout_id = $1 ORDER BY id LIMIT 1",
    )
    .bind(checkout_id)
    .fetch_optional(&state.pool)
    .await?
    .flatten()
    .or_else(|| user.phone.clone())
    .unwrap_or_else(|| "9800000000".to_string());
    let return_url = format!(
        "{}/api/payments/khalti/return/{}",
        state.config.public_api_url, attempt.attempt_ref
    );
    let response = http_client()?
        .post(format!("{base}/epayment/initiate/"))
        .header("Authorization", format!("Key {secret}"))
        .json(&json!({
            "return_url": return_url,
            "website_url": state.config.public_web_url,
            "amount": amount,
            "purchase_order_id": attempt.attempt_ref,
            "purchase_order_name": format!("Aruvaam checkout {checkout_id}"),
            "customer_info": {
                "name": user.full_name,
                "email": user.email,
                "phone": phone
            }
        }))
        .send()
        .await
        .map_err(|e| ApiError::Conflict(format!("Could not reach Khalti: {e}")))?;
    let status = response.status();
    let text = response.text().await.unwrap_or_default();
    let body: Value = serde_json::from_str(&text).unwrap_or_else(|_| json!({ "raw": text }));
    if !status.is_success() {
        sqlx::query(
            "UPDATE payment_attempts SET status = 'failed', raw_response = $1,
                failure_reason = $2 WHERE id = $3",
        )
        .bind(&body)
        .bind(body.get("detail").and_then(Value::as_str).unwrap_or("Khalti initiate failed"))
        .bind(attempt.id)
        .execute(&state.pool)
        .await?;
        let detail = body
            .get("detail")
            .and_then(Value::as_str)
            .or_else(|| body.get("error_key").and_then(Value::as_str))
            .unwrap_or("Khalti could not start this payment");
        return Err(ApiError::Conflict(detail.to_string()));
    }
    let pidx = body.get("pidx").and_then(Value::as_str).map(str::to_string);
    let payment_url = body.get("payment_url").and_then(Value::as_str).map(str::to_string);
    sqlx::query(
        "UPDATE payment_attempts SET status = 'pending', provider_ref = $1, raw_response = $2
         WHERE id = $3",
    )
    .bind(&pidx)
    .bind(&body)
    .bind(attempt.id)
    .execute(&state.pool)
    .await?;
    Ok(json!({
        "provider": "khalti",
        "attempt_ref": attempt.attempt_ref,
        "amount_paisa": amount,
        "pidx": pidx,
        "payment_url": payment_url
    }))
}

#[derive(Deserialize)]
struct PayCheckoutInput {
    payment_method: String,
}

async fn pay_checkout(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(checkout_id): Path<i64>,
    Json(input): Json<PayCheckoutInput>,
) -> ApiResult<Json<Value>> {
    let user = authenticate(&state, &headers).await?;
    Ok(Json(start_payment(&state, &user, checkout_id, &input.payment_method).await?))
}

enum PaymentOutcome {
    Paid {
        provider_ref: Option<String>,
        transaction_id: Option<String>,
        raw: Value,
    },
    Pending {
        raw: Value,
    },
    Failed {
        status: String,
        reason: String,
        raw: Value,
    },
    Refunded {
        partial: bool,
        raw: Value,
    },
}

fn verify_esewa_callback(config: &Config, data: &str) -> ApiResult<Value> {
    let (_form, _status, _product, secret) = esewa_settings(config)?;
    let decoded = BASE64
        .decode(data.trim())
        .map_err(|_| bad("Invalid eSewa callback data"))?;
    let payload: Value = serde_json::from_slice(&decoded)
        .map_err(|_| bad("Invalid eSewa callback payload"))?;
    let signed_fields = payload
        .get("signed_field_names")
        .and_then(Value::as_str)
        .ok_or_else(|| bad("eSewa callback is missing signed fields"))?;
    let signature = payload
        .get("signature")
        .and_then(Value::as_str)
        .ok_or_else(|| bad("eSewa callback is missing signature"))?;
    let mut parts = Vec::new();
    for field in signed_fields.split(',') {
        let value = payload.get(field).cloned().unwrap_or(Value::Null);
        let text = match value {
            Value::String(s) => s,
            Value::Number(n) => n.to_string(),
            Value::Bool(b) => b.to_string(),
            _ => String::new(),
        };
        parts.push(format!("{field}={text}"));
    }
    let expected = esewa_sign(&secret, &parts.join(","))?;
    if !constant_time_eq(&expected, signature) {
        return Err(ApiError::Conflict("eSewa callback signature did not verify".to_string()));
    }
    Ok(payload)
}

async fn gateway_outcome(
    state: &AppState,
    attempt: &PaymentAttemptRow,
    esewa_data: Option<&str>,
) -> ApiResult<PaymentOutcome> {
    if attempt.provider == "esewa" {
        if let Some(data) = esewa_data.filter(|v| !v.trim().is_empty()) {
            let payload = verify_esewa_callback(&state.config, data)?;
            let callback_ref = payload.get("transaction_uuid").and_then(Value::as_str);
            if callback_ref != Some(attempt.attempt_ref.as_str()) {
                return Err(ApiError::Conflict(
                    "eSewa callback does not match this payment attempt".to_string(),
                ));
            }
        }
        let (_form, status_url, product_code, _secret) = esewa_settings(&state.config)?;
        let response = http_client()?
            .get(&status_url)
            .query(&[
                ("product_code", product_code.as_str()),
                ("total_amount", rupees_text(attempt.amount_paisa).as_str()),
                ("transaction_uuid", attempt.attempt_ref.as_str()),
            ])
            .send()
            .await
            .map_err(|e| ApiError::Conflict(format!("Could not reach eSewa: {e}")))?;
        let text = response.text().await.unwrap_or_default();
        let body: Value = serde_json::from_str(&text).unwrap_or_else(|_| json!({ "raw": text }));
        let status = body
            .get("status")
            .and_then(Value::as_str)
            .unwrap_or("UNKNOWN")
            .to_uppercase();
        let amount_ok = body
            .get("total_amount")
            .and_then(parse_money_value)
            .map(|amount| amount == attempt.amount_paisa)
            .unwrap_or(false);
        return Ok(match status.as_str() {
            "COMPLETE" if amount_ok => PaymentOutcome::Paid {
                provider_ref: body.get("ref_id").and_then(Value::as_str).map(str::to_string),
                transaction_id: body.get("ref_id").and_then(Value::as_str).map(str::to_string),
                raw: body,
            },
            "COMPLETE" => PaymentOutcome::Failed {
                status: "failed".to_string(),
                reason: "eSewa amount did not match checkout total".to_string(),
                raw: body,
            },
            "PENDING" => PaymentOutcome::Pending { raw: body },
            "FULL_REFUND" => PaymentOutcome::Refunded { partial: false, raw: body },
            "PARTIAL_REFUND" => PaymentOutcome::Refunded { partial: true, raw: body },
            "CANCELED" | "CANCELLED" => PaymentOutcome::Failed {
                status: "cancelled".to_string(),
                reason: "Payment was cancelled at eSewa".to_string(),
                raw: body,
            },
            "NOT_FOUND" | "AMBIGUOUS" | "UNKNOWN" => PaymentOutcome::Pending { raw: body },
            _ => PaymentOutcome::Failed {
                status: "failed".to_string(),
                reason: format!("eSewa status: {status}"),
                raw: body,
            },
        });
    }

    // Khalti lookup by stored pidx; the return URL parameters are not trusted.
    let pidx = attempt
        .provider_ref
        .clone()
        .ok_or_else(|| ApiError::Conflict("Khalti payment was not initiated".to_string()))?;
    let (base, secret) = khalti_settings(&state.config)?;
    let response = http_client()?
        .post(format!("{base}/epayment/lookup/"))
        .header("Authorization", format!("Key {secret}"))
        .json(&json!({ "pidx": pidx }))
        .send()
        .await
        .map_err(|e| ApiError::Conflict(format!("Could not reach Khalti: {e}")))?;
    let text = response.text().await.unwrap_or_default();
    let body: Value = serde_json::from_str(&text).unwrap_or_else(|_| json!({ "raw": text }));
    let status = body.get("status").and_then(Value::as_str).unwrap_or("Unknown").to_string();
    let amount_ok = body
        .get("total_amount")
        .and_then(Value::as_i64)
        .map(|amount| amount == attempt.amount_paisa)
        .unwrap_or(false);
    Ok(match status.as_str() {
        "Completed" if amount_ok => PaymentOutcome::Paid {
            provider_ref: Some(pidx),
            transaction_id: body
                .get("transaction_id")
                .and_then(Value::as_str)
                .map(str::to_string),
            raw: body,
        },
        "Completed" => PaymentOutcome::Failed {
            status: "failed".to_string(),
            reason: "Khalti amount did not match checkout total".to_string(),
            raw: body,
        },
        "Pending" | "Initiated" | "Unknown" => PaymentOutcome::Pending { raw: body },
        "Refunded" => PaymentOutcome::Refunded { partial: false, raw: body },
        "Partially Refunded" => PaymentOutcome::Refunded { partial: true, raw: body },
        "Expired" => PaymentOutcome::Failed {
            status: "expired".to_string(),
            reason: "Khalti payment expired".to_string(),
            raw: body,
        },
        "User canceled" => PaymentOutcome::Failed {
            status: "cancelled".to_string(),
            reason: "Payment was cancelled at Khalti".to_string(),
            raw: body,
        },
        _ => PaymentOutcome::Failed {
            status: "failed".to_string(),
            reason: format!("Khalti status: {status}"),
            raw: body,
        },
    })
}

async fn load_attempt(state: &AppState, attempt_ref: &str) -> ApiResult<PaymentAttemptRow> {
    sqlx::query_as::<_, PaymentAttemptRow>(
        "SELECT id, attempt_ref, checkout_id, customer_id, provider, amount_paisa,
                status, provider_ref, provider_transaction_id, expires_at, created_at
         FROM payment_attempts WHERE attempt_ref = $1",
    )
    .bind(attempt_ref)
    .fetch_optional(&state.pool)
    .await?
    .ok_or(ApiError::NotFound)
}

async fn verify_attempt(
    state: &AppState,
    attempt_ref: &str,
    esewa_data: Option<&str>,
) -> ApiResult<Value> {
    let attempt = load_attempt(state, attempt_ref).await?;
    if attempt.status == "paid" {
        return Ok(json!({ "attempt": attempt_json(&attempt), "status": "paid" }));
    }
    let outcome = gateway_outcome(state, &attempt, esewa_data).await?;

    let mut notifications: Vec<(i64, String, String, String, String)> = Vec::new();
    let mut tx = state.pool.begin().await?;
    let locked = sqlx::query_as::<_, PaymentAttemptRow>(
        "SELECT id, attempt_ref, checkout_id, customer_id, provider, amount_paisa,
                status, provider_ref, provider_transaction_id, expires_at, created_at
         FROM payment_attempts WHERE id = $1 FOR UPDATE",
    )
    .bind(attempt.id)
    .fetch_one(&mut *tx)
    .await?;
    if locked.status == "paid" {
        tx.commit().await?;
        return Ok(json!({ "attempt": attempt_json(&locked), "status": "paid" }));
    }
    sqlx::query("SELECT id FROM checkout_groups WHERE id = $1 FOR UPDATE")
        .bind(locked.checkout_id)
        .fetch_one(&mut *tx)
        .await?;
    let orders = sqlx::query_as::<_, (i64, i64, i64, i64, String)>(
        "SELECT o.id, o.shop_id, s.owner_id, o.total_paisa, o.status
         FROM orders o JOIN shops s ON s.id = o.shop_id
         WHERE o.checkout_id = $1 ORDER BY o.id FOR UPDATE OF o",
    )
    .bind(locked.checkout_id)
    .fetch_all(&mut *tx)
    .await?;

    let result_status: String;
    match outcome {
        PaymentOutcome::Paid { provider_ref, transaction_id, raw } => {
            result_status = "paid".to_string();
            sqlx::query(
                "UPDATE payment_attempts SET status = 'paid', provider_ref = COALESCE($1, provider_ref),
                    provider_transaction_id = COALESCE($2, provider_transaction_id),
                    raw_response = $3, verified_at = now(), failure_reason = NULL
                 WHERE id = $4",
            )
            .bind(&provider_ref)
            .bind(&transaction_id)
            .bind(&raw)
            .bind(locked.id)
            .execute(&mut *tx)
            .await?;
            sqlx::query(
                "INSERT INTO payments
                    (checkout_id, attempt_id, provider, amount_paisa, status, provider_transaction_id, raw_response)
                 VALUES ($1, $2, $3, $4, 'paid', $5, $6)
                 ON CONFLICT (attempt_id) DO NOTHING",
            )
            .bind(locked.checkout_id)
            .bind(locked.id)
            .bind(&locked.provider)
            .bind(locked.amount_paisa)
            .bind(&transaction_id)
            .bind(&raw)
            .execute(&mut *tx)
            .await?;
            sqlx::query(
                "UPDATE checkout_groups SET payment_status = 'paid', paid_at = now() WHERE id = $1",
            )
            .bind(locked.checkout_id)
            .execute(&mut *tx)
            .await?;
            sqlx::query(
                "UPDATE stock_reservations SET status = 'confirmed'
                 WHERE checkout_id = $1 AND status = 'reserved'",
            )
            .bind(locked.checkout_id)
            .execute(&mut *tx)
            .await?;
            for (order_id, _shop_id, owner_id, _total, status) in &orders {
                if status == "pending_payment" {
                    sqlx::query(
                        "UPDATE orders SET status = 'pending', payment_status = 'paid' WHERE id = $1",
                    )
                    .bind(order_id)
                    .execute(&mut *tx)
                    .await?;
                    order_event_conn(
                        &mut tx,
                        *order_id,
                        Some(locked.customer_id),
                        "payment_paid",
                        Some("pending_payment"),
                        Some("pending"),
                        "Online payment confirmed",
                    )
                    .await?;
                    ensure_sale_credit_conn(&mut tx, &state.config, *order_id, false).await?;
                    notifications.push((
                        *owner_id,
                        "new_order".to_string(),
                        "New paid order".to_string(),
                        format!("Order #{order_id} has been paid and is ready to confirm."),
                        "/#/seller".to_string(),
                    ));
                }
            }
            sqlx::query(
                "DELETE FROM cart_items WHERE cart_id IN (SELECT id FROM carts WHERE user_id = $1)",
            )
            .bind(locked.customer_id)
            .execute(&mut *tx)
            .await?;
            notifications.push((
                locked.customer_id,
                "payment_paid".to_string(),
                "Payment successful".to_string(),
                "Your payment is confirmed and sellers have been notified.".to_string(),
                "/#/orders".to_string(),
            ));
        }
        PaymentOutcome::Pending { raw } => {
            result_status = "pending".to_string();
            sqlx::query(
                "UPDATE payment_attempts SET status = 'pending', raw_response = $1 WHERE id = $2",
            )
            .bind(&raw)
            .bind(locked.id)
            .execute(&mut *tx)
            .await?;
        }
        PaymentOutcome::Failed { status, reason, raw } => {
            result_status = status.clone();
            sqlx::query(
                "UPDATE payment_attempts SET status = $1, raw_response = $2, failure_reason = $3
                 WHERE id = $4",
            )
            .bind(&status)
            .bind(&raw)
            .bind(&reason)
            .bind(locked.id)
            .execute(&mut *tx)
            .await?;
            sqlx::query(
                "UPDATE checkout_groups SET payment_status = 'failed'
                 WHERE id = $1 AND payment_status <> 'paid'",
            )
            .bind(locked.checkout_id)
            .execute(&mut *tx)
            .await?;
            sqlx::query(
                "UPDATE orders SET payment_status = 'failed'
                 WHERE checkout_id = $1 AND status = 'pending_payment'",
            )
            .bind(locked.checkout_id)
            .execute(&mut *tx)
            .await?;
            notifications.push((
                locked.customer_id,
                "payment_failed".to_string(),
                "Payment not completed".to_string(),
                "Your payment did not complete. You can retry from your orders before the reservation expires.".to_string(),
                "/#/orders".to_string(),
            ));
        }
        PaymentOutcome::Refunded { partial, raw } => {
            result_status = if partial { "partially_refunded" } else { "refunded" }.to_string();
            sqlx::query(
                "UPDATE payment_attempts SET status = $1, raw_response = $2 WHERE id = $3",
            )
            .bind(&result_status)
            .bind(&raw)
            .bind(locked.id)
            .execute(&mut *tx)
            .await?;
            sqlx::query("UPDATE checkout_groups SET payment_status = $1 WHERE id = $2")
                .bind(&result_status)
                .bind(locked.checkout_id)
                .execute(&mut *tx)
                .await?;
            sqlx::query("UPDATE orders SET payment_status = $1 WHERE checkout_id = $2")
                .bind(&result_status)
                .bind(locked.checkout_id)
                .execute(&mut *tx)
                .await?;
            notifications.push((
                locked.customer_id,
                "payment_refunded".to_string(),
                "Payment refunded".to_string(),
                "Your gateway payment has been refunded.".to_string(),
                "/#/orders".to_string(),
            ));
        }
    }
    tx.commit().await?;
    if result_status == "paid" && orders.iter().any(|order| order.4 == "cancelled") {
        notify_admins_best_effort(
            state,
            "paid_cancelled_order",
            "Refund needed",
            &format!("Payment {attempt_ref} was received for a cancelled order. Please refund it."),
            Some("/#/admin"),
        )
        .await;
    }
    for (user_id, kind, title, body, link) in notifications {
        notify_best_effort(state, user_id, &kind, &title, &body, Some(&link)).await;
    }
    let refreshed = load_attempt(state, attempt_ref).await?;
    Ok(json!({ "attempt": attempt_json(&refreshed), "status": result_status }))
}

async fn verify_payment_handler(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(attempt_ref): Path<String>,
) -> ApiResult<Json<Value>> {
    let user = authenticate(&state, &headers).await?;
    let attempt = load_attempt(&state, &attempt_ref).await?;
    if attempt.customer_id != user.id && !matches!(user.role.as_str(), "admin" | "finance" | "support") {
        return Err(ApiError::NotFound);
    }
    Ok(Json(verify_attempt(&state, &attempt_ref, None).await?))
}

async fn payment_detail_handler(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(attempt_ref): Path<String>,
) -> ApiResult<Json<Value>> {
    let user = authenticate(&state, &headers).await?;
    let attempt = load_attempt(&state, &attempt_ref).await?;
    if attempt.customer_id != user.id && !matches!(user.role.as_str(), "admin" | "finance" | "support") {
        return Err(ApiError::NotFound);
    }
    Ok(Json(json!({ "attempt": attempt_json(&attempt), "status": attempt.status })))
}

async fn payment_return_redirect(
    state: &AppState,
    attempt_ref: &str,
    esewa_data: Option<&str>,
) -> Redirect {
    let status = match verify_attempt(state, attempt_ref, esewa_data).await {
        Ok(value) => value
            .get("status")
            .and_then(Value::as_str)
            .unwrap_or("pending")
            .to_string(),
        Err(e) => {
            tracing::warn!("payment return verification failed for {attempt_ref}: {e:?}");
            "error".to_string()
        }
    };
    Redirect::to(&format!(
        "{}/#/payment-result?attempt={attempt_ref}&status={status}",
        state.config.public_web_url
    ))
}

async fn esewa_return(
    State(state): State<AppState>,
    Path(attempt_ref): Path<String>,
    Query(params): Query<HashMap<String, String>>,
) -> Redirect {
    payment_return_redirect(&state, &attempt_ref, params.get("data").map(String::as_str)).await
}

async fn khalti_return(
    State(state): State<AppState>,
    Path(attempt_ref): Path<String>,
    Query(_params): Query<HashMap<String, String>>,
) -> Redirect {
    payment_return_redirect(&state, &attempt_ref, None).await
}

// ---------------------------------------------------------------------------
// Order lifecycle, shipments, cancellation
// ---------------------------------------------------------------------------

async fn order_timeline(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(order_id): Path<i64>,
) -> ApiResult<Json<Value>> {
    let user = authenticate(&state, &headers).await?;
    let access = sqlx::query_as::<_, (i64, i64)>(
        "SELECT o.customer_id, s.owner_id FROM orders o
         JOIN shops s ON s.id = o.shop_id WHERE o.id = $1",
    )
    .bind(order_id)
    .fetch_optional(&state.pool)
    .await?
    .ok_or(ApiError::NotFound)?;
    if access.0 != user.id && access.1 != user.id && !matches!(user.role.as_str(), "admin" | "support" | "finance" | "moderator") {
        return Err(ApiError::NotFound);
    }
    let order = order_response(&state.pool, order_id).await?;
    let events = sqlx::query_scalar::<_, Value>(
        "SELECT COALESCE(jsonb_agg(to_jsonb(e) ORDER BY e.created_at), '[]'::jsonb)
         FROM order_events e WHERE e.order_id = $1",
    )
    .bind(order_id)
    .fetch_one(&state.pool)
    .await?;
    let shipment = sqlx::query_scalar::<_, Option<Value>>(
        "SELECT to_jsonb(sh) FROM shipments sh WHERE sh.order_id = $1",
    )
    .bind(order_id)
    .fetch_one(&state.pool)
    .await?;
    let tracking = sqlx::query_scalar::<_, Value>(
        "SELECT COALESCE(jsonb_agg(to_jsonb(te) ORDER BY te.created_at), '[]'::jsonb)
         FROM tracking_events te
         JOIN shipments sh ON sh.id = te.shipment_id
         WHERE sh.order_id = $1",
    )
    .bind(order_id)
    .fetch_one(&state.pool)
    .await?;
    let reviewable = sqlx::query_scalar::<_, Value>(
        "SELECT COALESCE(jsonb_agg(jsonb_build_object(
            'order_item_id', oi.id, 'product_id', oi.product_id,
            'product_name', oi.product_name,
            'reviewed', EXISTS (SELECT 1 FROM reviews r WHERE r.order_item_id = oi.id)
         ) ORDER BY oi.id), '[]'::jsonb)
         FROM order_items oi JOIN orders o ON o.id = oi.order_id
         WHERE oi.order_id = $1 AND o.status = 'delivered'",
    )
    .bind(order_id)
    .fetch_one(&state.pool)
    .await?;
    Ok(Json(json!({
        "order": order,
        "events": events,
        "shipment": shipment,
        "tracking": tracking,
        "reviewable_items": reviewable
    })))
}

#[derive(Deserialize)]
struct CancelOrderInput {
    reason: Option<String>,
}

async fn cancel_order_internal(
    state: &AppState,
    actor: &UserRow,
    order_id: i64,
    reason: Option<String>,
    force: bool,
) -> ApiResult<Value> {
    let mut tx = state.pool.begin().await?;
    let order = sqlx::query_as::<_, (i64, i64, i64, i64, String, String, String, i64)>(
        "SELECT o.checkout_id, o.customer_id, o.shop_id, s.owner_id,
                o.status, o.payment_method, o.payment_status, o.total_paisa
         FROM orders o JOIN shops s ON s.id = o.shop_id
         WHERE o.id = $1 FOR UPDATE OF o",
    )
    .bind(order_id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(ApiError::NotFound)?;
    let (checkout_id, customer_id, _shop_id, owner_id, status, payment_method, payment_status, total) = order;
    let is_customer = actor.id == customer_id;
    let is_seller = actor.id == owner_id;
    if !force && !is_customer && !is_seller {
        return Err(ApiError::NotFound);
    }
    if status == "cancelled" {
        return Ok(json!({ "ok": true, "status": "cancelled" }));
    }
    let customer_cancellable = matches!(status.as_str(), "pending_payment" | "pending" | "confirmed" | "packed");
    let seller_cancellable = matches!(status.as_str(), "pending" | "confirmed" | "packed");
    if !force && ((is_customer && !customer_cancellable) || (is_seller && !seller_cancellable)) {
        return Err(ApiError::Conflict(format!(
            "Order in status {status} can no longer be cancelled"
        )));
    }
    if force && matches!(status.as_str(), "delivered" | "returned") {
        return Err(ApiError::Conflict(format!(
            "Order in status {status} cannot be cancelled; use returns/refunds"
        )));
    }

    let items = sqlx::query_as::<_, (i64, Option<i64>, i32)>(
        "SELECT product_id, variant_id, quantity FROM order_items WHERE order_id = $1",
    )
    .bind(order_id)
    .fetch_all(&mut *tx)
    .await?;
    restore_stock(&mut tx, order_id).await?;
    for (product_id, variant_id, quantity) in items {
        sqlx::query(
            "INSERT INTO inventory_movements
                (shop_id, product_id, variant_id, delta, reason, reference_type, reference_id, created_by)
             SELECT shop_id, $1, $2, $3, 'order_cancelled', 'order', $4, $5
             FROM orders WHERE id = $4",
        )
        .bind(product_id)
        .bind(variant_id)
        .bind(quantity)
        .bind(order_id)
        .bind(actor.id)
        .execute(&mut *tx)
        .await?;
    }
    sqlx::query(
        "UPDATE stock_reservations SET status = 'released'
         WHERE order_id = $1 AND status = 'reserved'",
    )
    .bind(order_id)
    .execute(&mut *tx)
    .await?;
    sqlx::query("UPDATE shipments SET status = 'cancelled' WHERE order_id = $1")
        .bind(order_id)
        .execute(&mut *tx)
        .await?;

    let mut refund_id: Option<i64> = None;
    let next_payment_status = if payment_status == "paid" {
        let id = sqlx::query_scalar::<_, i64>(
            "INSERT INTO refunds
                (order_id, checkout_id, amount_paisa, method, status, reason, requested_by)
             VALUES ($1, $2, $3, $4, 'requested', $5, $6)
             RETURNING id",
        )
        .bind(order_id)
        .bind(checkout_id)
        .bind(total)
        .bind(&payment_method)
        .bind(reason.clone())
        .bind(actor.id)
        .fetch_one(&mut *tx)
        .await?;
        refund_id = Some(id);
        "refund_pending"
    } else if payment_method == "cod" {
        "unpaid"
    } else {
        "failed"
    };
    sqlx::query(
        "UPDATE orders SET status = 'cancelled', cancelled_at = now(),
            cancellation_reason = $1, payment_status = $2
         WHERE id = $3",
    )
    .bind(&reason)
    .bind(next_payment_status)
    .bind(order_id)
    .execute(&mut *tx)
    .await?;
    order_event_conn(
        &mut tx,
        order_id,
        Some(actor.id),
        "cancelled",
        Some(&status),
        Some("cancelled"),
        reason.as_deref().unwrap_or("Order cancelled"),
    )
    .await?;

    // Release the coupon only when the whole checkout is cancelled unpaid.
    let remaining = sqlx::query_scalar::<_, i64>(
        "SELECT COUNT(*) FROM orders WHERE checkout_id = $1 AND status <> 'cancelled'",
    )
    .bind(checkout_id)
    .fetch_one(&mut *tx)
    .await?;
    if remaining == 0 && payment_status != "paid" {
        if let Some(coupon_id) = sqlx::query_scalar::<_, Option<i64>>(
            "DELETE FROM coupon_redemptions WHERE checkout_id = $1 RETURNING coupon_id",
        )
        .bind(checkout_id)
        .fetch_optional(&mut *tx)
        .await?
        .flatten()
        {
            sqlx::query(
                "UPDATE coupons SET used_count = GREATEST(used_count - 1, 0) WHERE id = $1",
            )
            .bind(coupon_id)
            .execute(&mut *tx)
            .await?;
        }
        sqlx::query(
            "UPDATE checkout_groups SET payment_status = 'failed'
             WHERE id = $1 AND payment_status <> 'paid'",
        )
        .bind(checkout_id)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;

    if actor.id != customer_id {
        notify_best_effort(
            state,
            customer_id,
            "order_cancelled",
            "Order cancelled",
            &format!("Order #{order_id} has been cancelled."),
            Some("/#/orders"),
        )
        .await;
    }
    if actor.id != owner_id {
        notify_best_effort(
            state,
            owner_id,
            "order_cancelled",
            "Order cancelled",
            &format!("Order #{order_id} has been cancelled."),
            Some("/#/seller"),
        )
        .await;
    }
    if refund_id.is_some() {
        notify_admins_best_effort(
            state,
            "refund_requested",
            "Refund needs review",
            &format!("A paid order #{order_id} was cancelled and needs a refund."),
            Some("/#/admin"),
        )
        .await;
    }
    Ok(json!({ "ok": true, "status": "cancelled", "refund_id": refund_id }))
}

async fn cancel_customer_order(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(order_id): Path<i64>,
    Json(input): Json<CancelOrderInput>,
) -> ApiResult<Json<Value>> {
    let user = authenticate(&state, &headers).await?;
    Ok(Json(
        cancel_order_internal(&state, &user, order_id, clean_optional(input.reason, 500)?, false).await?,
    ))
}

#[derive(Deserialize)]
struct SellerOrderStatusInput {
    status: String,
    carrier: Option<String>,
    tracking_number: Option<String>,
    note: Option<String>,
    estimated_delivery_at: Option<DateTime<Utc>>,
}

async fn seller_update_order_status(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(order_id): Path<i64>,
    Json(input): Json<SellerOrderStatusInput>,
) -> ApiResult<Json<Value>> {
    let user = authenticate(&state, &headers).await?;
    let shop = seller_shop(&state, &user).await?;
    if input.status == "cancelled" {
        return Ok(Json(
            cancel_order_internal(&state, &user, order_id, clean_optional(input.note, 500)?, false).await?,
        ));
    }
    let mut tx = state.pool.begin().await?;
    let order = sqlx::query_as::<_, (i64, String, String, String, i64, i64)>(
        "SELECT customer_id, status, payment_method, payment_status, total_paisa, checkout_id
         FROM orders WHERE id = $1 AND shop_id = $2 FOR UPDATE",
    )
    .bind(order_id)
    .bind(shop.id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(ApiError::NotFound)?;
    let (customer_id, current, payment_method, payment_status, total, checkout_id) = order;
    if !valid_transition(&current, &input.status) {
        return Err(ApiError::Conflict(format!(
            "Cannot move order from {current} to {}",
            input.status
        )));
    }
    let carrier = clean_optional(input.carrier, 120)?;
    let tracking = clean_optional(input.tracking_number, 120)?;
    let note = clean_optional(input.note, 500)?;

    sqlx::query(
        "UPDATE orders SET
            status = $1,
            packed_at = CASE WHEN $1 = 'packed' THEN now() ELSE packed_at END,
            shipped_at = CASE WHEN $1 = 'shipped' THEN now() ELSE shipped_at END,
            out_for_delivery_at = CASE WHEN $1 = 'out_for_delivery' THEN now() ELSE out_for_delivery_at END,
            delivered_at = CASE WHEN $1 = 'delivered' THEN now() ELSE delivered_at END,
            payment_status = CASE
                WHEN $1 = 'delivered' AND payment_method = 'cod' THEN 'paid'
                ELSE payment_status END
         WHERE id = $2",
    )
    .bind(&input.status)
    .bind(order_id)
    .execute(&mut *tx)
    .await?;

    let shipment_status = match input.status.as_str() {
        "confirmed" => "pending",
        "packed" => "packed",
        "shipped" => "shipped",
        "out_for_delivery" => "out_for_delivery",
        "delivered" => "delivered",
        "failed_delivery" => "failed_delivery",
        "returned" => "returned",
        _ => "pending",
    };
    let shipment_id = sqlx::query_scalar::<_, i64>(
        "INSERT INTO shipments
            (order_id, carrier, tracking_number, status, estimated_delivery_at, shipped_at, delivered_at, proof_note)
         VALUES ($1, $2, $3, $4, $5,
                 CASE WHEN $4 = 'shipped' THEN now() END,
                 CASE WHEN $4 = 'delivered' THEN now() END, $6)
         ON CONFLICT (order_id) DO UPDATE SET
            carrier = COALESCE(EXCLUDED.carrier, shipments.carrier),
            tracking_number = COALESCE(EXCLUDED.tracking_number, shipments.tracking_number),
            status = EXCLUDED.status,
            estimated_delivery_at = COALESCE(EXCLUDED.estimated_delivery_at, shipments.estimated_delivery_at),
            shipped_at = CASE WHEN EXCLUDED.status = 'shipped' THEN now() ELSE shipments.shipped_at END,
            delivered_at = CASE WHEN EXCLUDED.status = 'delivered' THEN now() ELSE shipments.delivered_at END,
            proof_note = COALESCE(EXCLUDED.proof_note, shipments.proof_note)
         RETURNING id",
    )
    .bind(order_id)
    .bind(&carrier)
    .bind(&tracking)
    .bind(shipment_status)
    .bind(input.estimated_delivery_at)
    .bind(&note)
    .fetch_one(&mut *tx)
    .await?;
    sqlx::query(
        "INSERT INTO tracking_events (shipment_id, status, note, created_by)
         VALUES ($1, $2, $3, $4)",
    )
    .bind(shipment_id)
    .bind(shipment_status)
    .bind(&note)
    .bind(user.id)
    .execute(&mut *tx)
    .await?;
    order_event_conn(
        &mut tx,
        order_id,
        Some(user.id),
        "status_changed",
        Some(&current),
        Some(&input.status),
        note.as_deref().unwrap_or("Order status updated"),
    )
    .await?;

    if input.status == "delivered" {
        if payment_method == "cod" && payment_status != "paid" {
            let existing = sqlx::query_scalar::<_, i64>(
                "SELECT COUNT(*) FROM payments WHERE checkout_id = $1 AND provider = 'cod'",
            )
            .bind(checkout_id)
            .fetch_one(&mut *tx)
            .await?;
            if existing == 0 {
                sqlx::query(
                    "INSERT INTO payments (checkout_id, provider, amount_paisa, status)
                     VALUES ($1, 'cod', $2, 'paid')",
                )
                .bind(checkout_id)
                .bind(total)
                .execute(&mut *tx)
                .await?;
            }
        }
        ensure_sale_credit_conn(&mut tx, &state.config, order_id, true).await?;
    }
    if input.status == "returned" {
        restore_stock(&mut tx, order_id).await?;
        if payment_status == "paid" {
            sqlx::query(
                "INSERT INTO refunds
                    (order_id, checkout_id, amount_paisa, method, status, reason, requested_by)
                 VALUES ($1, $2, $3, $4, 'requested', 'Order returned to seller', $5)",
            )
            .bind(order_id)
            .bind(checkout_id)
            .bind(total)
            .bind(&payment_method)
            .bind(user.id)
            .execute(&mut *tx)
            .await?;
            sqlx::query("UPDATE orders SET payment_status = 'refund_pending' WHERE id = $1")
                .bind(order_id)
                .execute(&mut *tx)
                .await?;
        }
    }
    tx.commit().await?;

    let (title, body) = match input.status.as_str() {
        "confirmed" => ("Order confirmed", format!("Order #{order_id} has been confirmed by the seller.")),
        "packed" => ("Order packed", format!("Order #{order_id} is packed and ready to ship.")),
        "shipped" => (
            "Order shipped",
            match &tracking {
                Some(t) => format!("Order #{order_id} has shipped. Tracking: {t}"),
                None => format!("Order #{order_id} has shipped."),
            },
        ),
        "out_for_delivery" => ("Out for delivery", format!("Order #{order_id} is out for delivery.")),
        "delivered" => ("Order delivered", format!("Order #{order_id} was delivered. Enjoy, and consider leaving a review.")),
        "failed_delivery" => ("Delivery attempt failed", format!("Delivery for order #{order_id} could not be completed.")),
        _ => ("Order updated", format!("Order #{order_id} is now {}.", input.status)),
    };
    notify_best_effort(&state, customer_id, "order_status", title, &body, Some("/#/orders")).await;
    Ok(Json(json!({ "ok": true, "status": input.status })))
}

// ---------------------------------------------------------------------------
// Returns and disputes
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
struct ReturnItemInput {
    order_item_id: i64,
    quantity: i32,
}

#[derive(Deserialize)]
struct ReturnInput {
    reason: String,
    description: Option<String>,
    image_urls: Option<Value>,
    items: Vec<ReturnItemInput>,
}

async fn create_return(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(order_id): Path<i64>,
    Json(input): Json<ReturnInput>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    let user = authenticate(&state, &headers).await?;
    if !matches!(
        input.reason.as_str(),
        "damaged" | "wrong_item" | "not_as_described" | "missing_item" | "quality_issue" | "changed_mind" | "other"
    ) {
        return Err(bad("Choose a valid return reason"));
    }
    if input.items.is_empty() {
        return Err(bad("Choose at least one item to return"));
    }
    let order = sqlx::query_as::<_, (i64, i64, String, Option<DateTime<Utc>>)>(
        "SELECT o.shop_id, s.owner_id, o.status, o.delivered_at
         FROM orders o JOIN shops s ON s.id = o.shop_id
         WHERE o.id = $1 AND o.customer_id = $2",
    )
    .bind(order_id)
    .bind(user.id)
    .fetch_optional(&state.pool)
    .await?
    .ok_or(ApiError::NotFound)?;
    if order.2 != "delivered" && order.2 != "return_requested" {
        return Err(bad("Only delivered orders can be returned"));
    }
    if let Some(delivered_at) = order.3 {
        if delivered_at + Duration::days(state.config.return_window_days) < Utc::now() {
            return Err(bad(&format!(
                "Return window of {} days has passed",
                state.config.return_window_days
            )));
        }
    }
    let active = sqlx::query_scalar::<_, i64>(
        "SELECT COUNT(*) FROM returns
         WHERE order_id = $1 AND status IN ('requested', 'approved', 'received', 'inspected', 'refund_pending')",
    )
    .bind(order_id)
    .fetch_one(&state.pool)
    .await?;
    if active > 0 {
        return Err(ApiError::Conflict("A return is already in progress for this order".to_string()));
    }

    let mut tx = state.pool.begin().await?;
    let return_id = sqlx::query_scalar::<_, i64>(
        "INSERT INTO returns (order_id, customer_id, shop_id, reason, description, image_urls)
         VALUES ($1, $2, $3, $4, $5, $6) RETURNING id",
    )
    .bind(order_id)
    .bind(user.id)
    .bind(order.0)
    .bind(&input.reason)
    .bind(clean_optional(input.description, 4000)?)
    .bind(input.image_urls.unwrap_or_else(|| json!([])))
    .fetch_one(&mut *tx)
    .await?;
    for item in &input.items {
        let ordered = sqlx::query_scalar::<_, Option<i32>>(
            "SELECT quantity FROM order_items WHERE id = $1 AND order_id = $2",
        )
        .bind(item.order_item_id)
        .bind(order_id)
        .fetch_one(&mut *tx)
        .await?
        .ok_or_else(|| bad("Return item does not belong to this order"))?;
        if item.quantity < 1 || item.quantity > ordered {
            return Err(bad("Return quantity is invalid"));
        }
        sqlx::query(
            "INSERT INTO return_items (return_id, order_item_id, quantity) VALUES ($1, $2, $3)",
        )
        .bind(return_id)
        .bind(item.order_item_id)
        .bind(item.quantity)
        .execute(&mut *tx)
        .await?;
    }
    sqlx::query("UPDATE orders SET status = 'return_requested' WHERE id = $1 AND status = 'delivered'")
        .bind(order_id)
        .execute(&mut *tx)
        .await?;
    order_event_conn(
        &mut tx,
        order_id,
        Some(user.id),
        "return_requested",
        Some("delivered"),
        Some("return_requested"),
        "Customer requested a return",
    )
    .await?;
    tx.commit().await?;
    notify_best_effort(
        &state,
        order.1,
        "return_requested",
        "Return requested",
        &format!("A return was requested for order #{order_id}."),
        Some("/#/seller"),
    )
    .await;
    Ok((StatusCode::CREATED, Json(json!({ "id": return_id, "status": "requested" }))))
}

fn return_json_sql(where_clause: &str) -> String {
    format!(
        "SELECT COALESCE(jsonb_agg(item ORDER BY created_at DESC), '[]'::jsonb)
         FROM (
            SELECT jsonb_build_object(
                'id', r.id, 'order_id', r.order_id, 'customer_id', r.customer_id,
                'customer_name', u.full_name, 'shop_id', r.shop_id, 'shop_name', s.name,
                'reason', r.reason, 'description', r.description, 'image_urls', r.image_urls,
                'status', r.status, 'seller_decision_note', r.seller_decision_note,
                'inspection_note', r.inspection_note,
                'refund_amount_paisa', r.refund_amount_paisa,
                'created_at', r.created_at,
                'items', COALESCE((
                    SELECT jsonb_agg(jsonb_build_object(
                        'order_item_id', ri.order_item_id, 'quantity', ri.quantity,
                        'product_name', oi.product_name,
                        'unit_price_paisa', oi.unit_price_paisa) ORDER BY ri.id)
                    FROM return_items ri
                    JOIN order_items oi ON oi.id = ri.order_item_id
                    WHERE ri.return_id = r.id), '[]'::jsonb)
            ) AS item, r.created_at
            FROM returns r
            JOIN users u ON u.id = r.customer_id
            JOIN shops s ON s.id = r.shop_id
            WHERE {where_clause}
            ORDER BY r.created_at DESC LIMIT 100
         ) x"
    )
}

async fn list_customer_returns(State(state): State<AppState>, headers: HeaderMap) -> ApiResult<Json<Value>> {
    let user = authenticate(&state, &headers).await?;
    let data = sqlx::query_scalar::<_, Value>(&return_json_sql("r.customer_id = $1"))
        .bind(user.id)
        .fetch_one(&state.pool)
        .await?;
    Ok(Json(json!({ "data": data })))
}

async fn list_seller_returns(State(state): State<AppState>, headers: HeaderMap) -> ApiResult<Json<Value>> {
    let user = authenticate(&state, &headers).await?;
    let shop = seller_shop(&state, &user).await?;
    let data = sqlx::query_scalar::<_, Value>(&return_json_sql("r.shop_id = $1"))
        .bind(shop.id)
        .fetch_one(&state.pool)
        .await?;
    Ok(Json(json!({ "data": data })))
}

#[derive(Deserialize)]
struct ReturnDecisionInput {
    action: String,
    note: Option<String>,
    refund_amount_paisa: Option<i64>,
}

async fn return_decision(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(return_id): Path<i64>,
    Json(input): Json<ReturnDecisionInput>,
) -> ApiResult<Json<Value>> {
    let user = authenticate(&state, &headers).await?;
    let row = sqlx::query_as::<_, (i64, i64, i64, i64, String, i64, String, String)>(
        "SELECT r.order_id, r.customer_id, r.shop_id, s.owner_id, r.status,
                o.total_paisa, o.payment_method, o.payment_status
         FROM returns r
         JOIN shops s ON s.id = r.shop_id
         JOIN orders o ON o.id = r.order_id
         WHERE r.id = $1",
    )
    .bind(return_id)
    .fetch_optional(&state.pool)
    .await?
    .ok_or(ApiError::NotFound)?;
    let (order_id, customer_id, _shop_id, owner_id, status, order_total, payment_method, payment_status) = row;
    if user.id != owner_id && user.role != "admin" {
        return Err(ApiError::NotFound);
    }
    let note = clean_optional(input.note, 1000)?;
    let mut refund_id: Option<i64> = None;

    match input.action.as_str() {
        "approve" => {
            if status != "requested" {
                return Err(ApiError::Conflict(format!("Return is {status}")));
            }
            sqlx::query(
                "UPDATE returns SET status = 'approved', seller_decision_note = $1, decided_at = now()
                 WHERE id = $2",
            )
            .bind(&note)
            .bind(return_id)
            .execute(&state.pool)
            .await?;
        }
        "reject" => {
            if status != "requested" {
                return Err(ApiError::Conflict(format!("Return is {status}")));
            }
            let mut tx = state.pool.begin().await?;
            sqlx::query(
                "UPDATE returns SET status = 'rejected', seller_decision_note = $1, decided_at = now()
                 WHERE id = $2",
            )
            .bind(&note)
            .bind(return_id)
            .execute(&mut *tx)
            .await?;
            sqlx::query(
                "UPDATE orders SET status = 'delivered'
                 WHERE id = $1 AND status = 'return_requested'",
            )
            .bind(order_id)
            .execute(&mut *tx)
            .await?;
            tx.commit().await?;
        }
        "received" => {
            if status != "approved" {
                return Err(ApiError::Conflict("Return must be approved before receiving".to_string()));
            }
            sqlx::query(
                "UPDATE returns SET status = 'received', received_at = now() WHERE id = $1",
            )
            .bind(return_id)
            .execute(&state.pool)
            .await?;
        }
        "inspect" => {
            if !matches!(status.as_str(), "received" | "approved") {
                return Err(ApiError::Conflict(format!("Return is {status}")));
            }
            let suggested = sqlx::query_scalar::<_, i64>(
                "SELECT COALESCE(SUM(oi.unit_price_paisa * ri.quantity), 0)::bigint
                 FROM return_items ri JOIN order_items oi ON oi.id = ri.order_item_id
                 WHERE ri.return_id = $1",
            )
            .bind(return_id)
            .fetch_one(&state.pool)
            .await?;
            let amount = input.refund_amount_paisa.unwrap_or(suggested).clamp(0, order_total);
            let mut tx = state.pool.begin().await?;
            sqlx::query(
                "UPDATE returns SET status = 'refund_pending', inspection_note = $1,
                    refund_amount_paisa = $2
                 WHERE id = $3",
            )
            .bind(&note)
            .bind(amount)
            .bind(return_id)
            .execute(&mut *tx)
            .await?;
            // Restock inspected items.
            let items = sqlx::query_as::<_, (i64, Option<i64>, i32)>(
                "SELECT oi.product_id, oi.variant_id, ri.quantity
                 FROM return_items ri JOIN order_items oi ON oi.id = ri.order_item_id
                 WHERE ri.return_id = $1",
            )
            .bind(return_id)
            .fetch_all(&mut *tx)
            .await?;
            for (product_id, variant_id, quantity) in items {
                if let Some(variant_id) = variant_id {
                    sqlx::query("UPDATE product_variants SET stock = stock + $1 WHERE id = $2")
                        .bind(quantity)
                        .bind(variant_id)
                        .execute(&mut *tx)
                        .await?;
                } else {
                    sqlx::query("UPDATE products SET stock = stock + $1 WHERE id = $2")
                        .bind(quantity)
                        .bind(product_id)
                        .execute(&mut *tx)
                        .await?;
                }
            }
            if amount > 0 && payment_status == "paid" {
                let checkout_id = sqlx::query_scalar::<_, i64>(
                    "SELECT checkout_id FROM orders WHERE id = $1",
                )
                .bind(order_id)
                .fetch_one(&mut *tx)
                .await?;
                refund_id = Some(
                    sqlx::query_scalar::<_, i64>(
                        "INSERT INTO refunds
                            (order_id, checkout_id, return_id, amount_paisa, method, status, reason, requested_by)
                         VALUES ($1, $2, $3, $4, $5, 'requested', 'Return inspected', $6)
                         RETURNING id",
                    )
                    .bind(order_id)
                    .bind(checkout_id)
                    .bind(return_id)
                    .bind(amount)
                    .bind(&payment_method)
                    .bind(user.id)
                    .fetch_one(&mut *tx)
                    .await?,
                );
                sqlx::query("UPDATE orders SET payment_status = 'refund_pending' WHERE id = $1")
                    .bind(order_id)
                    .execute(&mut *tx)
                    .await?;
            } else {
                sqlx::query("UPDATE returns SET status = 'closed' WHERE id = $1")
                    .bind(return_id)
                    .execute(&mut *tx)
                    .await?;
                sqlx::query("UPDATE orders SET status = 'returned' WHERE id = $1")
                    .bind(order_id)
                    .execute(&mut *tx)
                    .await?;
            }
            tx.commit().await?;
            if refund_id.is_some() {
                notify_admins_best_effort(
                    &state,
                    "refund_requested",
                    "Return refund needs approval",
                    &format!("Return #{return_id} was inspected and needs a refund."),
                    Some("/#/admin"),
                )
                .await;
            }
        }
        _ => return Err(bad("Unknown return action")),
    }

    notify_best_effort(
        &state,
        customer_id,
        "return_updated",
        "Return updated",
        &format!("Your return for order #{order_id} was updated: {}.", input.action),
        Some("/#/orders"),
    )
    .await;
    Ok(Json(json!({ "ok": true, "action": input.action, "refund_id": refund_id })))
}

#[derive(Deserialize)]
struct DisputeInput {
    order_id: i64,
    return_id: Option<i64>,
    #[serde(rename = "type")]
    dispute_type: String,
    description: String,
}

async fn create_dispute(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(input): Json<DisputeInput>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    let user = authenticate(&state, &headers).await?;
    if !matches!(
        input.dispute_type.as_str(),
        "not_received" | "damaged" | "wrong_item" | "refund_not_received" | "seller_unresponsive" | "other"
    ) {
        return Err(bad("Choose a valid dispute type"));
    }
    let description = clean_required(Some(input.description), 4000, "Description")?;
    let order = sqlx::query_as::<_, (i64, i64)>(
        "SELECT o.shop_id, s.owner_id FROM orders o
         JOIN shops s ON s.id = o.shop_id
         WHERE o.id = $1 AND o.customer_id = $2",
    )
    .bind(input.order_id)
    .bind(user.id)
    .fetch_optional(&state.pool)
    .await?
    .ok_or(ApiError::NotFound)?;
    let dispute_id = sqlx::query_scalar::<_, i64>(
        "INSERT INTO disputes (order_id, return_id, customer_id, shop_id, type, description)
         VALUES ($1, $2, $3, $4, $5, $6) RETURNING id",
    )
    .bind(input.order_id)
    .bind(input.return_id)
    .bind(user.id)
    .bind(order.0)
    .bind(&input.dispute_type)
    .bind(&description)
    .fetch_one(&state.pool)
    .await?;
    sqlx::query(
        "INSERT INTO dispute_messages (dispute_id, sender_id, sender_role, message)
         VALUES ($1, $2, 'customer', $3)",
    )
    .bind(dispute_id)
    .bind(user.id)
    .bind(&description)
    .execute(&state.pool)
    .await?;
    notify_best_effort(
        &state,
        order.1,
        "dispute_opened",
        "Dispute opened",
        &format!("A dispute was opened for order #{}.", input.order_id),
        Some("/#/seller"),
    )
    .await;
    notify_admins_best_effort(
        &state,
        "dispute_opened",
        "New dispute",
        &format!("Dispute #{dispute_id} needs attention."),
        Some("/#/admin"),
    )
    .await;
    Ok((StatusCode::CREATED, Json(json!({ "id": dispute_id, "status": "open" }))))
}

fn dispute_json_sql(where_clause: &str) -> String {
    format!(
        "SELECT COALESCE(jsonb_agg(item ORDER BY created_at DESC), '[]'::jsonb)
         FROM (
            SELECT jsonb_build_object(
                'id', d.id, 'order_id', d.order_id, 'return_id', d.return_id,
                'customer_id', d.customer_id, 'customer_name', u.full_name,
                'shop_id', d.shop_id, 'shop_name', s.name, 'type', d.type,
                'description', d.description, 'status', d.status,
                'resolution_note', d.resolution_note, 'created_at', d.created_at,
                'messages', COALESCE((
                    SELECT jsonb_agg(jsonb_build_object(
                        'id', m.id, 'sender_id', m.sender_id, 'sender_role', m.sender_role,
                        'sender_name', su.full_name, 'message', m.message,
                        'created_at', m.created_at) ORDER BY m.created_at)
                    FROM dispute_messages m JOIN users su ON su.id = m.sender_id
                    WHERE m.dispute_id = d.id), '[]'::jsonb)
            ) AS item, d.created_at
            FROM disputes d
            JOIN users u ON u.id = d.customer_id
            JOIN shops s ON s.id = d.shop_id
            WHERE {where_clause}
            ORDER BY d.created_at DESC LIMIT 100
         ) x"
    )
}

async fn list_customer_disputes(State(state): State<AppState>, headers: HeaderMap) -> ApiResult<Json<Value>> {
    let user = authenticate(&state, &headers).await?;
    let data = sqlx::query_scalar::<_, Value>(&dispute_json_sql("d.customer_id = $1"))
        .bind(user.id)
        .fetch_one(&state.pool)
        .await?;
    Ok(Json(json!({ "data": data })))
}

async fn list_seller_disputes(State(state): State<AppState>, headers: HeaderMap) -> ApiResult<Json<Value>> {
    let user = authenticate(&state, &headers).await?;
    let shop = seller_shop(&state, &user).await?;
    let data = sqlx::query_scalar::<_, Value>(&dispute_json_sql("d.shop_id = $1"))
        .bind(shop.id)
        .fetch_one(&state.pool)
        .await?;
    Ok(Json(json!({ "data": data })))
}

#[derive(Deserialize)]
struct DisputeMessageInput {
    message: String,
}

async fn dispute_message(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(dispute_id): Path<i64>,
    Json(input): Json<DisputeMessageInput>,
) -> ApiResult<Json<Value>> {
    let user = authenticate(&state, &headers).await?;
    let message = clean_required(Some(input.message), 4000, "Message")?;
    let row = sqlx::query_as::<_, (i64, i64, String)>(
        "SELECT d.customer_id, s.owner_id, d.status
         FROM disputes d JOIN shops s ON s.id = d.shop_id WHERE d.id = $1",
    )
    .bind(dispute_id)
    .fetch_optional(&state.pool)
    .await?
    .ok_or(ApiError::NotFound)?;
    let sender_role = if user.id == row.0 {
        "customer"
    } else if user.id == row.1 {
        "seller"
    } else if matches!(user.role.as_str(), "admin" | "support" | "moderator") {
        "admin"
    } else {
        return Err(ApiError::NotFound);
    };
    if matches!(row.2.as_str(), "resolved_refund" | "resolved_no_refund" | "closed") && sender_role != "admin" {
        return Err(ApiError::Conflict("This dispute is closed".to_string()));
    }
    sqlx::query(
        "INSERT INTO dispute_messages (dispute_id, sender_id, sender_role, message)
         VALUES ($1, $2, $3, $4)",
    )
    .bind(dispute_id)
    .bind(user.id)
    .bind(sender_role)
    .bind(&message)
    .execute(&state.pool)
    .await?;
    if sender_role == "seller" {
        sqlx::query(
            "UPDATE disputes SET status = 'seller_responded'
             WHERE id = $1 AND status = 'open'",
        )
        .bind(dispute_id)
        .execute(&state.pool)
        .await?;
        notify_best_effort(
            &state,
            row.0,
            "dispute_reply",
            "Seller replied to your dispute",
            &format!("Dispute #{dispute_id} has a new reply."),
            Some("/#/orders"),
        )
        .await;
    } else if sender_role == "customer" {
        notify_best_effort(
            &state,
            row.1,
            "dispute_reply",
            "Customer replied to a dispute",
            &format!("Dispute #{dispute_id} has a new reply."),
            Some("/#/seller"),
        )
        .await;
    }
    Ok(Json(json!({ "ok": true })))
}

// ---------------------------------------------------------------------------
// Seller centre
// ---------------------------------------------------------------------------

async fn seller_dashboard(State(state): State<AppState>, headers: HeaderMap) -> ApiResult<Json<Value>> {
    let user = authenticate(&state, &headers).await?;
    let shop = seller_shop(&state, &user).await?;
    let data = sqlx::query_scalar::<_, Value>(
        "SELECT jsonb_build_object(
            'shop', (SELECT to_jsonb(s) FROM shops s WHERE s.id = $1),
            'profile', (SELECT to_jsonb(sp) FROM seller_profiles sp WHERE sp.shop_id = $1),
            'payout_account', (SELECT to_jsonb(pa) FROM payout_accounts pa
                               WHERE pa.shop_id = $1 AND pa.is_primary LIMIT 1),
            'balance', COALESCE((SELECT to_jsonb(b) FROM seller_balances b WHERE b.shop_id = $1),
                                jsonb_build_object('pending_paisa', 0, 'available_paisa', 0,
                                                   'settled_unpaid_paisa', 0, 'paid_out_paisa', 0)),
            'sales_today_paisa', COALESCE((SELECT SUM(total_paisa) FROM orders
                WHERE shop_id = $1 AND payment_status = 'paid'
                  AND created_at >= date_trunc('day', now())), 0),
            'sales_week_paisa', COALESCE((SELECT SUM(total_paisa) FROM orders
                WHERE shop_id = $1 AND payment_status = 'paid'
                  AND created_at >= now() - interval '7 days'), 0),
            'sales_month_paisa', COALESCE((SELECT SUM(total_paisa) FROM orders
                WHERE shop_id = $1 AND payment_status = 'paid'
                  AND created_at >= now() - interval '30 days'), 0),
            'orders_by_status', COALESCE((SELECT jsonb_object_agg(status, n) FROM (
                SELECT status, COUNT(*) AS n FROM orders WHERE shop_id = $1 GROUP BY status) x),
                '{}'::jsonb),
            'products_total', (SELECT COUNT(*) FROM products WHERE shop_id = $1 AND status <> 'archived'),
            'products_pending_moderation', (SELECT COUNT(*) FROM products
                WHERE shop_id = $1 AND moderation_status = 'pending'),
            'low_stock', COALESCE((SELECT jsonb_agg(jsonb_build_object(
                    'id', id, 'name', name, 'stock', stock) ORDER BY stock)
                FROM products WHERE shop_id = $1 AND status = 'active'
                  AND stock <= low_stock_threshold), '[]'::jsonb),
            'open_returns', (SELECT COUNT(*) FROM returns WHERE shop_id = $1
                AND status IN ('requested', 'approved', 'received', 'inspected', 'refund_pending')),
            'open_disputes', (SELECT COUNT(*) FROM disputes WHERE shop_id = $1
                AND status IN ('open', 'seller_responded', 'under_review')),
            'rating_average', COALESCE((SELECT ROUND(AVG(rating)::numeric, 2) FROM reviews
                WHERE shop_id = $1 AND status = 'approved'), 0),
            'rating_count', (SELECT COUNT(*) FROM reviews WHERE shop_id = $1 AND status = 'approved')
         )",
    )
    .bind(shop.id)
    .fetch_one(&state.pool)
    .await?;
    Ok(Json(data))
}

async fn seller_onboarding(State(state): State<AppState>, headers: HeaderMap) -> ApiResult<Json<Value>> {
    let user = authenticate(&state, &headers).await?;
    let shop = seller_shop(&state, &user).await?;
    let data = sqlx::query_scalar::<_, Value>(
        "SELECT jsonb_build_object(
            'shop', (SELECT to_jsonb(s) FROM shops s WHERE s.id = $1),
            'profile', (SELECT to_jsonb(sp) FROM seller_profiles sp WHERE sp.shop_id = $1),
            'payout_account', (SELECT to_jsonb(pa) FROM payout_accounts pa
                               WHERE pa.shop_id = $1 AND pa.is_primary LIMIT 1)
         )",
    )
    .bind(shop.id)
    .fetch_one(&state.pool)
    .await?;
    Ok(Json(data))
}

#[derive(Deserialize)]
struct OnboardingInput {
    legal_name: Option<String>,
    pan_vat_number: Option<String>,
    citizenship_front_url: Option<String>,
    citizenship_back_url: Option<String>,
    business_registration_url: Option<String>,
    payout_method: Option<String>,
    payout_account_name: Option<String>,
    payout_account_number: Option<String>,
    payout_bank_name: Option<String>,
    logo_url: Option<String>,
    banner_url: Option<String>,
    return_policy: Option<String>,
    shipping_policy: Option<String>,
}

async fn update_seller_onboarding(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(input): Json<OnboardingInput>,
) -> ApiResult<Json<Value>> {
    let user = authenticate(&state, &headers).await?;
    let shop = seller_shop(&state, &user).await?;
    // Admins are told about documents and payout details, not about a new logo or policy text.
    let needs_review = [&input.legal_name, &input.pan_vat_number, &input.citizenship_front_url,
        &input.citizenship_back_url, &input.business_registration_url, &input.payout_account_number]
        .iter()
        .any(|field| field.is_some());
    let mut tx = state.pool.begin().await?;
    sqlx::query(
        "INSERT INTO seller_profiles
            (user_id, shop_id, legal_name, pan_vat_number, citizenship_front_url,
             citizenship_back_url, business_registration_url)
         VALUES ($1, $2, $3, $4, $5, $6, $7)
         ON CONFLICT (user_id) DO UPDATE SET
            shop_id = EXCLUDED.shop_id,
            legal_name = COALESCE(EXCLUDED.legal_name, seller_profiles.legal_name),
            pan_vat_number = COALESCE(EXCLUDED.pan_vat_number, seller_profiles.pan_vat_number),
            citizenship_front_url = COALESCE(EXCLUDED.citizenship_front_url, seller_profiles.citizenship_front_url),
            citizenship_back_url = COALESCE(EXCLUDED.citizenship_back_url, seller_profiles.citizenship_back_url),
            business_registration_url = COALESCE(EXCLUDED.business_registration_url, seller_profiles.business_registration_url)",
    )
    .bind(user.id)
    .bind(shop.id)
    .bind(clean_optional(input.legal_name, 160)?)
    .bind(clean_optional(input.pan_vat_number, 40)?)
    .bind(clean_optional(input.citizenship_front_url, 1000)?)
    .bind(clean_optional(input.citizenship_back_url, 1000)?)
    .bind(clean_optional(input.business_registration_url, 1000)?)
    .execute(&mut *tx)
    .await?;
    if input.payout_account_number.as_deref().map(str::trim).filter(|v| !v.is_empty()).is_some() {
        let method = clean_optional(input.payout_method, 30)?.unwrap_or_else(|| "bank".to_string());
        if !matches!(method.as_str(), "bank" | "esewa" | "khalti") {
            return Err(bad("Payout method must be bank, eSewa, or Khalti"));
        }
        sqlx::query("UPDATE payout_accounts SET is_primary = false WHERE shop_id = $1")
            .bind(shop.id)
            .execute(&mut *tx)
            .await?;
        sqlx::query(
            "INSERT INTO payout_accounts
                (shop_id, method, account_name, account_number, bank_name, is_primary, verification_status)
             VALUES ($1, $2, $3, $4, $5, true, 'pending')",
        )
        .bind(shop.id)
        .bind(method)
        .bind(clean_optional(input.payout_account_name, 160)?)
        .bind(clean_optional(input.payout_account_number, 80)?)
        .bind(clean_optional(input.payout_bank_name, 120)?)
        .execute(&mut *tx)
        .await?;
    }
    sqlx::query(
        "UPDATE shops SET
            logo_url = COALESCE($1, logo_url),
            banner_url = COALESCE($2, banner_url),
            return_policy = COALESCE($3, return_policy),
            shipping_policy = COALESCE($4, shipping_policy)
         WHERE id = $5",
    )
    .bind(clean_optional(input.logo_url, 1000)?)
    .bind(clean_optional(input.banner_url, 1000)?)
    .bind(clean_optional(input.return_policy, 4000)?)
    .bind(clean_optional(input.shipping_policy, 4000)?)
    .bind(shop.id)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    if needs_review {
        notify_admins_best_effort(
            &state,
            "seller_onboarding",
            "Seller documents updated",
            &format!("{} updated onboarding details.", shop.name),
            Some("/#/admin"),
        )
        .await;
    }
    seller_onboarding(State(state), headers).await
}

#[derive(Deserialize)]
struct VacationInput {
    vacation_mode: bool,
    vacation_message: Option<String>,
}

async fn seller_vacation(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(input): Json<VacationInput>,
) -> ApiResult<Json<Value>> {
    let user = authenticate(&state, &headers).await?;
    let shop = seller_shop(&state, &user).await?;
    sqlx::query("UPDATE shops SET vacation_mode = $1, vacation_message = $2 WHERE id = $3")
        .bind(input.vacation_mode)
        .bind(clean_optional(input.vacation_message, 300)?)
        .bind(shop.id)
        .execute(&state.pool)
        .await?;
    Ok(Json(json!({ "ok": true, "vacation_mode": input.vacation_mode })))
}

async fn seller_product_detail(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(product_id): Path<i64>,
) -> ApiResult<Json<Value>> {
    let user = authenticate(&state, &headers).await?;
    let shop = seller_shop(&state, &user).await?;
    let sql = format!(
        "SELECT {product}
         FROM products p
         JOIN shops s ON s.id = p.shop_id
         JOIN categories c ON c.id = p.category_id
         WHERE p.id = $1 AND p.shop_id = $2",
        product = product_json_expr()
    );
    let product = sqlx::query_scalar::<_, Option<Value>>(&sql)
        .bind(product_id)
        .bind(shop.id)
        .fetch_one(&state.pool)
        .await?
        .ok_or(ApiError::NotFound)?;
    Ok(Json(product))
}

#[derive(Deserialize)]
struct ProductImageInput {
    url: String,
    alt_text: Option<String>,
    is_primary: Option<bool>,
}

#[derive(Deserialize)]
struct ProductImagesInput {
    images: Vec<ProductImageInput>,
}

async fn replace_product_images(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(product_id): Path<i64>,
    Json(input): Json<ProductImagesInput>,
) -> ApiResult<Json<Value>> {
    let user = authenticate(&state, &headers).await?;
    let shop = seller_shop(&state, &user).await?;
    if input.images.len() > 12 {
        return Err(bad("A product can have at most 12 images"));
    }
    let mut tx = state.pool.begin().await?;
    let exists = sqlx::query_scalar::<_, Option<i64>>(
        "SELECT id FROM products WHERE id = $1 AND shop_id = $2 FOR UPDATE",
    )
    .bind(product_id)
    .bind(shop.id)
    .fetch_one(&mut *tx)
    .await?;
    if exists.is_none() {
        return Err(ApiError::NotFound);
    }
    sqlx::query("DELETE FROM product_images WHERE product_id = $1")
        .bind(product_id)
        .execute(&mut *tx)
        .await?;
    let mut primary_url: Option<String> = None;
    for (index, image) in input.images.iter().enumerate() {
        let url = image.url.trim().to_string();
        if !(url.starts_with("https://") || url.starts_with("http://") || url.starts_with("/api/uploads/")) {
            return Err(bad("Image URL must be an uploaded file or http(s) URL"));
        }
        let is_primary = image.is_primary.unwrap_or(index == 0);
        if is_primary && primary_url.is_none() {
            primary_url = Some(url.clone());
        }
        sqlx::query(
            "INSERT INTO product_images (product_id, url, alt_text, sort_order, is_primary)
             VALUES ($1, $2, $3, $4, $5)",
        )
        .bind(product_id)
        .bind(&url)
        .bind(clean_optional(image.alt_text.clone(), 200)?)
        .bind(i32::try_from(index).unwrap_or(0))
        .bind(is_primary && primary_url.as_deref() == Some(url.as_str()))
        .execute(&mut *tx)
        .await?;
    }
    if primary_url.is_none() {
        primary_url = input.images.first().map(|i| i.url.trim().to_string());
    }
    sqlx::query("UPDATE products SET image_url = $1 WHERE id = $2")
        .bind(&primary_url)
        .bind(product_id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
struct VariantInput {
    id: Option<i64>,
    name: String,
    sku: Option<String>,
    price_paisa: Option<i64>,
    stock: i32,
    image_url: Option<String>,
    attributes: Option<Value>,
    is_active: Option<bool>,
}

#[derive(Deserialize)]
struct VariantsInput {
    variants: Vec<VariantInput>,
}

async fn replace_product_variants(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(product_id): Path<i64>,
    Json(input): Json<VariantsInput>,
) -> ApiResult<Json<Value>> {
    let user = authenticate(&state, &headers).await?;
    let shop = seller_shop(&state, &user).await?;
    if input.variants.len() > 50 {
        return Err(bad("A product can have at most 50 variants"));
    }
    let mut tx = state.pool.begin().await?;
    let exists = sqlx::query_scalar::<_, Option<i64>>(
        "SELECT id FROM products WHERE id = $1 AND shop_id = $2 FOR UPDATE",
    )
    .bind(product_id)
    .bind(shop.id)
    .fetch_one(&mut *tx)
    .await?;
    if exists.is_none() {
        return Err(ApiError::NotFound);
    }
    let mut keep_ids: Vec<i64> = Vec::new();
    for variant in &input.variants {
        let name = variant.name.trim().to_string();
        if name.is_empty() || name.chars().count() > 120 {
            return Err(bad("Variant name is required"));
        }
        if variant.stock < 0 || variant.price_paisa.map(|p| p < 0).unwrap_or(false) {
            return Err(bad("Variant price and stock cannot be negative"));
        }
        let old_stock = if let Some(id) = variant.id {
            sqlx::query_scalar::<_, Option<i32>>(
                "SELECT stock FROM product_variants WHERE id = $1 AND product_id = $2",
            )
            .bind(id)
            .bind(product_id)
            .fetch_one(&mut *tx)
            .await?
        } else {
            None
        };
        let variant_id = if let Some(id) = variant.id.filter(|_| old_stock.is_some()) {
            sqlx::query(
                "UPDATE product_variants SET name = $1, sku = $2, price_paisa = $3,
                    stock = $4, image_url = $5, attributes = $6, is_active = $7
                 WHERE id = $8 AND product_id = $9",
            )
            .bind(&name)
            .bind(clean_optional(variant.sku.clone(), 80)?)
            .bind(variant.price_paisa)
            .bind(variant.stock)
            .bind(clean_optional(variant.image_url.clone(), 1000)?)
            .bind(variant.attributes.clone().unwrap_or_else(|| json!({})))
            .bind(variant.is_active.unwrap_or(true))
            .bind(id)
            .bind(product_id)
            .execute(&mut *tx)
            .await?;
            id
        } else {
            sqlx::query_scalar::<_, i64>(
                "INSERT INTO product_variants
                    (product_id, name, sku, price_paisa, stock, image_url, attributes, is_active)
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $8) RETURNING id",
            )
            .bind(product_id)
            .bind(&name)
            .bind(clean_optional(variant.sku.clone(), 80)?)
            .bind(variant.price_paisa)
            .bind(variant.stock)
            .bind(clean_optional(variant.image_url.clone(), 1000)?)
            .bind(variant.attributes.clone().unwrap_or_else(|| json!({})))
            .bind(variant.is_active.unwrap_or(true))
            .fetch_one(&mut *tx)
            .await?
        };
        keep_ids.push(variant_id);
        let delta = variant.stock - old_stock.unwrap_or(0);
        if delta != 0 {
            sqlx::query(
                "INSERT INTO inventory_movements
                    (shop_id, product_id, variant_id, delta, reason, reference_type, created_by)
                 VALUES ($1, $2, $3, $4, 'variant_adjustment', 'product', $5)",
            )
            .bind(shop.id)
            .bind(product_id)
            .bind(variant_id)
            .bind(delta)
            .bind(user.id)
            .execute(&mut *tx)
            .await?;
        }
    }
    sqlx::query(
        "UPDATE product_variants SET is_active = false
         WHERE product_id = $1 AND NOT (id = ANY($2))",
    )
    .bind(product_id)
    .bind(&keep_ids)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(Json(json!({ "ok": true, "variant_ids": keep_ids })))
}

#[derive(Deserialize)]
struct InventoryAdjustInput {
    product_id: i64,
    variant_id: Option<i64>,
    delta: Option<i32>,
    set_stock: Option<i32>,
    reason: Option<String>,
}

async fn seller_inventory_adjust(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(input): Json<InventoryAdjustInput>,
) -> ApiResult<Json<Value>> {
    let user = authenticate(&state, &headers).await?;
    let shop = seller_shop(&state, &user).await?;
    let mut tx = state.pool.begin().await?;
    let current = if let Some(variant_id) = input.variant_id {
        sqlx::query_scalar::<_, Option<i32>>(
            "SELECT v.stock FROM product_variants v
             JOIN products p ON p.id = v.product_id
             WHERE v.id = $1 AND p.id = $2 AND p.shop_id = $3 FOR UPDATE OF v",
        )
        .bind(variant_id)
        .bind(input.product_id)
        .bind(shop.id)
        .fetch_one(&mut *tx)
        .await?
    } else {
        sqlx::query_scalar::<_, Option<i32>>(
            "SELECT stock FROM products WHERE id = $1 AND shop_id = $2 FOR UPDATE",
        )
        .bind(input.product_id)
        .bind(shop.id)
        .fetch_one(&mut *tx)
        .await?
    }
    .ok_or(ApiError::NotFound)?;
    let next = match (input.set_stock, input.delta) {
        (Some(set), _) => set,
        (None, Some(delta)) => current + delta,
        _ => return Err(bad("Provide delta or set_stock")),
    };
    if next < 0 {
        return Err(bad("Stock cannot go below zero"));
    }
    if let Some(variant_id) = input.variant_id {
        sqlx::query("UPDATE product_variants SET stock = $1 WHERE id = $2")
            .bind(next)
            .bind(variant_id)
            .execute(&mut *tx)
            .await?;
    } else {
        sqlx::query("UPDATE products SET stock = $1 WHERE id = $2")
            .bind(next)
            .bind(input.product_id)
            .execute(&mut *tx)
            .await?;
    }
    sqlx::query(
        "INSERT INTO inventory_movements
            (shop_id, product_id, variant_id, delta, reason, reference_type, created_by)
         VALUES ($1, $2, $3, $4, $5, 'manual', $6)",
    )
    .bind(shop.id)
    .bind(input.product_id)
    .bind(input.variant_id)
    .bind(next - current)
    .bind(clean_optional(input.reason, 120)?.unwrap_or_else(|| "manual_adjustment".to_string()))
    .bind(user.id)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(Json(json!({ "ok": true, "stock": next })))
}

async fn seller_inventory_movements(State(state): State<AppState>, headers: HeaderMap) -> ApiResult<Json<Value>> {
    let user = authenticate(&state, &headers).await?;
    let shop = seller_shop(&state, &user).await?;
    let data = sqlx::query_scalar::<_, Value>(
        "SELECT COALESCE(jsonb_agg(item ORDER BY created_at DESC), '[]'::jsonb)
         FROM (
            SELECT jsonb_build_object(
                'id', m.id, 'product_id', m.product_id, 'product_name', p.name,
                'variant_id', m.variant_id, 'delta', m.delta, 'reason', m.reason,
                'reference_type', m.reference_type, 'reference_id', m.reference_id,
                'created_at', m.created_at) AS item, m.created_at
            FROM inventory_movements m
            JOIN products p ON p.id = m.product_id
            WHERE m.shop_id = $1 ORDER BY m.created_at DESC LIMIT 100
         ) x",
    )
    .bind(shop.id)
    .fetch_one(&state.pool)
    .await?;
    Ok(Json(json!({ "data": data })))
}

#[derive(Deserialize)]
struct CouponInput {
    code: String,
    discount_type: String,
    discount_value: i64,
    max_discount_paisa: Option<i64>,
    min_spend_paisa: Option<i64>,
    starts_at: Option<DateTime<Utc>>,
    ends_at: Option<DateTime<Utc>>,
    usage_limit: Option<i32>,
    per_user_limit: Option<i32>,
    is_active: Option<bool>,
}

fn validate_coupon(input: &CouponInput) -> ApiResult<String> {
    let code = input.code.trim().to_uppercase();
    if code.len() < 3 || code.len() > 40 || !code.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
        return Err(bad("Coupon code must be 3 to 40 letters, numbers, dashes, or underscores"));
    }
    if !matches!(input.discount_type.as_str(), "percent" | "fixed") {
        return Err(bad("Discount type must be percent or fixed"));
    }
    if input.discount_value <= 0
        || (input.discount_type == "percent" && input.discount_value > 90)
    {
        return Err(bad("Discount value is invalid"));
    }
    Ok(code)
}

async fn list_seller_coupons(State(state): State<AppState>, headers: HeaderMap) -> ApiResult<Json<Value>> {
    let user = authenticate(&state, &headers).await?;
    let shop = seller_shop(&state, &user).await?;
    let data = sqlx::query_scalar::<_, Value>(
        "SELECT COALESCE(jsonb_agg(to_jsonb(c) ORDER BY c.created_at DESC), '[]'::jsonb)
         FROM coupons c WHERE c.shop_id = $1 AND c.scope = 'shop'",
    )
    .bind(shop.id)
    .fetch_one(&state.pool)
    .await?;
    Ok(Json(json!({ "data": data })))
}

async fn create_seller_coupon(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(input): Json<CouponInput>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    let user = authenticate(&state, &headers).await?;
    let shop = seller_shop(&state, &user).await?;
    let code = validate_coupon(&input)?;
    let coupon = sqlx::query_scalar::<_, Value>(
        "INSERT INTO coupons
            (code, scope, shop_id, discount_type, discount_value, max_discount_paisa,
             min_spend_paisa, starts_at, ends_at, usage_limit, per_user_limit, is_active, created_by)
         VALUES ($1, 'shop', $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12)
         RETURNING to_jsonb(coupons.*)",
    )
    .bind(code)
    .bind(shop.id)
    .bind(&input.discount_type)
    .bind(input.discount_value)
    .bind(input.max_discount_paisa)
    .bind(input.min_spend_paisa.unwrap_or(0).max(0))
    .bind(input.starts_at)
    .bind(input.ends_at)
    .bind(input.usage_limit)
    .bind(input.per_user_limit.unwrap_or(1).max(1))
    .bind(input.is_active.unwrap_or(true))
    .bind(user.id)
    .fetch_one(&state.pool)
    .await?;
    Ok((StatusCode::CREATED, Json(coupon)))
}

async fn update_seller_coupon(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<i64>,
    Json(input): Json<CouponInput>,
) -> ApiResult<Json<Value>> {
    let user = authenticate(&state, &headers).await?;
    let shop = seller_shop(&state, &user).await?;
    let code = validate_coupon(&input)?;
    let coupon = sqlx::query_scalar::<_, Option<Value>>(
        "UPDATE coupons SET code = $1, discount_type = $2, discount_value = $3,
            max_discount_paisa = $4, min_spend_paisa = $5, starts_at = $6, ends_at = $7,
            usage_limit = $8, per_user_limit = $9, is_active = $10
         WHERE id = $11 AND shop_id = $12 AND scope = 'shop'
         RETURNING to_jsonb(coupons.*)",
    )
    .bind(code)
    .bind(&input.discount_type)
    .bind(input.discount_value)
    .bind(input.max_discount_paisa)
    .bind(input.min_spend_paisa.unwrap_or(0).max(0))
    .bind(input.starts_at)
    .bind(input.ends_at)
    .bind(input.usage_limit)
    .bind(input.per_user_limit.unwrap_or(1).max(1))
    .bind(input.is_active.unwrap_or(true))
    .bind(id)
    .bind(shop.id)
    .fetch_one(&state.pool)
    .await?
    .ok_or(ApiError::NotFound)?;
    Ok(Json(coupon))
}

async fn delete_seller_coupon(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<i64>,
) -> ApiResult<Json<Value>> {
    let user = authenticate(&state, &headers).await?;
    let shop = seller_shop(&state, &user).await?;
    sqlx::query("UPDATE coupons SET is_active = false WHERE id = $1 AND shop_id = $2")
        .bind(id)
        .bind(shop.id)
        .execute(&state.pool)
        .await?;
    Ok(Json(json!({ "ok": true })))
}

async fn seller_earnings(State(state): State<AppState>, headers: HeaderMap) -> ApiResult<Json<Value>> {
    let user = authenticate(&state, &headers).await?;
    let shop = seller_shop(&state, &user).await?;
    let mut tx = state.pool.begin().await?;
    refresh_seller_balance_conn(&mut tx, shop.id).await?;
    tx.commit().await?;
    let data = sqlx::query_scalar::<_, Value>(
        "SELECT jsonb_build_object(
            'balance', COALESCE((SELECT to_jsonb(b) FROM seller_balances b WHERE b.shop_id = $1),
                                jsonb_build_object('pending_paisa', 0, 'available_paisa', 0,
                                                   'settled_unpaid_paisa', 0, 'paid_out_paisa', 0)),
            'ledger', COALESCE((SELECT jsonb_agg(to_jsonb(l) ORDER BY l.created_at DESC)
                FROM (SELECT * FROM seller_ledger_entries WHERE shop_id = $1
                      ORDER BY created_at DESC LIMIT 100) l), '[]'::jsonb),
            'payout_requests', COALESCE((SELECT jsonb_agg(to_jsonb(pr) ORDER BY pr.created_at DESC)
                FROM payout_requests pr WHERE pr.shop_id = $1), '[]'::jsonb),
            'settlements', COALESCE((SELECT jsonb_agg(to_jsonb(st) ORDER BY st.created_at DESC)
                FROM settlements st WHERE st.shop_id = $1), '[]'::jsonb)
         )",
    )
    .bind(shop.id)
    .fetch_one(&state.pool)
    .await?;
    Ok(Json(data))
}

#[derive(Deserialize)]
struct PayoutRequestInput {
    amount_paisa: i64,
}

async fn seller_payout_request(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(input): Json<PayoutRequestInput>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    let user = authenticate(&state, &headers).await?;
    let shop = seller_shop(&state, &user).await?;
    if input.amount_paisa < 10000 {
        return Err(bad("Minimum payout request is Rs 100"));
    }
    let mut tx = state.pool.begin().await?;
    refresh_seller_balance_conn(&mut tx, shop.id).await?;
    let available = sqlx::query_scalar::<_, i64>(
        "SELECT available_paisa FROM seller_balances WHERE shop_id = $1 FOR UPDATE",
    )
    .bind(shop.id)
    .fetch_optional(&mut *tx)
    .await?
    .unwrap_or(0);
    if input.amount_paisa > available {
        return Err(ApiError::Conflict(format!(
            "Available balance is Rs {}",
            rupees_text(available.max(0))
        )));
    }
    let payout_account_id = sqlx::query_scalar::<_, Option<i64>>(
        "SELECT id FROM payout_accounts WHERE shop_id = $1 AND is_primary LIMIT 1",
    )
    .bind(shop.id)
    .fetch_one(&mut *tx)
    .await?;
    if payout_account_id.is_none() {
        return Err(bad("Add a payout account before requesting a payout"));
    }
    let request_id = sqlx::query_scalar::<_, i64>(
        "INSERT INTO payout_requests (shop_id, payout_account_id, amount_paisa)
         VALUES ($1, $2, $3) RETURNING id",
    )
    .bind(shop.id)
    .bind(payout_account_id)
    .bind(input.amount_paisa)
    .fetch_one(&mut *tx)
    .await?;
    insert_ledger_conn(
        &mut tx,
        shop.id,
        None,
        "payout_debit",
        -input.amount_paisa,
        "available",
        "payout_request",
        request_id,
        Some(Utc::now()),
        Some("Payout requested"),
    )
    .await?;
    refresh_seller_balance_conn(&mut tx, shop.id).await?;
    tx.commit().await?;
    notify_admins_best_effort(
        &state,
        "payout_requested",
        "Payout requested",
        &format!("{} requested Rs {}.", shop.name, rupees_text(input.amount_paisa)),
        Some("/#/admin"),
    )
    .await;
    Ok((StatusCode::CREATED, Json(json!({ "id": request_id, "status": "requested" }))))
}

async fn seller_reviews(State(state): State<AppState>, headers: HeaderMap) -> ApiResult<Json<Value>> {
    let user = authenticate(&state, &headers).await?;
    let shop = seller_shop(&state, &user).await?;
    let data = sqlx::query_scalar::<_, Value>(
        "SELECT COALESCE(jsonb_agg(item ORDER BY created_at DESC), '[]'::jsonb)
         FROM (
            SELECT jsonb_build_object(
                'id', r.id, 'product_id', r.product_id, 'product_name', p.name,
                'customer_name', u.full_name, 'rating', r.rating, 'title', r.title,
                'body', r.body, 'image_urls', r.image_urls, 'status', r.status,
                'seller_response', r.seller_response, 'seller_responded_at', r.seller_responded_at,
                'created_at', r.created_at) AS item, r.created_at
            FROM reviews r
            JOIN products p ON p.id = r.product_id
            JOIN users u ON u.id = r.customer_id
            WHERE r.shop_id = $1 ORDER BY r.created_at DESC LIMIT 100
         ) x",
    )
    .bind(shop.id)
    .fetch_one(&state.pool)
    .await?;
    Ok(Json(json!({ "data": data })))
}

#[derive(Deserialize)]
struct ReviewReplyInput {
    reply: String,
}

async fn seller_review_reply(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(review_id): Path<i64>,
    Json(input): Json<ReviewReplyInput>,
) -> ApiResult<Json<Value>> {
    let user = authenticate(&state, &headers).await?;
    let shop = seller_shop(&state, &user).await?;
    let reply = clean_required(Some(input.reply), 2000, "Reply")?;
    let customer_id = sqlx::query_scalar::<_, Option<i64>>(
        "UPDATE reviews SET seller_response = $1, seller_responded_at = now()
         WHERE id = $2 AND shop_id = $3 RETURNING customer_id",
    )
    .bind(reply)
    .bind(review_id)
    .bind(shop.id)
    .fetch_one(&state.pool)
    .await?
    .ok_or(ApiError::NotFound)?;
    notify_best_effort(
        &state,
        customer_id,
        "review_reply",
        "Seller replied to your review",
        "A seller responded to your product review.",
        Some("/#/orders"),
    )
    .await;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
struct FlashSaleItemInput {
    product_id: i64,
    sale_price_paisa: i64,
    stock_limit: Option<i32>,
}

async fn seller_add_flash_sale_item(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(flash_sale_id): Path<i64>,
    Json(input): Json<FlashSaleItemInput>,
) -> ApiResult<Json<Value>> {
    let user = authenticate(&state, &headers).await?;
    let shop = seller_shop(&state, &user).await?;
    let product_price = sqlx::query_scalar::<_, Option<i64>>(
        "SELECT price_paisa FROM products
         WHERE id = $1 AND shop_id = $2 AND status = 'active'",
    )
    .bind(input.product_id)
    .bind(shop.id)
    .fetch_one(&state.pool)
    .await?
    .ok_or(ApiError::NotFound)?;
    if input.sale_price_paisa <= 0 || input.sale_price_paisa >= product_price {
        return Err(bad("Flash sale price must be below the regular price"));
    }
    sqlx::query(
        "INSERT INTO flash_sale_items (flash_sale_id, product_id, sale_price_paisa, stock_limit)
         VALUES ($1, $2, $3, $4)
         ON CONFLICT (flash_sale_id, product_id) DO UPDATE SET
            sale_price_paisa = EXCLUDED.sale_price_paisa,
            stock_limit = EXCLUDED.stock_limit",
    )
    .bind(flash_sale_id)
    .bind(input.product_id)
    .bind(input.sale_price_paisa)
    .bind(input.stock_limit)
    .execute(&state.pool)
    .await?;
    Ok(Json(json!({ "ok": true })))
}

// ---------------------------------------------------------------------------
// Admin
// ---------------------------------------------------------------------------

async fn audit_log(
    state: &AppState,
    actor_id: i64,
    action: &str,
    entity_type: &str,
    entity_id: Option<i64>,
    details: Value,
) {
    let _ = sqlx::query(
        "INSERT INTO admin_audit_logs (actor_id, action, entity_type, entity_id, details)
         VALUES ($1, $2, $3, $4, $5)",
    )
    .bind(actor_id)
    .bind(action)
    .bind(entity_type)
    .bind(entity_id)
    .bind(details)
    .execute(&state.pool)
    .await;
}

#[derive(Deserialize)]
struct AdminQuery {
    q: Option<String>,
    status: Option<String>,
    role: Option<String>,
}

async fn admin_dashboard(State(state): State<AppState>, headers: HeaderMap) -> ApiResult<Json<Value>> {
    let _user = require_roles(&state, &headers, &["admin", "finance", "support", "moderator"]).await?;
    let data = sqlx::query_scalar::<_, Value>(
        "SELECT jsonb_build_object(
            'gmv_today_paisa', COALESCE((SELECT SUM(total_paisa) FROM orders
                WHERE payment_status = 'paid' AND created_at >= date_trunc('day', now())), 0),
            'gmv_week_paisa', COALESCE((SELECT SUM(total_paisa) FROM orders
                WHERE payment_status = 'paid' AND created_at >= now() - interval '7 days'), 0),
            'gmv_month_paisa', COALESCE((SELECT SUM(total_paisa) FROM orders
                WHERE payment_status = 'paid' AND created_at >= now() - interval '30 days'), 0),
            'commission_month_paisa', COALESCE((SELECT SUM(commission_paisa) FROM orders
                WHERE payment_status = 'paid' AND created_at >= now() - interval '30 days'), 0),
            'orders_today', (SELECT COUNT(*) FROM orders WHERE created_at >= date_trunc('day', now())),
            'orders_by_status', COALESCE((SELECT jsonb_object_agg(status, n) FROM (
                SELECT status, COUNT(*) AS n FROM orders GROUP BY status) x), '{}'::jsonb),
            'users_total', (SELECT COUNT(*) FROM users),
            'customers_total', (SELECT COUNT(*) FROM users WHERE role = 'customer'),
            'sellers_total', (SELECT COUNT(*) FROM shops),
            'sellers_pending', (SELECT COUNT(*) FROM shops WHERE status = 'pending'),
            'products_total', (SELECT COUNT(*) FROM products WHERE status <> 'archived'),
            'products_pending_moderation', (SELECT COUNT(*) FROM products WHERE moderation_status = 'pending'),
            'open_returns', (SELECT COUNT(*) FROM returns
                WHERE status IN ('requested', 'approved', 'received', 'inspected', 'refund_pending')),
            'open_disputes', (SELECT COUNT(*) FROM disputes
                WHERE status IN ('open', 'seller_responded', 'under_review')),
            'refunds_pending', (SELECT COUNT(*) FROM refunds WHERE status IN ('requested', 'approved', 'processing')),
            'payouts_pending', (SELECT COUNT(*) FROM payout_requests WHERE status = 'requested'),
            'payments_failed_today', (SELECT COUNT(*) FROM payment_attempts
                WHERE status IN ('failed', 'cancelled', 'expired')
                  AND created_at >= date_trunc('day', now())),
            'recent_orders', COALESCE((SELECT jsonb_agg(item ORDER BY created_at DESC) FROM (
                SELECT jsonb_build_object(
                    'id', o.id, 'shop_name', s.name, 'customer_name', u.full_name,
                    'status', o.status, 'payment_method', o.payment_method,
                    'payment_status', o.payment_status, 'total_paisa', o.total_paisa,
                    'created_at', o.created_at) AS item, o.created_at
                FROM orders o JOIN shops s ON s.id = o.shop_id
                JOIN users u ON u.id = o.customer_id
                ORDER BY o.created_at DESC LIMIT 10) x), '[]'::jsonb)
         )",
    )
    .fetch_one(&state.pool)
    .await?;
    Ok(Json(data))
}

async fn admin_users(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<AdminQuery>,
) -> ApiResult<Json<Value>> {
    let _user = require_roles(&state, &headers, &["admin", "support"]).await?;
    let q = query.q.map(|v| format!("%{}%", v.trim().to_lowercase()));
    let data = sqlx::query_scalar::<_, Value>(
        "SELECT COALESCE(jsonb_agg(item ORDER BY created_at DESC), '[]'::jsonb)
         FROM (
            SELECT jsonb_build_object(
                'id', u.id, 'email', u.email, 'full_name', u.full_name, 'phone', u.phone,
                'role', u.role, 'status', u.status, 'last_login_at', u.last_login_at,
                'created_at', u.created_at,
                'orders_count', (SELECT COUNT(*) FROM orders o WHERE o.customer_id = u.id),
                'shop_name', (SELECT s.name FROM shops s WHERE s.owner_id = u.id LIMIT 1)
            ) AS item, u.created_at
            FROM users u
            WHERE ($1::text IS NULL OR lower(u.email) LIKE $1 OR lower(u.full_name) LIKE $1)
              AND ($2::text IS NULL OR u.role = $2)
              AND ($3::text IS NULL OR u.status = $3)
            ORDER BY u.created_at DESC LIMIT 200
         ) x",
    )
    .bind(q)
    .bind(query.role)
    .bind(query.status)
    .fetch_one(&state.pool)
    .await?;
    Ok(Json(json!({ "data": data })))
}

#[derive(Deserialize)]
struct AdminUserPatch {
    role: Option<String>,
    status: Option<String>,
}

async fn admin_update_user(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(user_id): Path<i64>,
    Json(input): Json<AdminUserPatch>,
) -> ApiResult<Json<Value>> {
    let actor = require_roles(&state, &headers, &["admin"]).await?;
    if user_id == actor.id && input.status.as_deref() == Some("suspended") {
        return Err(bad("You cannot suspend your own admin account"));
    }
    if let Some(role) = &input.role {
        if !matches!(role.as_str(), "customer" | "seller" | "admin" | "finance" | "support" | "moderator") {
            return Err(bad("Invalid role"));
        }
    }
    if let Some(status) = &input.status {
        if !matches!(status.as_str(), "active" | "suspended") {
            return Err(bad("Invalid status"));
        }
    }
    let updated = sqlx::query_scalar::<_, Option<Value>>(
        "UPDATE users SET role = COALESCE($1, role), status = COALESCE($2, status)
         WHERE id = $3
         RETURNING jsonb_build_object('id', id, 'email', email, 'full_name', full_name,
                                      'role', role, 'status', status)",
    )
    .bind(&input.role)
    .bind(&input.status)
    .bind(user_id)
    .fetch_one(&state.pool)
    .await?
    .ok_or(ApiError::NotFound)?;
    audit_log(&state, actor.id, "user_updated", "user", Some(user_id),
              json!({ "role": input.role, "status": input.status })).await;
    Ok(Json(updated))
}

async fn admin_sellers(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<AdminQuery>,
) -> ApiResult<Json<Value>> {
    let _user = require_roles(&state, &headers, &["admin", "support", "finance"]).await?;
    let q = query.q.map(|v| format!("%{}%", v.trim().to_lowercase()));
    let data = sqlx::query_scalar::<_, Value>(
        "SELECT COALESCE(jsonb_agg(item ORDER BY created_at DESC), '[]'::jsonb)
         FROM (
            SELECT jsonb_build_object(
                'shop', to_jsonb(s),
                'owner', jsonb_build_object('id', u.id, 'email', u.email,
                                            'full_name', u.full_name, 'phone', u.phone),
                'profile', (SELECT to_jsonb(sp) FROM seller_profiles sp WHERE sp.shop_id = s.id),
                'payout_account', (SELECT to_jsonb(pa) FROM payout_accounts pa
                                   WHERE pa.shop_id = s.id AND pa.is_primary LIMIT 1),
                'products_count', (SELECT COUNT(*) FROM products p WHERE p.shop_id = s.id),
                'orders_count', (SELECT COUNT(*) FROM orders o WHERE o.shop_id = s.id),
                'gmv_paisa', COALESCE((SELECT SUM(total_paisa) FROM orders o
                    WHERE o.shop_id = s.id AND o.payment_status = 'paid'), 0)
            ) AS item, s.created_at
            FROM shops s JOIN users u ON u.id = s.owner_id
            WHERE ($1::text IS NULL OR lower(s.name) LIKE $1 OR lower(u.email) LIKE $1)
              AND ($2::text IS NULL OR s.status = $2)
            ORDER BY s.created_at DESC LIMIT 200
         ) x",
    )
    .bind(q)
    .bind(query.status)
    .fetch_one(&state.pool)
    .await?;
    Ok(Json(json!({ "data": data })))
}

#[derive(Deserialize)]
struct DecisionInput {
    action: String,
    note: Option<String>,
}

async fn admin_seller_decision(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(shop_id): Path<i64>,
    Json(input): Json<DecisionInput>,
) -> ApiResult<Json<Value>> {
    let actor = require_roles(&state, &headers, &["admin"]).await?;
    let (shop_status, verification) = match input.action.as_str() {
        "approve" => ("active", "verified"),
        "reject" => ("rejected", "rejected"),
        "suspend" => ("suspended", "verified"),
        "reactivate" => ("active", "verified"),
        _ => return Err(bad("Unknown seller action")),
    };
    let note = clean_optional(input.note, 1000)?;
    let mut tx = state.pool.begin().await?;
    let owner_id = sqlx::query_scalar::<_, Option<i64>>(
        "UPDATE shops SET status = $1 WHERE id = $2 RETURNING owner_id",
    )
    .bind(shop_status)
    .bind(shop_id)
    .fetch_one(&mut *tx)
    .await?
    .ok_or(ApiError::NotFound)?;
    sqlx::query(
        "UPDATE seller_profiles SET verification_status = $1,
            verified_at = CASE WHEN $1 = 'verified' THEN now() ELSE verified_at END,
            rejection_reason = $2
         WHERE shop_id = $3",
    )
    .bind(verification)
    .bind(&note)
    .bind(shop_id)
    .execute(&mut *tx)
    .await?;
    if shop_status == "active" {
        sqlx::query("UPDATE users SET role = 'seller' WHERE id = $1 AND role = 'customer'")
            .bind(owner_id)
            .execute(&mut *tx)
            .await?;
        sqlx::query(
            "UPDATE payout_accounts SET verification_status = 'verified'
             WHERE shop_id = $1 AND is_primary",
        )
        .bind(shop_id)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    audit_log(&state, actor.id, "seller_decision", "shop", Some(shop_id),
              json!({ "action": input.action, "note": note })).await;
    notify_best_effort(
        &state,
        owner_id,
        "seller_decision",
        "Seller account update",
        &format!("Your shop status is now {shop_status}."),
        Some("/#/seller"),
    )
    .await;
    Ok(Json(json!({ "ok": true, "status": shop_status })))
}

async fn admin_products(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<AdminQuery>,
) -> ApiResult<Json<Value>> {
    let _user = require_roles(&state, &headers, &["admin", "moderator", "support"]).await?;
    let q = query.q.map(|v| format!("%{}%", v.trim().to_lowercase()));
    let data = sqlx::query_scalar::<_, Value>(
        "SELECT COALESCE(jsonb_agg(item ORDER BY created_at DESC), '[]'::jsonb)
         FROM (
            SELECT jsonb_build_object(
                'id', p.id, 'name', p.name, 'slug', p.slug, 'shop_id', p.shop_id,
                'shop_name', s.name, 'category_name', c.name, 'price_paisa', p.price_paisa,
                'stock', p.stock, 'image_url', p.image_url, 'status', p.status,
                'moderation_status', p.moderation_status, 'brand', p.brand,
                'sold_count', p.sold_count, 'rating_average', p.rating_avg,
                'created_at', p.created_at) AS item, p.created_at
            FROM products p
            JOIN shops s ON s.id = p.shop_id
            JOIN categories c ON c.id = p.category_id
            WHERE ($1::text IS NULL OR lower(p.name) LIKE $1 OR lower(s.name) LIKE $1)
              AND ($2::text IS NULL OR p.moderation_status = $2 OR p.status = $2)
            ORDER BY p.created_at DESC LIMIT 200
         ) x",
    )
    .bind(q)
    .bind(query.status)
    .fetch_one(&state.pool)
    .await?;
    Ok(Json(json!({ "data": data })))
}

async fn admin_product_decision(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(product_id): Path<i64>,
    Json(input): Json<DecisionInput>,
) -> ApiResult<Json<Value>> {
    let actor = require_roles(&state, &headers, &["admin", "moderator"]).await?;
    let note = clean_optional(input.note, 1000)?;
    let owner_id = match input.action.as_str() {
        "approve" => {
            sqlx::query_scalar::<_, Option<i64>>(
                "UPDATE products SET moderation_status = 'approved', moderation_reason = $1
                 WHERE id = $2
                 RETURNING (SELECT owner_id FROM shops WHERE id = products.shop_id)",
            )
            .bind(&note)
            .bind(product_id)
            .fetch_one(&state.pool)
            .await?
        }
        "reject" => {
            sqlx::query_scalar::<_, Option<i64>>(
                "UPDATE products SET moderation_status = 'rejected', moderation_reason = $1,
                    status = 'draft'
                 WHERE id = $2
                 RETURNING (SELECT owner_id FROM shops WHERE id = products.shop_id)",
            )
            .bind(&note)
            .bind(product_id)
            .fetch_one(&state.pool)
            .await?
        }
        "hide" => {
            sqlx::query_scalar::<_, Option<i64>>(
                "UPDATE products SET status = 'archived', moderation_reason = $1
                 WHERE id = $2
                 RETURNING (SELECT owner_id FROM shops WHERE id = products.shop_id)",
            )
            .bind(&note)
            .bind(product_id)
            .fetch_one(&state.pool)
            .await?
        }
        "restore" => {
            sqlx::query_scalar::<_, Option<i64>>(
                "UPDATE products SET status = 'draft', moderation_status = 'approved',
                    moderation_reason = $1
                 WHERE id = $2
                 RETURNING (SELECT owner_id FROM shops WHERE id = products.shop_id)",
            )
            .bind(&note)
            .bind(product_id)
            .fetch_one(&state.pool)
            .await?
        }
        _ => return Err(bad("Unknown product action")),
    }
    .ok_or(ApiError::NotFound)?;
    audit_log(&state, actor.id, "product_decision", "product", Some(product_id),
              json!({ "action": input.action, "note": note })).await;
    notify_best_effort(
        &state,
        owner_id,
        "product_moderation",
        "Product moderation update",
        &format!("Product #{product_id}: {}.", input.action),
        Some("/#/seller"),
    )
    .await;
    Ok(Json(json!({ "ok": true, "action": input.action })))
}

#[derive(Deserialize)]
struct CategoryInput {
    name: String,
    slug: Option<String>,
    parent_id: Option<i64>,
    image_url: Option<String>,
    sort_order: Option<i32>,
    is_active: Option<bool>,
}

async fn admin_create_category(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(input): Json<CategoryInput>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    let actor = require_roles(&state, &headers, &["admin"]).await?;
    let name = clean_required(Some(input.name), 120, "Category name")?;
    let slug = slugify(input.slug.as_deref().unwrap_or(&name));
    if slug.is_empty() {
        return Err(bad("Category slug could not be generated"));
    }
    let category = sqlx::query_scalar::<_, Value>(
        "INSERT INTO categories (name, slug, parent_id, image_url, sort_order, is_active)
         VALUES ($1, $2, $3, $4, $5, $6) RETURNING to_jsonb(categories.*)",
    )
    .bind(name)
    .bind(slug)
    .bind(input.parent_id)
    .bind(clean_optional(input.image_url, 1000)?)
    .bind(input.sort_order.unwrap_or(0))
    .bind(input.is_active.unwrap_or(true))
    .fetch_one(&state.pool)
    .await?;
    audit_log(&state, actor.id, "category_created", "category", None, category.clone()).await;
    Ok((StatusCode::CREATED, Json(category)))
}

async fn admin_update_category(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<i64>,
    Json(input): Json<CategoryInput>,
) -> ApiResult<Json<Value>> {
    let actor = require_roles(&state, &headers, &["admin"]).await?;
    let name = clean_required(Some(input.name), 120, "Category name")?;
    let slug = slugify(input.slug.as_deref().unwrap_or(&name));
    if input.parent_id == Some(id) {
        return Err(bad("A category cannot be its own parent"));
    }
    let category = sqlx::query_scalar::<_, Option<Value>>(
        "UPDATE categories SET name = $1, slug = $2, parent_id = $3,
            image_url = COALESCE($4, image_url), sort_order = $5, is_active = $6
         WHERE id = $7 RETURNING to_jsonb(categories.*)",
    )
    .bind(name)
    .bind(slug)
    .bind(input.parent_id)
    .bind(clean_optional(input.image_url, 1000)?)
    .bind(input.sort_order.unwrap_or(0))
    .bind(input.is_active.unwrap_or(true))
    .bind(id)
    .fetch_one(&state.pool)
    .await?
    .ok_or(ApiError::NotFound)?;
    audit_log(&state, actor.id, "category_updated", "category", Some(id), category.clone()).await;
    Ok(Json(category))
}

async fn admin_delete_category(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<i64>,
) -> ApiResult<Json<Value>> {
    let actor = require_roles(&state, &headers, &["admin"]).await?;
    let products = sqlx::query_scalar::<_, i64>(
        "SELECT COUNT(*) FROM products WHERE category_id = $1",
    )
    .bind(id)
    .fetch_one(&state.pool)
    .await?;
    if products > 0 {
        sqlx::query("UPDATE categories SET is_active = false WHERE id = $1")
            .bind(id)
            .execute(&state.pool)
            .await?;
        audit_log(&state, actor.id, "category_deactivated", "category", Some(id), json!({})).await;
        return Ok(Json(json!({ "ok": true, "deactivated": true })));
    }
    sqlx::query("DELETE FROM categories WHERE id = $1")
        .bind(id)
        .execute(&state.pool)
        .await?;
    audit_log(&state, actor.id, "category_deleted", "category", Some(id), json!({})).await;
    Ok(Json(json!({ "ok": true })))
}

async fn admin_orders(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<AdminQuery>,
) -> ApiResult<Json<Value>> {
    let _user = require_roles(&state, &headers, &["admin", "support", "finance"]).await?;
    let q = query.q.map(|v| format!("%{}%", v.trim().to_lowercase()));
    let data = sqlx::query_scalar::<_, Value>(
        "SELECT COALESCE(jsonb_agg(item ORDER BY created_at DESC), '[]'::jsonb)
         FROM (
            SELECT jsonb_build_object(
                'id', o.id, 'checkout_id', o.checkout_id, 'customer_name', u.full_name,
                'customer_email', u.email, 'shop_name', s.name, 'status', o.status,
                'payment_method', o.payment_method, 'payment_status', o.payment_status,
                'subtotal_paisa', o.subtotal_paisa, 'discount_paisa', o.discount_paisa,
                'delivery_fee_paisa', o.delivery_fee_paisa, 'total_paisa', o.total_paisa,
                'commission_paisa', o.commission_paisa, 'seller_net_paisa', o.seller_net_paisa,
                'delivery_district', o.delivery_district,
                'delivery_municipality', o.delivery_municipality,
                'created_at', o.created_at) AS item, o.created_at
            FROM orders o
            JOIN users u ON u.id = o.customer_id
            JOIN shops s ON s.id = o.shop_id
            WHERE ($1::text IS NULL OR lower(u.full_name) LIKE $1 OR lower(u.email) LIKE $1
                   OR lower(s.name) LIKE $1 OR o.id::text = trim(both '%' from $1))
              AND ($2::text IS NULL OR o.status = $2 OR o.payment_status = $2)
            ORDER BY o.created_at DESC LIMIT 200
         ) x",
    )
    .bind(q)
    .bind(query.status)
    .fetch_one(&state.pool)
    .await?;
    Ok(Json(json!({ "data": data })))
}

async fn admin_order_status(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(order_id): Path<i64>,
    Json(input): Json<SellerOrderStatusInput>,
) -> ApiResult<Json<Value>> {
    let actor = require_roles(&state, &headers, &["admin", "support"]).await?;
    if input.status == "cancelled" {
        let result = cancel_order_internal(
            &state,
            &actor,
            order_id,
            clean_optional(input.note, 500)?,
            true,
        )
        .await?;
        audit_log(&state, actor.id, "order_cancelled", "order", Some(order_id), result.clone()).await;
        return Ok(Json(result));
    }
    let mut tx = state.pool.begin().await?;
    let order = sqlx::query_as::<_, (i64, String, String, String)>(
        "SELECT customer_id, status, payment_method, payment_status
         FROM orders WHERE id = $1 FOR UPDATE",
    )
    .bind(order_id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(ApiError::NotFound)?;
    if !valid_transition(&order.1, &input.status) {
        return Err(ApiError::Conflict(format!(
            "Cannot move order from {} to {}",
            order.1, input.status
        )));
    }
    sqlx::query(
        "UPDATE orders SET status = $1,
            delivered_at = CASE WHEN $1 = 'delivered' THEN now() ELSE delivered_at END,
            shipped_at = CASE WHEN $1 = 'shipped' THEN now() ELSE shipped_at END,
            payment_status = CASE WHEN $1 = 'delivered' AND payment_method = 'cod'
                                  THEN 'paid' ELSE payment_status END
         WHERE id = $2",
    )
    .bind(&input.status)
    .bind(order_id)
    .execute(&mut *tx)
    .await?;
    order_event_conn(
        &mut tx,
        order_id,
        Some(actor.id),
        "admin_status_changed",
        Some(&order.1),
        Some(&input.status),
        input.note.as_deref().unwrap_or("Admin updated order status"),
    )
    .await?;
    if input.status == "delivered" {
        ensure_sale_credit_conn(&mut tx, &state.config, order_id, true).await?;
    }
    tx.commit().await?;
    audit_log(&state, actor.id, "order_status", "order", Some(order_id),
              json!({ "from": order.1, "to": input.status })).await;
    notify_best_effort(
        &state,
        order.0,
        "order_status",
        "Order updated",
        &format!("Order #{order_id} is now {}.", input.status),
        Some("/#/orders"),
    )
    .await;
    Ok(Json(json!({ "ok": true, "status": input.status })))
}

async fn admin_payments(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<AdminQuery>,
) -> ApiResult<Json<Value>> {
    let _user = require_roles(&state, &headers, &["admin", "finance"]).await?;
    let data = sqlx::query_scalar::<_, Value>(
        "SELECT jsonb_build_object(
            'attempts', COALESCE((SELECT jsonb_agg(item ORDER BY created_at DESC) FROM (
                SELECT jsonb_build_object(
                    'id', pa.id, 'attempt_ref', pa.attempt_ref, 'checkout_id', pa.checkout_id,
                    'customer_name', u.full_name, 'provider', pa.provider,
                    'amount_paisa', pa.amount_paisa, 'status', pa.status,
                    'provider_ref', pa.provider_ref,
                    'provider_transaction_id', pa.provider_transaction_id,
                    'failure_reason', pa.failure_reason, 'created_at', pa.created_at,
                    'verified_at', pa.verified_at) AS item, pa.created_at
                FROM payment_attempts pa JOIN users u ON u.id = pa.customer_id
                WHERE ($1::text IS NULL OR pa.status = $1 OR pa.provider = $1)
                ORDER BY pa.created_at DESC LIMIT 200) x), '[]'::jsonb),
            'payments', COALESCE((SELECT jsonb_agg(to_jsonb(p) ORDER BY p.created_at DESC)
                FROM (SELECT * FROM payments ORDER BY created_at DESC LIMIT 100) p), '[]'::jsonb)
         )",
    )
    .bind(query.status)
    .fetch_one(&state.pool)
    .await?;
    Ok(Json(data))
}

async fn admin_refunds(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<AdminQuery>,
) -> ApiResult<Json<Value>> {
    let _user = require_roles(&state, &headers, &["admin", "finance", "support"]).await?;
    let data = sqlx::query_scalar::<_, Value>(
        "SELECT COALESCE(jsonb_agg(item ORDER BY created_at DESC), '[]'::jsonb)
         FROM (
            SELECT jsonb_build_object(
                'id', r.id, 'order_id', r.order_id, 'checkout_id', r.checkout_id,
                'return_id', r.return_id, 'dispute_id', r.dispute_id,
                'amount_paisa', r.amount_paisa, 'method', r.method, 'status', r.status,
                'reason', r.reason, 'provider_ref', r.provider_ref,
                'customer_name', u.full_name, 'shop_name', s.name,
                'created_at', r.created_at, 'processed_at', r.processed_at) AS item, r.created_at
            FROM refunds r
            JOIN orders o ON o.id = r.order_id
            JOIN users u ON u.id = o.customer_id
            JOIN shops s ON s.id = o.shop_id
            WHERE ($1::text IS NULL OR r.status = $1)
            ORDER BY r.created_at DESC LIMIT 200
         ) x",
    )
    .bind(query.status)
    .fetch_one(&state.pool)
    .await?;
    Ok(Json(json!({ "data": data })))
}

#[derive(Deserialize)]
struct RefundDecisionInput {
    action: String,
    note: Option<String>,
    provider_ref: Option<String>,
}

async fn admin_refund_decision(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(refund_id): Path<i64>,
    Json(input): Json<RefundDecisionInput>,
) -> ApiResult<Json<Value>> {
    let actor = require_roles(&state, &headers, &["admin", "finance"]).await?;
    let note = clean_optional(input.note, 1000)?;
    let mut notifications: Vec<(i64, String, String)> = Vec::new();
    let mut tx = state.pool.begin().await?;
    let refund = sqlx::query_as::<_, (i64, i64, Option<i64>, i64, String, String)>(
        "SELECT order_id, checkout_id, return_id, amount_paisa, method, status
         FROM refunds WHERE id = $1 FOR UPDATE",
    )
    .bind(refund_id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(ApiError::NotFound)?;
    let (order_id, checkout_id, return_id, amount, _method, status) = refund;
    let order = sqlx::query_as::<_, (i64, i64, i64, i64)>(
        "SELECT o.customer_id, s.owner_id, o.total_paisa, o.refunded_paisa
         FROM orders o JOIN shops s ON s.id = o.shop_id
         WHERE o.id = $1 FOR UPDATE OF o",
    )
    .bind(order_id)
    .fetch_one(&mut *tx)
    .await?;

    match input.action.as_str() {
        "approve" => {
            if status != "requested" {
                return Err(ApiError::Conflict(format!("Refund is {status}")));
            }
            sqlx::query("UPDATE refunds SET status = 'approved', reason = COALESCE($1, reason) WHERE id = $2")
                .bind(&note)
                .bind(refund_id)
                .execute(&mut *tx)
                .await?;
        }
        "process" => {
            if !matches!(status.as_str(), "requested" | "approved") {
                return Err(ApiError::Conflict(format!("Refund is {status}")));
            }
            sqlx::query("UPDATE refunds SET status = 'processing' WHERE id = $1")
                .bind(refund_id)
                .execute(&mut *tx)
                .await?;
        }
        "reject" => {
            if matches!(status.as_str(), "completed" | "rejected") {
                return Err(ApiError::Conflict(format!("Refund is {status}")));
            }
            sqlx::query(
                "UPDATE refunds SET status = 'rejected', processed_by = $1, processed_at = now(),
                    reason = COALESCE($2, reason)
                 WHERE id = $3",
            )
            .bind(actor.id)
            .bind(&note)
            .bind(refund_id)
            .execute(&mut *tx)
            .await?;
            sqlx::query(
                "UPDATE orders SET payment_status = CASE
                    WHEN refunded_paisa > 0 THEN 'partially_refunded' ELSE 'paid' END
                 WHERE id = $1 AND payment_status = 'refund_pending'",
            )
            .bind(order_id)
            .execute(&mut *tx)
            .await?;
            notifications.push((order.0, "Refund update".to_string(),
                                format!("Refund for order #{order_id} was not approved.")));
        }
        "complete" => {
            if status == "completed" {
                return Ok(Json(json!({ "ok": true, "status": "completed" })));
            }
            if status == "rejected" {
                return Err(ApiError::Conflict("Rejected refund cannot be completed".to_string()));
            }
            sqlx::query(
                "UPDATE refunds SET status = 'completed', processed_by = $1,
                    processed_at = now(), provider_ref = COALESCE($2, provider_ref),
                    reason = COALESCE($3, reason)
                 WHERE id = $4",
            )
            .bind(actor.id)
            .bind(clean_optional(input.provider_ref.clone(), 200)?)
            .bind(&note)
            .bind(refund_id)
            .execute(&mut *tx)
            .await?;
            let new_refunded = order.3 + amount;
            let payment_status = if new_refunded >= order.2 {
                "refunded"
            } else {
                "partially_refunded"
            };
            sqlx::query(
                "UPDATE orders SET refunded_paisa = $1, payment_status = $2 WHERE id = $3",
            )
            .bind(new_refunded)
            .bind(payment_status)
            .bind(order_id)
            .execute(&mut *tx)
            .await?;
            let checkout_totals = sqlx::query_as::<_, (i64, i64)>(
                "SELECT COALESCE(SUM(total_paisa), 0)::bigint,
                        COALESCE(SUM(refunded_paisa), 0)::bigint
                 FROM orders WHERE checkout_id = $1",
            )
            .bind(checkout_id)
            .fetch_one(&mut *tx)
            .await?;
            let checkout_status = if checkout_totals.1 >= checkout_totals.0 {
                "refunded"
            } else {
                "partially_refunded"
            };
            sqlx::query("UPDATE checkout_groups SET payment_status = $1 WHERE id = $2")
                .bind(checkout_status)
                .bind(checkout_id)
                .execute(&mut *tx)
                .await?;
            if let Some(return_id) = return_id {
                sqlx::query("UPDATE returns SET status = 'refunded' WHERE id = $1")
                    .bind(return_id)
                    .execute(&mut *tx)
                    .await?;
                sqlx::query("UPDATE orders SET status = 'returned' WHERE id = $1 AND status = 'return_requested'")
                    .bind(order_id)
                    .execute(&mut *tx)
                    .await?;
            }
            apply_refund_ledger_conn(&mut tx, refund_id, order_id, amount).await?;
            order_event_conn(
                &mut tx,
                order_id,
                Some(actor.id),
                "refund_completed",
                None,
                None,
                &format!("Refund of Rs {} completed", rupees_text(amount)),
            )
            .await?;
            notifications.push((order.0, "Refund completed".to_string(),
                                format!("Rs {} was refunded for order #{order_id}.", rupees_text(amount))));
            notifications.push((order.1, "Refund completed".to_string(),
                                format!("A refund was completed for order #{order_id}.")));
        }
        "fail" => {
            sqlx::query("UPDATE refunds SET status = 'failed', reason = COALESCE($1, reason) WHERE id = $2")
                .bind(&note)
                .bind(refund_id)
                .execute(&mut *tx)
                .await?;
        }
        _ => return Err(bad("Unknown refund action")),
    }
    tx.commit().await?;
    audit_log(&state, actor.id, "refund_decision", "refund", Some(refund_id),
              json!({ "action": input.action, "note": note })).await;
    for (user_id, title, body) in notifications {
        notify_best_effort(&state, user_id, "refund", &title, &body, Some("/#/orders")).await;
    }
    Ok(Json(json!({ "ok": true, "action": input.action })))
}

async fn admin_returns(State(state): State<AppState>, headers: HeaderMap) -> ApiResult<Json<Value>> {
    let _user = require_roles(&state, &headers, &["admin", "support"]).await?;
    let data = sqlx::query_scalar::<_, Value>(&return_json_sql("true"))
        .fetch_one(&state.pool)
        .await?;
    Ok(Json(json!({ "data": data })))
}

async fn admin_disputes(State(state): State<AppState>, headers: HeaderMap) -> ApiResult<Json<Value>> {
    let _user = require_roles(&state, &headers, &["admin", "support", "moderator"]).await?;
    let data = sqlx::query_scalar::<_, Value>(&dispute_json_sql("true"))
        .fetch_one(&state.pool)
        .await?;
    Ok(Json(json!({ "data": data })))
}

#[derive(Deserialize)]
struct DisputeDecisionInput {
    action: String,
    note: Option<String>,
    refund_amount_paisa: Option<i64>,
}

async fn admin_dispute_decision(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(dispute_id): Path<i64>,
    Json(input): Json<DisputeDecisionInput>,
) -> ApiResult<Json<Value>> {
    let actor = require_roles(&state, &headers, &["admin", "support"]).await?;
    let note = clean_optional(input.note, 2000)?;
    let dispute = sqlx::query_as::<_, (i64, i64, i64, String)>(
        "SELECT d.order_id, d.customer_id, s.owner_id, d.status
         FROM disputes d JOIN shops s ON s.id = d.shop_id WHERE d.id = $1",
    )
    .bind(dispute_id)
    .fetch_optional(&state.pool)
    .await?
    .ok_or(ApiError::NotFound)?;
    let mut refund_id: Option<i64> = None;
    match input.action.as_str() {
        "under_review" => {
            sqlx::query("UPDATE disputes SET status = 'under_review' WHERE id = $1")
                .bind(dispute_id)
                .execute(&state.pool)
                .await?;
        }
        "resolve_no_refund" | "close" => {
            let status = if input.action == "close" { "closed" } else { "resolved_no_refund" };
            sqlx::query(
                "UPDATE disputes SET status = $1, resolution_note = $2,
                    resolved_by = $3, resolved_at = now()
                 WHERE id = $4",
            )
            .bind(status)
            .bind(&note)
            .bind(actor.id)
            .bind(dispute_id)
            .execute(&state.pool)
            .await?;
        }
        "resolve_refund" => {
            let order = sqlx::query_as::<_, (i64, i64, String, String)>(
                "SELECT checkout_id, total_paisa, payment_method, payment_status
                 FROM orders WHERE id = $1",
            )
            .bind(dispute.0)
            .fetch_one(&state.pool)
            .await?;
            if order.3 != "paid" && order.3 != "partially_refunded" {
                return Err(bad("Order is not paid, so no refund can be issued"));
            }
            let amount = input.refund_amount_paisa.unwrap_or(order.1).clamp(1, order.1);
            let mut tx = state.pool.begin().await?;
            refund_id = Some(
                sqlx::query_scalar::<_, i64>(
                    "INSERT INTO refunds
                        (order_id, checkout_id, dispute_id, amount_paisa, method, status, reason, requested_by)
                     VALUES ($1, $2, $3, $4, $5, 'approved', $6, $7)
                     RETURNING id",
                )
                .bind(dispute.0)
                .bind(order.0)
                .bind(dispute_id)
                .bind(amount)
                .bind(&order.2)
                .bind(note.clone().unwrap_or_else(|| "Dispute resolved with refund".to_string()))
                .bind(actor.id)
                .fetch_one(&mut *tx)
                .await?,
            );
            sqlx::query(
                "UPDATE disputes SET status = 'resolved_refund', resolution_note = $1,
                    resolved_by = $2, resolved_at = now()
                 WHERE id = $3",
            )
            .bind(&note)
            .bind(actor.id)
            .bind(dispute_id)
            .execute(&mut *tx)
            .await?;
            sqlx::query("UPDATE orders SET payment_status = 'refund_pending' WHERE id = $1")
                .bind(dispute.0)
                .execute(&mut *tx)
                .await?;
            tx.commit().await?;
        }
        _ => return Err(bad("Unknown dispute action")),
    }
    if let Some(note_text) = &note {
        let _ = sqlx::query(
            "INSERT INTO dispute_messages (dispute_id, sender_id, sender_role, message)
             VALUES ($1, $2, 'admin', $3)",
        )
        .bind(dispute_id)
        .bind(actor.id)
        .bind(note_text)
        .execute(&state.pool)
        .await;
    }
    audit_log(&state, actor.id, "dispute_decision", "dispute", Some(dispute_id),
              json!({ "action": input.action, "refund_id": refund_id })).await;
    notify_best_effort(
        &state,
        dispute.1,
        "dispute_resolved",
        "Dispute update",
        &format!("Your dispute for order #{} was updated.", dispute.0),
        Some("/#/orders"),
    )
    .await;
    notify_best_effort(
        &state,
        dispute.2,
        "dispute_resolved",
        "Dispute update",
        &format!("Dispute #{dispute_id} was updated by Aruvaam support."),
        Some("/#/seller"),
    )
    .await;
    Ok(Json(json!({ "ok": true, "action": input.action, "refund_id": refund_id })))
}

async fn admin_payouts(State(state): State<AppState>, headers: HeaderMap) -> ApiResult<Json<Value>> {
    let _user = require_roles(&state, &headers, &["admin", "finance"]).await?;
    let data = sqlx::query_scalar::<_, Value>(
        "SELECT jsonb_build_object(
            'balances', COALESCE((SELECT jsonb_agg(item ORDER BY shop_name) FROM (
                SELECT jsonb_build_object(
                    'shop_id', b.shop_id, 'shop_name', s.name,
                    'pending_paisa', b.pending_paisa, 'available_paisa', b.available_paisa,
                    'settled_unpaid_paisa', b.settled_unpaid_paisa,
                    'paid_out_paisa', b.paid_out_paisa) AS item, s.name AS shop_name
                FROM seller_balances b JOIN shops s ON s.id = b.shop_id) x), '[]'::jsonb),
            'requests', COALESCE((SELECT jsonb_agg(item ORDER BY created_at DESC) FROM (
                SELECT jsonb_build_object(
                    'id', pr.id, 'shop_id', pr.shop_id, 'shop_name', s.name,
                    'amount_paisa', pr.amount_paisa, 'status', pr.status,
                    'payout_account', (SELECT to_jsonb(pa) FROM payout_accounts pa
                                       WHERE pa.id = pr.payout_account_id),
                    'provider_ref', pr.provider_ref, 'note', pr.note,
                    'created_at', pr.created_at, 'processed_at', pr.processed_at) AS item,
                    pr.created_at
                FROM payout_requests pr JOIN shops s ON s.id = pr.shop_id
                ORDER BY pr.created_at DESC LIMIT 200) x), '[]'::jsonb),
            'settlements', COALESCE((SELECT jsonb_agg(to_jsonb(st) ORDER BY st.created_at DESC)
                FROM settlements st), '[]'::jsonb)
         )",
    )
    .fetch_one(&state.pool)
    .await?;
    Ok(Json(data))
}

#[derive(Deserialize)]
struct PayoutDecisionInput {
    action: String,
    note: Option<String>,
    provider_ref: Option<String>,
}

async fn admin_payout_decision(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(request_id): Path<i64>,
    Json(input): Json<PayoutDecisionInput>,
) -> ApiResult<Json<Value>> {
    let actor = require_roles(&state, &headers, &["admin", "finance"]).await?;
    let note = clean_optional(input.note, 1000)?;
    let mut tx = state.pool.begin().await?;
    let request = sqlx::query_as::<_, (i64, i64, i64, String)>(
        "SELECT pr.shop_id, s.owner_id, pr.amount_paisa, pr.status
         FROM payout_requests pr JOIN shops s ON s.id = pr.shop_id
         WHERE pr.id = $1 FOR UPDATE OF pr",
    )
    .bind(request_id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(ApiError::NotFound)?;
    let (shop_id, owner_id, amount, status) = request;
    match input.action.as_str() {
        "approve" => {
            if status != "requested" {
                return Err(ApiError::Conflict(format!("Payout is {status}")));
            }
            sqlx::query(
                "UPDATE payout_requests SET status = 'approved', note = COALESCE($1, note)
                 WHERE id = $2",
            )
            .bind(&note)
            .bind(request_id)
            .execute(&mut *tx)
            .await?;
            sqlx::query(
                "INSERT INTO settlements (shop_id, payout_request_id, amount_paisa, status)
                 VALUES ($1, $2, $3, 'pending')",
            )
            .bind(shop_id)
            .bind(request_id)
            .bind(amount)
            .execute(&mut *tx)
            .await?;
        }
        "reject" => {
            if matches!(status.as_str(), "paid" | "rejected") {
                return Err(ApiError::Conflict(format!("Payout is {status}")));
            }
            sqlx::query(
                "UPDATE payout_requests SET status = 'rejected', processed_by = $1,
                    processed_at = now(), note = COALESCE($2, note)
                 WHERE id = $3",
            )
            .bind(actor.id)
            .bind(&note)
            .bind(request_id)
            .execute(&mut *tx)
            .await?;
            insert_ledger_conn(
                &mut tx,
                shop_id,
                None,
                "payout_reversal",
                amount,
                "available",
                "payout_request",
                request_id,
                Some(Utc::now()),
                Some("Payout request rejected, balance restored"),
            )
            .await?;
            refresh_seller_balance_conn(&mut tx, shop_id).await?;
        }
        "paid" => {
            if matches!(status.as_str(), "paid" | "rejected") {
                return Err(ApiError::Conflict(format!("Payout is {status}")));
            }
            sqlx::query(
                "UPDATE payout_requests SET status = 'paid', processed_by = $1,
                    processed_at = now(), provider_ref = COALESCE($2, provider_ref),
                    note = COALESCE($3, note)
                 WHERE id = $4",
            )
            .bind(actor.id)
            .bind(clean_optional(input.provider_ref.clone(), 200)?)
            .bind(&note)
            .bind(request_id)
            .execute(&mut *tx)
            .await?;
            let updated = sqlx::query(
                "UPDATE settlements SET status = 'paid', paid_at = now(), provider_ref = COALESCE($1, provider_ref)
                 WHERE payout_request_id = $2",
            )
            .bind(clean_optional(input.provider_ref.clone(), 200)?)
            .bind(request_id)
            .execute(&mut *tx)
            .await?;
            if updated.rows_affected() == 0 {
                sqlx::query(
                    "INSERT INTO settlements
                        (shop_id, payout_request_id, amount_paisa, status, provider_ref, paid_at)
                     VALUES ($1, $2, $3, 'paid', $4, now())",
                )
                .bind(shop_id)
                .bind(request_id)
                .bind(amount)
                .bind(clean_optional(input.provider_ref.clone(), 200)?)
                .execute(&mut *tx)
                .await?;
            }
        }
        _ => return Err(bad("Unknown payout action")),
    }
    tx.commit().await?;
    audit_log(&state, actor.id, "payout_decision", "payout_request", Some(request_id),
              json!({ "action": input.action, "amount_paisa": amount })).await;
    notify_best_effort(
        &state,
        owner_id,
        "payout_update",
        "Payout update",
        &format!("Your payout request of Rs {} is {}.", rupees_text(amount), input.action),
        Some("/#/seller"),
    )
    .await;
    Ok(Json(json!({ "ok": true, "action": input.action })))
}

async fn admin_platform_coupons(State(state): State<AppState>, headers: HeaderMap) -> ApiResult<Json<Value>> {
    let _user = require_roles(&state, &headers, &["admin"]).await?;
    let data = sqlx::query_scalar::<_, Value>(
        "SELECT COALESCE(jsonb_agg(to_jsonb(c) ORDER BY c.created_at DESC), '[]'::jsonb)
         FROM coupons c WHERE c.scope = 'platform'",
    )
    .fetch_one(&state.pool)
    .await?;
    Ok(Json(json!({ "data": data })))
}

async fn admin_create_platform_coupon(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(input): Json<CouponInput>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    let actor = require_roles(&state, &headers, &["admin"]).await?;
    let code = validate_coupon(&input)?;
    let coupon = sqlx::query_scalar::<_, Value>(
        "INSERT INTO coupons
            (code, scope, shop_id, discount_type, discount_value, max_discount_paisa,
             min_spend_paisa, starts_at, ends_at, usage_limit, per_user_limit, is_active, created_by)
         VALUES ($1, 'platform', NULL, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11)
         RETURNING to_jsonb(coupons.*)",
    )
    .bind(code)
    .bind(&input.discount_type)
    .bind(input.discount_value)
    .bind(input.max_discount_paisa)
    .bind(input.min_spend_paisa.unwrap_or(0).max(0))
    .bind(input.starts_at)
    .bind(input.ends_at)
    .bind(input.usage_limit)
    .bind(input.per_user_limit.unwrap_or(1).max(1))
    .bind(input.is_active.unwrap_or(true))
    .bind(actor.id)
    .fetch_one(&state.pool)
    .await?;
    audit_log(&state, actor.id, "platform_coupon_created", "coupon", None, coupon.clone()).await;
    Ok((StatusCode::CREATED, Json(coupon)))
}

async fn admin_update_coupon(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<i64>,
    Json(input): Json<CouponInput>,
) -> ApiResult<Json<Value>> {
    let actor = require_roles(&state, &headers, &["admin"]).await?;
    let code = validate_coupon(&input)?;
    let coupon = sqlx::query_scalar::<_, Option<Value>>(
        "UPDATE coupons SET code = $1, discount_type = $2, discount_value = $3,
            max_discount_paisa = $4, min_spend_paisa = $5, starts_at = $6, ends_at = $7,
            usage_limit = $8, per_user_limit = $9, is_active = $10
         WHERE id = $11 RETURNING to_jsonb(coupons.*)",
    )
    .bind(code)
    .bind(&input.discount_type)
    .bind(input.discount_value)
    .bind(input.max_discount_paisa)
    .bind(input.min_spend_paisa.unwrap_or(0).max(0))
    .bind(input.starts_at)
    .bind(input.ends_at)
    .bind(input.usage_limit)
    .bind(input.per_user_limit.unwrap_or(1).max(1))
    .bind(input.is_active.unwrap_or(true))
    .bind(id)
    .fetch_one(&state.pool)
    .await?
    .ok_or(ApiError::NotFound)?;
    audit_log(&state, actor.id, "coupon_updated", "coupon", Some(id), coupon.clone()).await;
    Ok(Json(coupon))
}

#[derive(Deserialize)]
struct FlashSaleInput {
    title: String,
    starts_at: DateTime<Utc>,
    ends_at: DateTime<Utc>,
    is_active: Option<bool>,
}

async fn admin_flash_sales(State(state): State<AppState>, headers: HeaderMap) -> ApiResult<Json<Value>> {
    let _user = require_roles(&state, &headers, &["admin"]).await?;
    let data = sqlx::query_scalar::<_, Value>(
        "SELECT COALESCE(jsonb_agg(item ORDER BY starts_at DESC), '[]'::jsonb)
         FROM (
            SELECT jsonb_build_object(
                'id', fs.id, 'title', fs.name, 'starts_at', fs.starts_at,
                'ends_at', fs.ends_at, 'is_active', fs.is_active,
                'items_count', (SELECT COUNT(*) FROM flash_sale_items fsi
                                WHERE fsi.flash_sale_id = fs.id)) AS item, fs.starts_at
            FROM flash_sales fs ORDER BY fs.starts_at DESC LIMIT 100
         ) x",
    )
    .fetch_one(&state.pool)
    .await?;
    Ok(Json(json!({ "data": data })))
}

async fn admin_create_flash_sale(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(input): Json<FlashSaleInput>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    let actor = require_roles(&state, &headers, &["admin"]).await?;
    if input.ends_at <= input.starts_at {
        return Err(bad("Flash sale end must be after start"));
    }
    let sale = sqlx::query_scalar::<_, Value>(
        "INSERT INTO flash_sales (name, starts_at, ends_at, is_active)
         VALUES ($1, $2, $3, $4) RETURNING to_jsonb(flash_sales.*) || jsonb_build_object('title', name)",
    )
    .bind(clean_required(Some(input.title), 160, "Title")?)
    .bind(input.starts_at)
    .bind(input.ends_at)
    .bind(input.is_active.unwrap_or(true))
    .fetch_one(&state.pool)
    .await?;
    audit_log(&state, actor.id, "flash_sale_created", "flash_sale", None, sale.clone()).await;
    Ok((StatusCode::CREATED, Json(sale)))
}

async fn admin_update_flash_sale(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<i64>,
    Json(input): Json<FlashSaleInput>,
) -> ApiResult<Json<Value>> {
    let actor = require_roles(&state, &headers, &["admin"]).await?;
    if input.ends_at <= input.starts_at {
        return Err(bad("Flash sale end must be after start"));
    }
    let sale = sqlx::query_scalar::<_, Option<Value>>(
        "UPDATE flash_sales SET name = $1, starts_at = $2, ends_at = $3, is_active = $4
         WHERE id = $5 RETURNING to_jsonb(flash_sales.*) || jsonb_build_object('title', name)",
    )
    .bind(clean_required(Some(input.title), 160, "Title")?)
    .bind(input.starts_at)
    .bind(input.ends_at)
    .bind(input.is_active.unwrap_or(true))
    .bind(id)
    .fetch_one(&state.pool)
    .await?
    .ok_or(ApiError::NotFound)?;
    audit_log(&state, actor.id, "flash_sale_updated", "flash_sale", Some(id), sale.clone()).await;
    Ok(Json(sale))
}

async fn admin_add_flash_sale_item(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(flash_sale_id): Path<i64>,
    Json(input): Json<FlashSaleItemInput>,
) -> ApiResult<Json<Value>> {
    let actor = require_roles(&state, &headers, &["admin"]).await?;
    sqlx::query(
        "INSERT INTO flash_sale_items (flash_sale_id, product_id, sale_price_paisa, stock_limit)
         VALUES ($1, $2, $3, $4)
         ON CONFLICT (flash_sale_id, product_id) DO UPDATE SET
            sale_price_paisa = EXCLUDED.sale_price_paisa,
            stock_limit = EXCLUDED.stock_limit",
    )
    .bind(flash_sale_id)
    .bind(input.product_id)
    .bind(input.sale_price_paisa)
    .bind(input.stock_limit)
    .execute(&state.pool)
    .await?;
    audit_log(&state, actor.id, "flash_sale_item_added", "flash_sale", Some(flash_sale_id),
              json!({ "product_id": input.product_id })).await;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
struct BannerInput {
    title: String,
    subtitle: Option<String>,
    image_url: Option<String>,
    link_url: Option<String>,
    placement: Option<String>,
    sort_order: Option<i32>,
    starts_at: Option<DateTime<Utc>>,
    ends_at: Option<DateTime<Utc>>,
    is_active: Option<bool>,
}

async fn admin_banners(State(state): State<AppState>, headers: HeaderMap) -> ApiResult<Json<Value>> {
    let _user = require_roles(&state, &headers, &["admin"]).await?;
    let data = sqlx::query_scalar::<_, Value>(
        "SELECT COALESCE(jsonb_agg(to_jsonb(b) ORDER BY b.sort_order, b.id), '[]'::jsonb)
         FROM banners b",
    )
    .fetch_one(&state.pool)
    .await?;
    Ok(Json(json!({ "data": data })))
}

async fn admin_create_banner(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(input): Json<BannerInput>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    let actor = require_roles(&state, &headers, &["admin"]).await?;
    let banner = sqlx::query_scalar::<_, Value>(
        "INSERT INTO banners
            (title, subtitle, image_url, link_url, placement, sort_order, starts_at, ends_at, is_active)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)
         RETURNING to_jsonb(banners.*)",
    )
    .bind(clean_required(Some(input.title), 200, "Title")?)
    .bind(clean_optional(input.subtitle, 300)?)
    .bind(clean_optional(input.image_url, 1000)?)
    .bind(clean_optional(input.link_url, 1000)?)
    .bind(clean_optional(input.placement, 60)?.unwrap_or_else(|| "home_hero".to_string()))
    .bind(input.sort_order.unwrap_or(0))
    .bind(input.starts_at)
    .bind(input.ends_at)
    .bind(input.is_active.unwrap_or(true))
    .fetch_one(&state.pool)
    .await?;
    audit_log(&state, actor.id, "banner_created", "banner", None, banner.clone()).await;
    Ok((StatusCode::CREATED, Json(banner)))
}

async fn admin_update_banner(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<i64>,
    Json(input): Json<BannerInput>,
) -> ApiResult<Json<Value>> {
    let actor = require_roles(&state, &headers, &["admin"]).await?;
    let banner = sqlx::query_scalar::<_, Option<Value>>(
        "UPDATE banners SET title = $1, subtitle = $2, image_url = $3, link_url = $4,
            placement = $5, sort_order = $6, starts_at = $7, ends_at = $8, is_active = $9
         WHERE id = $10 RETURNING to_jsonb(banners.*)",
    )
    .bind(clean_required(Some(input.title), 200, "Title")?)
    .bind(clean_optional(input.subtitle, 300)?)
    .bind(clean_optional(input.image_url, 1000)?)
    .bind(clean_optional(input.link_url, 1000)?)
    .bind(clean_optional(input.placement, 60)?.unwrap_or_else(|| "home_hero".to_string()))
    .bind(input.sort_order.unwrap_or(0))
    .bind(input.starts_at)
    .bind(input.ends_at)
    .bind(input.is_active.unwrap_or(true))
    .bind(id)
    .fetch_one(&state.pool)
    .await?
    .ok_or(ApiError::NotFound)?;
    audit_log(&state, actor.id, "banner_updated", "banner", Some(id), banner.clone()).await;
    Ok(Json(banner))
}

async fn admin_delete_banner(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<i64>,
) -> ApiResult<Json<Value>> {
    let actor = require_roles(&state, &headers, &["admin"]).await?;
    sqlx::query("DELETE FROM banners WHERE id = $1")
        .bind(id)
        .execute(&state.pool)
        .await?;
    audit_log(&state, actor.id, "banner_deleted", "banner", Some(id), json!({})).await;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
struct DeliveryRateInput {
    district: String,
    municipality: Option<String>,
    fee_paisa: i64,
    free_threshold_paisa: Option<i64>,
    eta_min_days: Option<i32>,
    eta_max_days: Option<i32>,
    cod_available: Option<bool>,
    is_active: Option<bool>,
}

async fn admin_delivery_rates(State(state): State<AppState>, headers: HeaderMap) -> ApiResult<Json<Value>> {
    let _user = require_roles(&state, &headers, &["admin"]).await?;
    let data = sqlx::query_scalar::<_, Value>(
        "SELECT COALESCE(jsonb_agg(to_jsonb(d) ORDER BY d.district, d.municipality), '[]'::jsonb)
         FROM delivery_rates d",
    )
    .fetch_one(&state.pool)
    .await?;
    Ok(Json(json!({ "data": data })))
}

async fn admin_create_delivery_rate(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(input): Json<DeliveryRateInput>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    let actor = require_roles(&state, &headers, &["admin"]).await?;
    if input.fee_paisa < 0 {
        return Err(bad("Delivery fee cannot be negative"));
    }
    let rate = sqlx::query_scalar::<_, Value>(
        "INSERT INTO delivery_rates
            (district, municipality, fee_paisa, free_threshold_paisa,
             eta_min_days, eta_max_days, cod_available, is_active)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8)
         RETURNING to_jsonb(delivery_rates.*)",
    )
    .bind(clean_required(Some(input.district), 100, "District")?)
    .bind(clean_optional(input.municipality, 100)?)
    .bind(input.fee_paisa)
    .bind(input.free_threshold_paisa)
    .bind(input.eta_min_days.unwrap_or(1).max(0))
    .bind(input.eta_max_days.unwrap_or(3).max(0))
    .bind(input.cod_available.unwrap_or(true))
    .bind(input.is_active.unwrap_or(true))
    .fetch_one(&state.pool)
    .await?;
    audit_log(&state, actor.id, "delivery_rate_created", "delivery_rate", None, rate.clone()).await;
    Ok((StatusCode::CREATED, Json(rate)))
}

async fn admin_update_delivery_rate(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<i64>,
    Json(input): Json<DeliveryRateInput>,
) -> ApiResult<Json<Value>> {
    let actor = require_roles(&state, &headers, &["admin"]).await?;
    let rate = sqlx::query_scalar::<_, Option<Value>>(
        "UPDATE delivery_rates SET district = $1, municipality = $2, fee_paisa = $3,
            free_threshold_paisa = $4, eta_min_days = $5, eta_max_days = $6,
            cod_available = $7, is_active = $8
         WHERE id = $9 RETURNING to_jsonb(delivery_rates.*)",
    )
    .bind(clean_required(Some(input.district), 100, "District")?)
    .bind(clean_optional(input.municipality, 100)?)
    .bind(input.fee_paisa.max(0))
    .bind(input.free_threshold_paisa)
    .bind(input.eta_min_days.unwrap_or(1).max(0))
    .bind(input.eta_max_days.unwrap_or(3).max(0))
    .bind(input.cod_available.unwrap_or(true))
    .bind(input.is_active.unwrap_or(true))
    .bind(id)
    .fetch_one(&state.pool)
    .await?
    .ok_or(ApiError::NotFound)?;
    audit_log(&state, actor.id, "delivery_rate_updated", "delivery_rate", Some(id), rate.clone()).await;
    Ok(Json(rate))
}

async fn admin_delete_delivery_rate(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<i64>,
) -> ApiResult<Json<Value>> {
    let actor = require_roles(&state, &headers, &["admin"]).await?;
    sqlx::query("DELETE FROM delivery_rates WHERE id = $1")
        .bind(id)
        .execute(&state.pool)
        .await?;
    audit_log(&state, actor.id, "delivery_rate_deleted", "delivery_rate", Some(id), json!({})).await;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
struct CommissionRuleInput {
    category_id: Option<i64>,
    commission_bps: i32,
    payment_fee_bps: Option<i32>,
    is_active: Option<bool>,
}

async fn admin_commission_rules(State(state): State<AppState>, headers: HeaderMap) -> ApiResult<Json<Value>> {
    let _user = require_roles(&state, &headers, &["admin", "finance"]).await?;
    let data = sqlx::query_scalar::<_, Value>(
        "SELECT COALESCE(jsonb_agg(item ORDER BY category_name NULLS FIRST), '[]'::jsonb)
         FROM (
            SELECT jsonb_build_object(
                'id', cr.id, 'category_id', cr.category_id, 'category_name', c.name,
                'commission_bps', cr.commission_bps, 'payment_fee_bps', cr.payment_fee_bps,
                'is_active', cr.is_active) AS item, c.name AS category_name
            FROM commission_rules cr
            LEFT JOIN categories c ON c.id = cr.category_id
         ) x",
    )
    .fetch_one(&state.pool)
    .await?;
    Ok(Json(json!({ "data": data })))
}

async fn admin_create_commission_rule(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(input): Json<CommissionRuleInput>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    let actor = require_roles(&state, &headers, &["admin", "finance"]).await?;
    if !(0..=5000).contains(&input.commission_bps) {
        return Err(bad("Commission must be between 0 and 50 percent"));
    }
    let rule = sqlx::query_scalar::<_, Value>(
        "INSERT INTO commission_rules (category_id, commission_bps, payment_fee_bps, is_active)
         VALUES ($1, $2, $3, $4) RETURNING to_jsonb(commission_rules.*)",
    )
    .bind(input.category_id)
    .bind(input.commission_bps)
    .bind(input.payment_fee_bps.unwrap_or(0).clamp(0, 2000))
    .bind(input.is_active.unwrap_or(true))
    .fetch_one(&state.pool)
    .await?;
    audit_log(&state, actor.id, "commission_rule_created", "commission_rule", None, rule.clone()).await;
    Ok((StatusCode::CREATED, Json(rule)))
}

async fn admin_update_commission_rule(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<i64>,
    Json(input): Json<CommissionRuleInput>,
) -> ApiResult<Json<Value>> {
    let actor = require_roles(&state, &headers, &["admin", "finance"]).await?;
    if !(0..=5000).contains(&input.commission_bps) {
        return Err(bad("Commission must be between 0 and 50 percent"));
    }
    let rule = sqlx::query_scalar::<_, Option<Value>>(
        "UPDATE commission_rules SET category_id = $1, commission_bps = $2,
            payment_fee_bps = $3, is_active = $4
         WHERE id = $5 RETURNING to_jsonb(commission_rules.*)",
    )
    .bind(input.category_id)
    .bind(input.commission_bps)
    .bind(input.payment_fee_bps.unwrap_or(0).clamp(0, 2000))
    .bind(input.is_active.unwrap_or(true))
    .bind(id)
    .fetch_one(&state.pool)
    .await?
    .ok_or(ApiError::NotFound)?;
    audit_log(&state, actor.id, "commission_rule_updated", "commission_rule", Some(id), rule.clone()).await;
    Ok(Json(rule))
}

async fn admin_delete_commission_rule(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<i64>,
) -> ApiResult<Json<Value>> {
    let actor = require_roles(&state, &headers, &["admin", "finance"]).await?;
    sqlx::query("DELETE FROM commission_rules WHERE id = $1")
        .bind(id)
        .execute(&state.pool)
        .await?;
    audit_log(&state, actor.id, "commission_rule_deleted", "commission_rule", Some(id), json!({})).await;
    Ok(Json(json!({ "ok": true })))
}

async fn admin_reviews(State(state): State<AppState>, headers: HeaderMap) -> ApiResult<Json<Value>> {
    let _user = require_roles(&state, &headers, &["admin", "moderator"]).await?;
    let data = sqlx::query_scalar::<_, Value>(
        "SELECT COALESCE(jsonb_agg(item ORDER BY created_at DESC), '[]'::jsonb)
         FROM (
            SELECT jsonb_build_object(
                'id', r.id, 'product_name', p.name, 'shop_name', s.name,
                'customer_name', u.full_name, 'rating', r.rating, 'title', r.title,
                'body', r.body, 'status', r.status, 'created_at', r.created_at) AS item,
                r.created_at
            FROM reviews r
            JOIN products p ON p.id = r.product_id
            JOIN shops s ON s.id = r.shop_id
            JOIN users u ON u.id = r.customer_id
            ORDER BY r.created_at DESC LIMIT 200
         ) x",
    )
    .fetch_one(&state.pool)
    .await?;
    Ok(Json(json!({ "data": data })))
}

async fn admin_review_decision(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(review_id): Path<i64>,
    Json(input): Json<DecisionInput>,
) -> ApiResult<Json<Value>> {
    let actor = require_roles(&state, &headers, &["admin", "moderator"]).await?;
    let status = match input.action.as_str() {
        "approve" => "published",
        "reject" => "hidden",
        _ => return Err(bad("Unknown review action")),
    };
    let product_id = sqlx::query_scalar::<_, Option<i64>>(
        "UPDATE reviews SET status = $1 WHERE id = $2 RETURNING product_id",
    )
    .bind(status)
    .bind(review_id)
    .fetch_one(&state.pool)
    .await?
    .ok_or(ApiError::NotFound)?;
    refresh_product_rating(&state.pool, product_id).await?;
    audit_log(&state, actor.id, "review_decision", "review", Some(review_id),
              json!({ "action": input.action })).await;
    Ok(Json(json!({ "ok": true, "status": status })))
}

async fn admin_audit_logs(State(state): State<AppState>, headers: HeaderMap) -> ApiResult<Json<Value>> {
    let _user = require_roles(&state, &headers, &["admin"]).await?;
    let data = sqlx::query_scalar::<_, Value>(
        "SELECT COALESCE(jsonb_agg(item ORDER BY created_at DESC), '[]'::jsonb)
         FROM (
            SELECT jsonb_build_object(
                'id', a.id, 'actor_name', u.full_name, 'actor_email', u.email,
                'action', a.action, 'entity_type', a.entity_type,
                'entity_id', a.entity_id, 'details', a.details,
                'created_at', a.created_at) AS item, a.created_at
            FROM admin_audit_logs a JOIN users u ON u.id = a.actor_id
            ORDER BY a.created_at DESC LIMIT 200
         ) x",
    )
    .fetch_one(&state.pool)
    .await?;
    Ok(Json(json!({ "data": data })))
}


// ---------------------------------------------------------------------------
// Rating refresh, router and background worker
// ---------------------------------------------------------------------------

async fn refresh_product_rating(pool: &PgPool, product_id: i64) -> ApiResult<()> {
    let shop_id = sqlx::query_scalar::<_, i64>("SELECT shop_id FROM products WHERE id = $1")
        .bind(product_id)
        .fetch_optional(pool)
        .await?
        .ok_or(ApiError::NotFound)?;
    let mut conn = pool.acquire().await?;
    recompute_ratings_conn(&mut conn, product_id, shop_id).await
}

#[derive(Deserialize)]
struct NearQuery {
    lat: f64,
    lng: f64,
    radius_km: Option<f64>,
}

#[derive(Deserialize)]
struct LocationInput {
    latitude: f64,
    longitude: f64,
}

#[derive(Deserialize)]
struct PasswordInput {
    current_password: String,
    new_password: String,
}

fn check_location(lat: f64, lng: f64) -> ApiResult<()> {
    if !(-90.0..=90.0).contains(&lat) || !(-180.0..=180.0).contains(&lng) {
        return Err(bad("Invalid location"));
    }
    Ok(())
}

async fn shops_near(State(state): State<AppState>, Query(query): Query<NearQuery>) -> ApiResult<Json<Value>> {
    check_location(query.lat, query.lng)?;
    let data = sqlx::query_scalar::<_, Value>(
        "SELECT COALESCE(jsonb_agg(item ORDER BY distance_km), '[]'::jsonb)
         FROM (
            SELECT jsonb_build_object(
                'id', s.id, 'name', s.name, 'district', s.district, 'municipality', s.municipality,
                'distance_km', d.distance_km,
                'product_count', (SELECT COUNT(*) FROM products p WHERE p.shop_id = s.id
                                  AND p.status = 'active' AND p.moderation_status = 'approved')
            ) AS item, d.distance_km
            FROM shops s
            CROSS JOIN LATERAL (SELECT 6371 * acos(LEAST(1.0,
                cos(radians($1::float8)) * cos(radians(s.latitude)) * cos(radians(s.longitude) - radians($2::float8))
                + sin(radians($1::float8)) * sin(radians(s.latitude)))) AS distance_km) d
            WHERE s.status = 'active' AND s.vacation_mode = false
              AND s.latitude IS NOT NULL AND s.longitude IS NOT NULL AND d.distance_km <= $3
            ORDER BY d.distance_km LIMIT 50
         ) x",
    )
    .bind(query.lat)
    .bind(query.lng)
    .bind(query.radius_km.unwrap_or(10.0).clamp(1.0, 50.0))
    .fetch_one(&state.pool)
    .await?;
    Ok(Json(json!({ "data": data })))
}

async fn set_shop_location(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(input): Json<LocationInput>,
) -> ApiResult<Json<Value>> {
    let user = authenticate(&state, &headers).await?;
    let shop = seller_shop(&state, &user).await?;
    check_location(input.latitude, input.longitude)?;
    sqlx::query("UPDATE shops SET latitude = $1, longitude = $2 WHERE id = $3")
        .bind(input.latitude)
        .bind(input.longitude)
        .bind(shop.id)
        .execute(&state.pool)
        .await?;
    Ok(Json(json!({ "ok": true })))
}

async fn change_password(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(input): Json<PasswordInput>,
) -> ApiResult<Json<Value>> {
    let user = authenticate(&state, &headers).await?;
    if !verify_password(&input.current_password, &user.password_hash) {
        return Err(bad("Current password is not correct"));
    }
    if input.new_password.len() < 8 || input.new_password.len() > 128 {
        return Err(bad("Password must be 8 to 128 characters"));
    }
    sqlx::query("UPDATE users SET password_hash = $1 WHERE id = $2")
        .bind(hash_password(&input.new_password)?)
        .bind(user.id)
        .execute(&state.pool)
        .await?;
    Ok(Json(json!({ "ok": true })))
}

pub fn router() -> Router<AppState> {
    Router::new()
        // Catalog and discovery
        .route("/api/home", get(home))
        .route("/api/shops/near", get(shops_near))
        .route("/api/seller/location", put(set_shop_location))
        .route("/api/auth/password", post(change_password))
        .route("/api/products", get(list_products_v2))
        .route("/api/products/{id}", get(product_detail))
        .route("/api/products/{id}/reviews", get(list_reviews).post(create_review))
        .route("/api/reviews/{id}/helpful", post(helpful_review))
        .route("/api/reviews/{id}/report", post(report_review))
        .route("/api/products/{id}/questions", get(list_questions).post(create_question))
        // Customer account
        .route("/api/account/addresses", get(list_addresses).post(create_address))
        .route("/api/account/addresses/{id}", patch(update_address).delete(delete_address))
        .route("/api/cart", get(get_cart).put(replace_cart).delete(clear_cart))
        .route("/api/wishlist", get(list_wishlist))
        .route("/api/wishlist/{id}", post(add_wishlist).delete(remove_wishlist))
        .route("/api/notifications", get(list_notifications))
        .route("/api/notifications/read-all", post(read_all_notifications))
        .route("/api/notifications/{id}/read", post(read_notification))
        .route(
            "/api/notification-preferences",
            get(get_notification_prefs).patch(update_notification_prefs),
        )
        // Checkout and payments
        .route("/api/checkout/quote", post(checkout_quote))
        .route("/api/checkout", post(create_checkout))
        .route("/api/checkout/{checkout_id}/pay", post(pay_checkout))
        .route("/api/payments/{attempt_ref}", get(payment_detail_handler))
        .route("/api/payments/{attempt_ref}/verify", post(verify_payment_handler))
        .route("/api/payments/esewa/return/{attempt_ref}", get(esewa_return))
        .route("/api/payments/khalti/return/{attempt_ref}", get(khalti_return))
        // Customer orders, returns and disputes
        .route("/api/orders/{id}/timeline", get(order_timeline))
        .route("/api/orders/{id}/cancel", post(cancel_customer_order))
        .route("/api/orders/{id}/returns", post(create_return))
        .route("/api/returns", get(list_customer_returns))
        .route("/api/disputes", get(list_customer_disputes).post(create_dispute))
        .route("/api/disputes/{dispute_id}/messages", post(dispute_message))
        // Seller centre
        .route("/api/seller/dashboard", get(seller_dashboard))
        .route("/api/seller/onboarding", get(seller_onboarding).patch(update_seller_onboarding))
        .route("/api/seller/vacation", patch(seller_vacation))
        .route("/api/seller/orders/{id}/status", patch(seller_update_order_status))
        .route("/api/seller/returns", get(list_seller_returns))
        .route("/api/seller/returns/{return_id}/decision", post(return_decision))
        .route("/api/seller/disputes", get(list_seller_disputes))
        .route("/api/seller/products/{id}/detail", get(seller_product_detail))
        .route("/api/seller/products/{id}/images", put(replace_product_images))
        .route("/api/seller/products/{id}/variants", put(replace_product_variants))
        .route("/api/seller/inventory/adjust", post(seller_inventory_adjust))
        .route("/api/seller/inventory/movements", get(seller_inventory_movements))
        .route("/api/seller/coupons", get(list_seller_coupons).post(create_seller_coupon))
        .route("/api/seller/coupons/{id}", patch(update_seller_coupon).delete(delete_seller_coupon))
        .route("/api/seller/earnings", get(seller_earnings))
        .route("/api/seller/payout-requests", post(seller_payout_request))
        .route("/api/seller/reviews", get(seller_reviews))
        .route("/api/seller/reviews/{review_id}/reply", post(seller_review_reply))
        .route("/api/seller/flash-sales/{flash_sale_id}/items", post(seller_add_flash_sale_item))
        // Admin and staff
        .route("/api/admin/dashboard", get(admin_dashboard))
        .route("/api/admin/users", get(admin_users))
        .route("/api/admin/users/{user_id}", patch(admin_update_user))
        .route("/api/admin/sellers", get(admin_sellers))
        .route("/api/admin/sellers/{shop_id}/decision", post(admin_seller_decision))
        .route("/api/admin/products", get(admin_products))
        .route("/api/admin/products/{id}/decision", post(admin_product_decision))
        .route("/api/admin/categories", post(admin_create_category))
        .route("/api/admin/categories/{id}", patch(admin_update_category).delete(admin_delete_category))
        .route("/api/admin/orders", get(admin_orders))
        .route("/api/admin/orders/{id}/status", patch(admin_order_status))
        .route("/api/admin/payments", get(admin_payments))
        .route("/api/admin/refunds", get(admin_refunds))
        .route("/api/admin/refunds/{refund_id}/decision", post(admin_refund_decision))
        .route("/api/admin/returns", get(admin_returns))
        .route("/api/admin/disputes", get(admin_disputes))
        .route("/api/admin/disputes/{dispute_id}/decision", post(admin_dispute_decision))
        .route("/api/admin/payouts", get(admin_payouts))
        .route("/api/admin/payouts/{request_id}/decision", post(admin_payout_decision))
        .route("/api/admin/coupons", get(admin_platform_coupons).post(admin_create_platform_coupon))
        .route("/api/admin/coupons/{id}", patch(admin_update_coupon))
        .route("/api/admin/flash-sales", get(admin_flash_sales).post(admin_create_flash_sale))
        .route("/api/admin/flash-sales/{id}", patch(admin_update_flash_sale))
        .route("/api/admin/flash-sales/{flash_sale_id}/items", post(admin_add_flash_sale_item))
        .route("/api/admin/banners", get(admin_banners).post(admin_create_banner))
        .route("/api/admin/banners/{id}", patch(admin_update_banner).delete(admin_delete_banner))
        .route("/api/admin/delivery-rates", get(admin_delivery_rates).post(admin_create_delivery_rate))
        .route(
            "/api/admin/delivery-rates/{id}",
            patch(admin_update_delivery_rate).delete(admin_delete_delivery_rate),
        )
        .route("/api/admin/commission-rules", get(admin_commission_rules).post(admin_create_commission_rule))
        .route(
            "/api/admin/commission-rules/{id}",
            patch(admin_update_commission_rule).delete(admin_delete_commission_rule),
        )
        .route("/api/admin/reviews", get(admin_reviews))
        .route("/api/admin/reviews/{review_id}/decision", post(admin_review_decision))
        .route("/api/admin/audit-logs", get(admin_audit_logs))
}

pub fn spawn_worker(state: AppState) {
    tokio::spawn(async move {
        let mut ticker = tokio::time::interval(std::time::Duration::from_secs(60));
        loop {
            ticker.tick().await;
            if let Err(e) = worker_tick(&state).await {
                tracing::warn!("phase3 worker tick failed: {e:?}");
            }
        }
    });
}

async fn worker_tick(state: &AppState) -> ApiResult<()> {
    release_due_ledger(state).await?;
    expire_unpaid_checkouts(state).await?;
    process_email_outbox(state).await?;
    Ok(())
}

async fn release_due_ledger(state: &AppState) -> ApiResult<()> {
    let shop_ids = sqlx::query_scalar::<_, i64>(
        "UPDATE seller_ledger_entries
         SET status = 'available'
         WHERE status = 'pending_reserve'
           AND available_at IS NOT NULL AND available_at <= now()
         RETURNING shop_id",
    )
    .fetch_all(&state.pool)
    .await?;
    let unique: HashSet<i64> = shop_ids.into_iter().collect();
    for shop_id in unique {
        let mut conn = state.pool.acquire().await?;
        refresh_seller_balance_conn(&mut conn, shop_id).await?;
    }
    Ok(())
}

async fn expire_unpaid_checkouts(state: &AppState) -> ApiResult<()> {
    let checkout_ids = sqlx::query_scalar::<_, i64>(
        "SELECT id FROM checkout_groups
         WHERE payment_status = 'pending' AND expires_at IS NOT NULL AND expires_at < now()
         ORDER BY expires_at LIMIT 50",
    )
    .fetch_all(&state.pool)
    .await?;

    for checkout_id in checkout_ids {
        let mut tx = state.pool.begin().await?;
        let checkout = sqlx::query_as::<_, (i64, String)>(
            "SELECT customer_id, payment_status FROM checkout_groups WHERE id = $1 FOR UPDATE",
        )
        .bind(checkout_id)
        .fetch_optional(&mut *tx)
        .await?;
        let Some((customer_id, payment_status)) = checkout else {
            continue;
        };
        if payment_status != "pending" {
            continue;
        }

        let reservations = sqlx::query_as::<_, (i64, i64, Option<i64>, i32)>(
            "SELECT order_id, product_id, variant_id, quantity
             FROM stock_reservations
             WHERE checkout_id = $1 AND status = 'reserved' FOR UPDATE",
        )
        .bind(checkout_id)
        .fetch_all(&mut *tx)
        .await?;

        for (order_id, product_id, variant_id, quantity) in &reservations {
            if let Some(variant_id) = variant_id {
                sqlx::query("UPDATE product_variants SET stock = stock + $1 WHERE id = $2")
                    .bind(quantity)
                    .bind(variant_id)
                    .execute(&mut *tx)
                    .await?;
            } else {
                sqlx::query("UPDATE products SET stock = stock + $1 WHERE id = $2")
                    .bind(quantity)
                    .bind(product_id)
                    .execute(&mut *tx)
                    .await?;
            }
            let shop_id = sqlx::query_scalar::<_, i64>(
                "SELECT shop_id FROM products WHERE id = $1",
            )
            .bind(product_id)
            .fetch_one(&mut *tx)
            .await?;
            sqlx::query(
                "INSERT INTO inventory_movements
                    (shop_id, product_id, variant_id, delta, reason, reference_type, reference_id)
                 VALUES ($1, $2, $3, $4, 'payment_expired', 'order', $5)",
            )
            .bind(shop_id)
            .bind(product_id)
            .bind(variant_id)
            .bind(quantity)
            .bind(order_id)
            .execute(&mut *tx)
            .await?;
        }

        sqlx::query(
            "UPDATE stock_reservations SET status = 'expired'
             WHERE checkout_id = $1 AND status = 'reserved'",
        )
        .bind(checkout_id)
        .execute(&mut *tx)
        .await?;
        sqlx::query(
            "UPDATE payment_attempts SET status = 'expired'
             WHERE checkout_id = $1 AND status IN ('initiated', 'pending')",
        )
        .bind(checkout_id)
        .execute(&mut *tx)
        .await?;

        let order_ids = sqlx::query_scalar::<_, i64>(
            "UPDATE orders
             SET status = 'cancelled', payment_status = 'failed',
                 cancelled_at = now(), cancellation_reason = 'Payment window expired'
             WHERE checkout_id = $1 AND status = 'pending_payment'
             RETURNING id",
        )
        .bind(checkout_id)
        .fetch_all(&mut *tx)
        .await?;
        for order_id in &order_ids {
            sqlx::query("UPDATE shipments SET status = 'cancelled' WHERE order_id = $1")
                .bind(order_id)
                .execute(&mut *tx)
                .await?;
            order_event_conn(
                &mut tx,
                *order_id,
                None,
                "payment_expired",
                Some("pending_payment"),
                Some("cancelled"),
                "Payment was not completed within 30 minutes; reserved stock was released.",
            )
            .await?;
        }
        sqlx::query(
            "UPDATE checkout_groups SET payment_status = 'failed' WHERE id = $1",
        )
        .bind(checkout_id)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;

        notify_best_effort(
            state,
            customer_id,
            "payment_expired",
            "Payment window expired",
            "Your unpaid checkout expired and the reserved items were released. You can place the order again.",
            Some("/#/orders"),
        )
        .await;
    }
    Ok(())
}

async fn process_email_outbox(state: &AppState) -> ApiResult<()> {
    // Recover rows a crashed worker left in processing.
    sqlx::query(
        "UPDATE outbox_events SET status = 'pending'
         WHERE status = 'processing' AND updated_at < now() - interval '15 minutes'",
    )
    .execute(&state.pool)
    .await?;

    if !email_configured(state) {
        sqlx::query(
            "UPDATE outbox_events
             SET status = 'skipped', processed_at = now(),
                 last_error = 'Email is not configured'
             WHERE status = 'pending' AND channel = 'email'",
        )
        .execute(&state.pool)
        .await?;
        return Ok(());
    }

    let rows = sqlx::query_as::<_, (i64, Option<String>, Option<String>, Option<String>, i32)>(
        "SELECT id, recipient, subject, body, attempts FROM outbox_events
         WHERE status = 'pending' AND channel = 'email' AND next_attempt_at <= now()
         ORDER BY id LIMIT 50",
    )
    .fetch_all(&state.pool)
    .await?;

    for (id, recipient, subject, body, attempts) in rows {
        let claimed = sqlx::query(
            "UPDATE outbox_events SET status = 'processing', attempts = attempts + 1
             WHERE id = $1 AND status = 'pending'",
        )
        .bind(id)
        .execute(&state.pool)
        .await?;
        if claimed.rows_affected() == 0 {
            continue;
        }

        let result = send_email(
            state,
            recipient.as_deref().unwrap_or_default(),
            subject.as_deref().unwrap_or("Aruvaam update"),
            body.as_deref().unwrap_or_default(),
        )
        .await;

        match result {
            Ok(()) => {
                sqlx::query(
                    "UPDATE outbox_events
                     SET status = 'sent', processed_at = now(), last_error = NULL
                     WHERE id = $1",
                )
                .bind(id)
                .execute(&state.pool)
                .await?;
                let _ = sqlx::query(
                    "INSERT INTO notification_deliveries
                        (outbox_event_id, channel, recipient, status)
                     VALUES ($1, 'email', $2, 'sent')",
                )
                .bind(id)
                .bind(recipient.as_deref())
                .execute(&state.pool)
                .await;
            }
            Err(message) => {
                let exhausted = attempts + 1 >= 5;
                sqlx::query(
                    "UPDATE outbox_events
                     SET status = CASE WHEN $2 THEN 'failed' ELSE 'pending' END,
                         next_attempt_at = now() + make_interval(mins => LEAST(60, $3)),
                         last_error = $4,
                         processed_at = CASE WHEN $2 THEN now() ELSE processed_at END
                     WHERE id = $1",
                )
                .bind(id)
                .bind(exhausted)
                .bind((attempts + 1) * 5)
                .bind(&message)
                .execute(&state.pool)
                .await?;
                let _ = sqlx::query(
                    "INSERT INTO notification_deliveries
                        (outbox_event_id, channel, recipient, status, error)
                     VALUES ($1, 'email', $2, 'failed', $3)",
                )
                .bind(id)
                .bind(recipient.as_deref())
                .bind(&message)
                .execute(&state.pool)
                .await;
            }
        }
    }
    Ok(())
}

pub(crate) fn email_configured(state: &AppState) -> bool {
    state.config.email_api_key.is_some() || state.config.smtp_host.is_some()
}

/// Sends through the HTTPS email API when a key is set (some hosts block SMTP), otherwise SMTP.
pub(crate) async fn send_email(
    state: &AppState,
    recipient: &str,
    subject: &str,
    body: &str,
) -> Result<(), String> {
    if let Some(api_key) = &state.config.email_api_key {
        let response = reqwest::Client::new()
            .post(&state.config.email_api_url)
            .bearer_auth(api_key)
            .timeout(std::time::Duration::from_secs(20))
            .json(&json!({
                "from": state.config.smtp_from,
                "to": [recipient],
                "subject": subject,
                "text": body,
            }))
            .send()
            .await
            .map_err(|e| e.to_string())?;
        return if response.status().is_success() {
            Ok(())
        } else {
            Err(format!("email API answered {}", response.status()))
        };
    }
    let smtp_host = state
        .config
        .smtp_host
        .as_deref()
        .ok_or_else(|| "email is not configured".to_string())?;
    let from: Mailbox = state
        .config
        .smtp_from
        .parse()
        .map_err(|e| format!("invalid SMTP_FROM: {e}"))?;
    let to: Mailbox = recipient
        .parse()
        .map_err(|e| format!("invalid recipient: {e}"))?;
    let message = Message::builder()
        .from(from)
        .to(to)
        .subject(subject)
        .body(body.to_string())
        .map_err(|e| e.to_string())?;

    let mut builder = AsyncSmtpTransport::<Tokio1Executor>::relay(smtp_host)
        .map_err(|e| e.to_string())?
        .port(state.config.smtp_port);
    if let (Some(username), Some(password)) =
        (&state.config.smtp_username, &state.config.smtp_password)
    {
        builder = builder.credentials(Credentials::new(username.clone(), password.clone()));
    }
    builder
        .build()
        .send(message)
        .await
        .map(|_| ())
        .map_err(|e| e.to_string())
}
