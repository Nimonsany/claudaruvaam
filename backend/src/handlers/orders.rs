use std::collections::BTreeMap;
use axum::{extract::{Path, State}, Json};
use rust_decimal::Decimal;
use serde::Deserialize;
use sqlx::{PgConnection, PgPool};
use uuid::Uuid;
use crate::db::AppState;
use crate::handlers::seller::my_shop;
use crate::middleware::AuthUser;
use crate::models::{CreateOrderRequest, Order, OrderItem, OrderResponse, OrderStatus, PaymentMethod};
use crate::utils::{ok, ApiResult, AppError};

/// Placeholder rule: Rs. 100 per shop, free from Rs. 2,000.
fn shipping_fee(subtotal: Decimal) -> Decimal {
    if subtotal >= Decimal::from(2000) { Decimal::ZERO } else { Decimal::from(100) }
}

async fn with_items(db: &PgPool, o: Order) -> Result<OrderResponse, AppError> {
    let items = sqlx::query_as::<_, OrderItem>("SELECT * FROM order_items WHERE order_id = $1")
        .bind(o.id)
        .fetch_all(db)
        .await?;
    Ok(OrderResponse {
        id: o.id,
        order_number: o.order_number,
        status: o.status,
        payment_method: o.payment_method,
        payment_status: o.payment_status,
        subtotal: o.subtotal,
        shipping_fee: o.shipping_fee,
        total: o.total,
        shipping_name: o.shipping_name,
        shipping_phone: o.shipping_phone,
        shipping_address: o.shipping_address,
        shipping_city: o.shipping_city,
        items,
        created_at: o.created_at,
    })
}

struct Line {
    product_id: Uuid,
    title: String,
    image: Option<String>,
    quantity: i32,
    price: Decimal,
}

/// Creates one order per shop, so each seller can move their own order forward.
pub async fn checkout(
    State(state): State<AppState>,
    auth: AuthUser,
    Json(req): Json<CreateOrderRequest>,
) -> ApiResult<Vec<OrderResponse>> {
    if req.payment_method != PaymentMethod::Cod {
        return Err(AppError::bad("Only Cash on Delivery is available right now"));
    }
    if [&req.shipping_name, &req.shipping_phone, &req.shipping_address, &req.shipping_city]
        .iter()
        .any(|v| v.trim().is_empty())
    {
        return Err(AppError::bad("Name, phone, address and city are required"));
    }
    if req.items.is_empty() || req.items.len() > 50 {
        return Err(AppError::bad("Cart must have 1 to 50 items"));
    }

    // Merge duplicates. The sorted order also prevents deadlocks between checkouts.
    let mut wanted: BTreeMap<Uuid, i32> = BTreeMap::new();
    for item in &req.items {
        if !(1..=100).contains(&item.quantity) {
            return Err(AppError::bad("Quantity must be between 1 and 100"));
        }
        *wanted.entry(item.product_id).or_default() += item.quantity;
    }

    let mut tx = state.db.begin().await?;
    let mut by_seller: BTreeMap<Uuid, Vec<Line>> = BTreeMap::new();
    for (product_id, quantity) in wanted {
        // Price and stock come from the database, never from the client.
        let row: Option<(Uuid, String, Decimal, Option<String>)> = sqlx::query_as(
            "UPDATE products p SET stock = p.stock - $2, total_sold = p.total_sold + $2
             FROM seller_profiles s
             WHERE p.id = $1 AND s.id = p.seller_id AND p.is_active AND s.is_active AND p.stock >= $2
             RETURNING p.seller_id, p.title::text, p.price, p.images[1]",
        )
        .bind(product_id)
        .bind(quantity)
        .fetch_optional(&mut *tx)
        .await?;
        // Returning early drops the transaction, which rolls back earlier stock changes.
        let (seller_id, title, price, image) =
            row.ok_or_else(|| AppError::conflict("An item is unavailable or out of stock"))?;
        by_seller.entry(seller_id).or_default().push(Line { product_id, title, image, quantity, price });
    }

    let mut orders = Vec::new();
    for (seller_id, lines) in by_seller {
        let subtotal: Decimal = lines.iter().map(|l| l.price * Decimal::from(l.quantity)).sum();
        let fee = shipping_fee(subtotal);
        let number = format!("AR-{}", Uuid::new_v4().simple().to_string()[..12].to_uppercase());
        let order = sqlx::query_as::<_, Order>(
            "INSERT INTO orders (order_number, user_id, payment_method, subtotal, shipping_fee, total,
                shipping_name, shipping_phone, shipping_address, shipping_city, shipping_district, notes)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12) RETURNING *",
        )
        .bind(number)
        .bind(auth.id)
        .bind(&req.payment_method)
        .bind(subtotal)
        .bind(fee)
        .bind(subtotal + fee)
        .bind(&req.shipping_name)
        .bind(&req.shipping_phone)
        .bind(&req.shipping_address)
        .bind(&req.shipping_city)
        .bind(&req.shipping_district)
        .bind(&req.notes)
        .fetch_one(&mut *tx)
        .await?;

        for l in lines {
            sqlx::query(
                "INSERT INTO order_items (order_id, product_id, seller_id, product_title, product_image, quantity, unit_price, total_price)
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
            )
            .bind(order.id)
            .bind(l.product_id)
            .bind(seller_id)
            .bind(l.title)
            .bind(l.image)
            .bind(l.quantity)
            .bind(l.price)
            .bind(l.price * Decimal::from(l.quantity))
            .execute(&mut *tx)
            .await?;
        }
        orders.push(order);
    }
    tx.commit().await?;

    let mut out = Vec::new();
    for o in orders {
        out.push(with_items(&state.db, o).await?);
    }
    ok(out, "Order placed")
}

