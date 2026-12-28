use serde::{Deserialize, Serialize};
use uuid::Uuid;
use chrono::{DateTime, Utc};
use rust_decimal::Decimal;
use super::SellerResponse;

#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow)]
pub struct Product {
    pub id: Uuid,
    pub seller_id: Uuid,
    pub category_id: Uuid,
    pub title: String,
    pub slug: String,
    pub description: Option<String>,
    pub short_description: Option<String>,
    pub price: Decimal,
    pub compare_at_price: Option<Decimal>, // original price for discount
    pub cost_price: Option<Decimal>,
    pub sku: Option<String>,
    pub stock: i32,
    pub images: Vec<String>, // array of Cloudinary URLs
    pub is_active: bool,
    pub is_featured: bool,
    pub rating: Option<Decimal>,
    pub total_reviews: i32,
    pub total_sold: i32,
    pub weight_grams: Option<i32>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Serialize)]
pub struct ProductResponse {
    pub id: Uuid,
    pub title: String,
    pub slug: String,
    pub description: Option<String>,
    pub short_description: Option<String>,
    pub price: Decimal,
    pub compare_at_price: Option<Decimal>,
    pub discount_percent: Option<i32>,
    pub stock: i32,
    pub images: Vec<String>,
    pub is_active: bool,
    pub is_featured: bool,
    pub rating: Option<Decimal>,
    pub total_reviews: i32,
    pub total_sold: i32,
    pub seller: Option<SellerResponse>,
    pub category_id: Uuid,
    pub created_at: DateTime<Utc>,
}

impl Product {
    pub fn discount_percent(&self) -> Option<i32> {
        if let Some(compare) = self.compare_at_price {
            if compare > self.price && compare > Decimal::ZERO {
                let disc = ((compare - self.price) / compare * Decimal::from(100)).round();
                return Some(disc.to_string().parse().unwrap_or(0));
            }
        }
        None
    }
}

#[derive(Debug, Deserialize)]
pub struct CreateProductRequest {
    pub category_id: Uuid,
    pub title: String,
    pub description: Option<String>,
    pub short_description: Option<String>,
    pub price: Decimal,
    pub compare_at_price: Option<Decimal>,
    pub stock: i32,
    pub images: Option<Vec<String>>,
    pub sku: Option<String>,
    pub is_featured: Option<bool>,
}

#[derive(Debug, Deserialize)]
pub struct UpdateProductRequest {
    pub title: Option<String>,
    pub description: Option<String>,
    pub short_description: Option<String>,
    pub price: Option<Decimal>,
    pub compare_at_price: Option<Decimal>,
    pub stock: Option<i32>,
    pub images: Option<Vec<String>>,
    pub is_active: Option<bool>,
    pub is_featured: Option<bool>,
}

#[derive(Debug, Deserialize)]
pub struct ProductFilterQuery {
    pub page: Option<u32>,
    pub per_page: Option<u32>,
    pub category: Option<String>,
    pub seller: Option<Uuid>,
    pub search: Option<String>,
    pub min_price: Option<Decimal>,
    pub max_price: Option<Decimal>,
    pub sort: Option<String>, // price_asc, price_desc, newest, popular
    pub featured: Option<bool>,
    pub lat: Option<f64>,
    pub lng: Option<f64>,
    pub radius_km: Option<f64>,
}
