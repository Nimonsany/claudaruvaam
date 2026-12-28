use axum::{
    routing::{get, patch, post, put},
    Router,
};
use axum::http::HeaderValue;
use tower_http::cors::{CorsLayer, Any};
use crate::db::AppState;
use crate::handlers::*;

pub fn create_router(state: AppState) -> Router {
    let origin: HeaderValue = state.config.frontend_url.parse().expect("FRONTEND_URL is not a valid origin");
    let cors = CorsLayer::new()
        .allow_origin(origin)
        .allow_methods(Any)
        .allow_headers(Any);

    Router::new()
        // Health
        .route("/health", get(health_check))
        .route("/api/health", get(health_check))

        // Auth
        .route("/api/auth/register", post(register))
        .route("/api/auth/login", post(login))

        // Products
        .route("/api/products", get(list_products))
        .route("/api/products/:id_or_slug", get(get_product))

        .route("/api/auth/me", get(me))

        // Seller
        .route("/api/seller", get(get_shop).post(create_shop))
        .route("/api/seller/products", get(my_products).post(create_product))
        .route("/api/seller/products/:id", put(update_product).delete(delete_product))
        .route("/api/seller/orders", get(seller_orders))
        .route("/api/seller/orders/:id/status", patch(update_order_status))

        // Orders
        .route("/api/orders", get(my_orders).post(checkout))
        .route("/api/orders/:id/cancel", post(cancel_order))

        // Categories
        .route("/api/categories", get(list_categories))

        .layer(cors)
        .with_state(state)
}
