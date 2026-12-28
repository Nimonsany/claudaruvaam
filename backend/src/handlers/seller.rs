use axum::{extract::{Path, State}, Json};
use rust_decimal::Decimal;
use uuid::Uuid;
use crate::db::AppState;
use crate::handlers::products::to_responses;
use crate::middleware::AuthUser;
use crate::models::{CreateProductRequest, CreateSellerRequest, Product, ProductResponse, SellerProfile, UpdateProductRequest};
use crate::utils::{generate_slug, ok, unique_slug, ApiResult, AppError};

pub async fn my_shop(state: &AppState, auth: &AuthUser) -> Result<SellerProfile, AppError> {
    sqlx::query_as::<_, SellerProfile>("SELECT * FROM seller_profiles WHERE user_id = $1 AND is_active")
        .bind(auth.id)
        .fetch_optional(&state.db)
        .await?
        .ok_or_else(|| AppError::forbidden("You need an active seller shop"))
}

pub async fn create_shop(
    State(state): State<AppState>,
    auth: AuthUser,
    Json(p): Json<CreateSellerRequest>,
) -> ApiResult<SellerProfile> {
    let name = p.shop_name.trim();
    if name.len() < 2 || name.len() > 100 {
        return Err(AppError::bad("Shop name must be 2 to 100 characters"));
    }
    // A shop location is required for "Shop Near You".
    let (Some(lat), Some(lng)) = (p.latitude, p.longitude) else {
        return Err(AppError::bad("Shop location (latitude and longitude) is required"));
    };
    if !(-90.0..=90.0).contains(&lat) || !(-180.0..=180.0).contains(&lng) {
        return Err(AppError::bad("Invalid location"));
    }

    let mut tx = state.db.begin().await?;
    let shop = sqlx::query_as::<_, SellerProfile>(
        "INSERT INTO seller_profiles (user_id, shop_name, slug, description, address, city, district, latitude, longitude, phone)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8::float8, $9::float8, $10)
         ON CONFLICT (user_id) DO NOTHING RETURNING *",
    )
    .bind(auth.id)
    .bind(name)
    .bind(unique_slug(&generate_slug(name)))
    .bind(p.description)
    .bind(p.address)
    .bind(p.city)
    .bind(p.district)
    .bind(lat)
    .bind(lng)
    .bind(p.phone)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(|| AppError::conflict("You already have a shop"))?;

    sqlx::query("UPDATE users SET role = 'SELLER' WHERE id = $1 AND role = 'CUSTOMER'")
        .bind(auth.id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    ok(shop, "Shop created")
}

pub async fn get_shop(State(state): State<AppState>, auth: AuthUser) -> ApiResult<SellerProfile> {
    ok(my_shop(&state, &auth).await?, "Your shop")
}

pub async fn my_products(State(state): State<AppState>, auth: AuthUser) -> ApiResult<Vec<ProductResponse>> {
    let shop = my_shop(&state, &auth).await?;
    let products = sqlx::query_as::<_, Product>(
        "SELECT * FROM products WHERE seller_id = $1 ORDER BY created_at DESC",
    )
    .bind(shop.id)
    .fetch_all(&state.db)
    .await?;
    ok(to_responses(&state, products).await?, "Your products")
}

fn check(title: Option<&str>, price: Option<Decimal>, stock: Option<i32>) -> Result<(), AppError> {
    if title.is_some_and(|t| t.trim().len() < 2 || t.len() > 500) {
        return Err(AppError::bad("Title must be 2 to 500 characters"));
    }
    if price.is_some_and(|p| p <= Decimal::ZERO || p > Decimal::from(10_000_000)) {
        return Err(AppError::bad("Price must be between 0 and 10,000,000"));
    }
    if stock.is_some_and(|s| s < 0) {
        return Err(AppError::bad("Stock cannot be negative"));
    }
    Ok(())
}

pub async fn create_product(
    State(state): State<AppState>,
    auth: AuthUser,
    Json(p): Json<CreateProductRequest>,
) -> ApiResult<ProductResponse> {
    let shop = my_shop(&state, &auth).await?;
    check(Some(&p.title), Some(p.price), Some(p.stock))?;
    let category_ok: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM categories WHERE id = $1 AND is_active)")
        .bind(p.category_id)
        .fetch_one(&state.db)
        .await?;
    if !category_ok {
        return Err(AppError::bad("Unknown category"));
    }
    // is_featured is left to admins.
    let product = sqlx::query_as::<_, Product>(
        "INSERT INTO products (seller_id, category_id, title, slug, description, short_description, price, compare_at_price, stock, images, sku)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11) RETURNING *",
    )
    .bind(shop.id)
    .bind(p.category_id)
    .bind(p.title.trim())
    .bind(unique_slug(&generate_slug(&p.title)))
    .bind(p.description)
    .bind(p.short_description)
    .bind(p.price)
    .bind(p.compare_at_price)
    .bind(p.stock)
    .bind(p.images.unwrap_or_default())
    .bind(p.sku)
    .fetch_one(&state.db)
    .await?;
    ok(to_responses(&state, vec![product]).await?.remove(0), "Product created")
}

pub async fn update_product(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
    Json(p): Json<UpdateProductRequest>,
) -> ApiResult<ProductResponse> {
    let shop = my_shop(&state, &auth).await?;
    check(p.title.as_deref(), p.price, p.stock)?;
    let product = sqlx::query_as::<_, Product>(
        "UPDATE products SET
            title = COALESCE($3, title),
            description = COALESCE($4, description),
            short_description = COALESCE($5, short_description),
            price = COALESCE($6, price),
            compare_at_price = COALESCE($7, compare_at_price),
            stock = COALESCE($8, stock),
            images = COALESCE($9, images),
            is_active = COALESCE($10, is_active)
         WHERE id = $1 AND seller_id = $2 RETURNING *",
    )
    .bind(id)
    .bind(shop.id)
    .bind(p.title)
    .bind(p.description)
    .bind(p.short_description)
    .bind(p.price)
    .bind(p.compare_at_price)
    .bind(p.stock)
    .bind(p.images)
    .bind(p.is_active)
    .fetch_optional(&state.db)
    .await?
    .ok_or_else(|| AppError::not_found("Product not found"))?;
    ok(to_responses(&state, vec![product]).await?.remove(0), "Product updated")
}

/// Soft delete, because past orders still point at the product.
pub async fn delete_product(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
) -> ApiResult<()> {
    let shop = my_shop(&state, &auth).await?;
    let done = sqlx::query("UPDATE products SET is_active = false WHERE id = $1 AND seller_id = $2")
        .bind(id)
        .bind(shop.id)
        .execute(&state.db)
        .await?;
    if done.rows_affected() == 0 {
        return Err(AppError::not_found("Product not found"));
    }
    ok((), "Product removed")
}
