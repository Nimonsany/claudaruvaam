use serde::{Deserialize, Serialize};
use uuid::Uuid;
use chrono::{DateTime, Utc};
use rust_decimal::Decimal;

#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow)]
pub struct SellerProfile {
    pub id: Uuid,
    pub user_id: Uuid,
    pub shop_name: String,
    pub slug: String,
    pub description: Option<String>,
    pub logo_url: Option<String>,
    pub banner_url: Option<String>,
    pub address: Option<String>,
    pub city: Option<String>,
    pub district: Option<String>,
    pub latitude: Option<Decimal>,
    pub longitude: Option<Decimal>,
    pub phone: Option<String>,
    pub is_verified: bool,
    pub is_active: bool,
    pub rating: Option<Decimal>,
    pub total_reviews: i32,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Serialize)]
pub struct SellerResponse {
    pub id: Uuid,
    pub shop_name: String,
    pub slug: String,
    pub description: Option<String>,
    pub logo_url: Option<String>,
    pub city: Option<String>,
    pub is_verified: bool,
    pub rating: Option<Decimal>,
    pub total_reviews: i32,
}

impl From<SellerProfile> for SellerResponse {
    fn from(s: SellerProfile) -> Self {
        Self {
            id: s.id,
            shop_name: s.shop_name,
            slug: s.slug,
            description: s.description,
            logo_url: s.logo_url,
            city: s.city,
            is_verified: s.is_verified,
            rating: s.rating,
            total_reviews: s.total_reviews,
        }
    }
}

#[derive(Debug, Deserialize)]
pub struct CreateSellerRequest {
    pub shop_name: String,
    pub description: Option<String>,
    pub address: Option<String>,
    pub city: Option<String>,
    pub district: Option<String>,
    pub latitude: Option<f64>,
    pub longitude: Option<f64>,
    pub phone: Option<String>,
}
