use axum::extract::{Path, Query, State};
use sqlx::{Postgres, QueryBuilder};
use uuid::Uuid;
use crate::db::AppState;
use crate::models::{Product, ProductFilterQuery, ProductResponse, SellerProfile, SellerResponse};
use crate::utils::{ok, ApiResult, AppError};

pub async fn to_responses(state: &AppState, products: Vec<Product>) -> Result<Vec<ProductResponse>, AppError> {
    let ids: Vec<Uuid> = products.iter().map(|p| p.seller_id).collect();
    let sellers = sqlx::query_as::<_, SellerProfile>("SELECT * FROM seller_profiles WHERE id = ANY($1)")
        .bind(ids)
        .fetch_all(&state.db)
        .await?;

    Ok(products
        .into_iter()
        .map(|p| {
            let discount_percent = p.discount_percent();
            let seller = sellers.iter().find(|s| s.id == p.seller_id).cloned().map(SellerResponse::from);
            ProductResponse {
                id: p.id,
                title: p.title,
                slug: p.slug,
                description: p.description,
                short_description: p.short_description,
                price: p.price,
                compare_at_price: p.compare_at_price,
                discount_percent,
                stock: p.stock,
                images: p.images,
                is_active: p.is_active,
                is_featured: p.is_featured,
                rating: p.rating,
                total_reviews: p.total_reviews,
                total_sold: p.total_sold,
                seller,
                category_id: p.category_id,
                created_at: p.created_at,
            }
        })
        .collect())
}

/// Great-circle distance in km between the shop and the given point.
fn push_distance(q: &mut QueryBuilder<'_, Postgres>, lat: f64, lng: f64) {
    q.push("6371 * acos(LEAST(1.0, cos(radians(")
        .push_bind(lat)
        .push(")) * cos(radians(s.latitude::float8)) * cos(radians(s.longitude::float8) - radians(")
        .push_bind(lng)
        .push(")) + sin(radians(")
        .push_bind(lat)
        .push(")) * sin(radians(s.latitude::float8))))");
}

fn push_filters(q: &mut QueryBuilder<'_, Postgres>, f: &ProductFilterQuery) {
    q.push(" FROM products p JOIN seller_profiles s ON s.id = p.seller_id WHERE p.is_active AND s.is_active");
    if let Some(slug) = &f.category {
        q.push(" AND p.category_id IN (SELECT id FROM categories WHERE slug = ").push_bind(slug.clone()).push(")");
    }
    if let Some(seller) = f.seller {
        q.push(" AND p.seller_id = ").push_bind(seller);
    }
    if let Some(text) = f.search.as_deref().map(str::trim).filter(|t| !t.is_empty()) {
        q.push(" AND p.title ILIKE ").push_bind(format!("%{text}%"));
    }
    if let Some(min) = f.min_price {
        q.push(" AND p.price >= ").push_bind(min);
    }
    if let Some(max) = f.max_price {
        q.push(" AND p.price <= ").push_bind(max);
    }
    if f.featured == Some(true) {
        q.push(" AND p.is_featured");
    }
    if let (Some(lat), Some(lng)) = (f.lat, f.lng) {
        q.push(" AND ");
        push_distance(q, lat, lng);
        q.push(" <= ").push_bind(f.radius_km.unwrap_or(10.0).clamp(1.0, 50.0));
    }
}

pub async fn list_products(
    State(state): State<AppState>,
    Query(f): Query<ProductFilterQuery>,
) -> ApiResult<serde_json::Value> {
    let page = f.page.unwrap_or(1).clamp(1, 10_000);
    let per_page = f.per_page.unwrap_or(20).clamp(1, 50);

    let mut count = QueryBuilder::new("SELECT COUNT(*)");
    push_filters(&mut count, &f);
    let total: i64 = count.build_query_scalar().fetch_one(&state.db).await?;

    let mut q = QueryBuilder::new("SELECT p.*");
    push_filters(&mut q, &f);
    q.push(match f.sort.as_deref() {
        Some("price_asc") => " ORDER BY p.price ASC, p.id",
        Some("price_desc") => " ORDER BY p.price DESC, p.id",
        Some("popular") => " ORDER BY p.total_sold DESC, p.id",
        _ => " ORDER BY p.created_at DESC, p.id",
    });
    q.push(" LIMIT ").push_bind(i64::from(per_page));
    q.push(" OFFSET ").push_bind(i64::from((page - 1) * per_page));
    let products: Vec<Product> = q.build_query_as().fetch_all(&state.db).await?;

    let data = serde_json::json!({
        "products": to_responses(&state, products).await?,
        "meta": {
            "page": page,
            "per_page": per_page,
            "total": total,
            "total_pages": (total as f64 / f64::from(per_page)).ceil() as u32
        }
    });
    ok(data, "Products fetched successfully")
}

pub async fn get_product(
    State(state): State<AppState>,
    Path(id_or_slug): Path<String>,
) -> ApiResult<ProductResponse> {
    let product = sqlx::query_as::<_, Product>(
        "SELECT p.* FROM products p JOIN seller_profiles s ON s.id = p.seller_id
         WHERE (p.id::text = $1 OR p.slug = $1) AND p.is_active AND s.is_active",
    )
    .bind(id_or_slug)
    .fetch_optional(&state.db)
    .await?
    .ok_or_else(|| AppError::not_found("Product not found"))?;

    let response = to_responses(&state, vec![product]).await?.remove(0);
    ok(response, "Product fetched successfully")
}