pub async fn my_orders(State(state): State<AppState>, auth: AuthUser) -> ApiResult<Vec<OrderResponse>> {
    let orders = sqlx::query_as::<_, Order>("SELECT * FROM orders WHERE user_id = $1 ORDER BY created_at DESC LIMIT 100")
        .bind(auth.id)
        .fetch_all(&state.db)
        .await?;
    let mut out = Vec::new();
    for o in orders {
        out.push(with_items(&state.db, o).await?);
    }
    ok(out, "Your orders")
}

async fn restock(tx: &mut PgConnection, order_id: Uuid) -> Result<(), sqlx::Error> {
    sqlx::query(
        "UPDATE products p SET stock = p.stock + i.quantity, total_sold = p.total_sold - i.quantity
         FROM order_items i WHERE i.order_id = $1 AND p.id = i.product_id",
    )
    .bind(order_id)
    .execute(tx)
    .await?;
    Ok(())
}

pub async fn cancel_order(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
) -> ApiResult<()> {
    let mut tx = state.db.begin().await?;
    let done = sqlx::query("UPDATE orders SET status = 'CANCELLED' WHERE id = $1 AND user_id = $2 AND status = 'PENDING'")
        .bind(id)
        .bind(auth.id)
        .execute(&mut *tx)
        .await?;
    if done.rows_affected() == 0 {
        return Err(AppError::conflict("Only your pending orders can be cancelled"));
    }
    restock(&mut tx, id).await?;
    tx.commit().await?;
    ok((), "Order cancelled")
}

pub async fn seller_orders(State(state): State<AppState>, auth: AuthUser) -> ApiResult<Vec<OrderResponse>> {
    let shop = my_shop(&state, &auth).await?;
    let orders = sqlx::query_as::<_, Order>(
        "SELECT * FROM orders o WHERE EXISTS (SELECT 1 FROM order_items i WHERE i.order_id = o.id AND i.seller_id = $1)
         ORDER BY o.created_at DESC LIMIT 100",
    )
    .bind(shop.id)
    .fetch_all(&state.db)
    .await?;
    let mut out = Vec::new();
    for o in orders {
        out.push(with_items(&state.db, o).await?);
    }
    ok(out, "Shop orders")
}

fn can_move(from: &OrderStatus, to: &OrderStatus) -> bool {
    use OrderStatus::*;
    matches!(
        (from, to),
        (Pending, Confirmed) | (Confirmed, Processing) | (Processing, Shipped)
            | (Shipped, Delivered) | (Pending, Cancelled) | (Confirmed, Cancelled)
    )
}

#[derive(Deserialize)]
pub struct StatusUpdate {
    status: OrderStatus,
}

pub async fn update_order_status(
    State(state): State<AppState>,
    auth: AuthUser,
    Path(id): Path<Uuid>,
    Json(req): Json<StatusUpdate>,
) -> ApiResult<()> {
    let shop = my_shop(&state, &auth).await?;
    let mut tx = state.db.begin().await?;
    let current: OrderStatus = sqlx::query_scalar(
        "SELECT o.status FROM orders o WHERE o.id = $1
           AND EXISTS (SELECT 1 FROM order_items i WHERE i.order_id = o.id AND i.seller_id = $2)
         FOR UPDATE",
    )
    .bind(id)
    .bind(shop.id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(|| AppError::not_found("Order not found"))?;

    if !can_move(&current, &req.status) {
        return Err(AppError::conflict("That status change is not allowed"));
    }
    sqlx::query(
        "UPDATE orders SET status = $2::order_status,
            payment_status = CASE WHEN $2::order_status = 'DELIVERED' AND payment_method = 'COD' THEN 'paid' ELSE payment_status END
         WHERE id = $1",
    )
    .bind(id)
    .bind(&req.status)
    .execute(&mut *tx)
    .await?;
    if req.status == OrderStatus::Cancelled {
        restock(&mut tx, id).await?;
    }
    tx.commit().await?;
    ok((), "Status updated")
}
