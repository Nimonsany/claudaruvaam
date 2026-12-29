# Phase 3 API map

Base URL default `http://localhost:8080`. Auth: `Authorization: Bearer <jwt>`
from `POST /api/auth/register|login`. Errors are JSON `{ "error": { "code": "...", "message": "..." } }`
with 400/401/403/404/409 as appropriate. Money fields are integer paisa.

## Public / catalog
- `GET /health`, `GET /api/categories`, `GET /api/shops`, `GET /api/shops/{id}`
- `GET /api/home` — banners, categories, flash sale + products, best sellers, new arrivals, top rated, shops
- `GET /api/products?q=&category_id=&category=&shop_id=&min_price_paisa=&max_price_paisa=&min_rating=&in_stock=&district=&discount=&sort=&page=&per_page=`
  (`sort`: relevance, newest, price_asc, price_desc, rating, best_selling)
- `GET /api/products/{id}` — images, variants, review summary, related
- `GET|POST /api/products/{id}/reviews` (POST needs a delivered `order_item_id`)
- `POST /api/reviews/{id}/helpful`, `POST /api/reviews/{id}/report`
- `GET|POST /api/products/{id}/questions`

## Customer
- `GET|POST /api/account/addresses`, `PATCH|DELETE /api/account/addresses/{id}`
- `GET|PUT|DELETE /api/cart` (PUT replaces: `{items:[{product_id,variant_id,quantity}]}`)
- `GET /api/wishlist`, `POST|DELETE /api/wishlist/{id}`
- `GET /api/notifications`, `POST /api/notifications/read-all`, `POST /api/notifications/{id}/read`
- `GET|PATCH /api/notification-preferences`
- `POST /api/checkout/quote` — per-seller delivery, coupon discount, totals
- `POST /api/checkout` — `{items, delivery|address_id, payment_method: cod|esewa|khalti, coupon_code, idempotency_key}`;
  returns `{checkout_id, orders, payment}` where `payment` is a signed eSewa
  form (`form_url` + `fields`) or Khalti `payment_url`
- `POST /api/checkout/{id}/pay` — restart online payment for a pending checkout
- `GET /api/payments/{attempt_ref}`, `POST /api/payments/{attempt_ref}/verify`
- `GET /api/payments/esewa/return/{attempt_ref}`, `GET /api/payments/khalti/return/{attempt_ref}`
  (provider callbacks; redirect to `/#/payment-result`)
- `GET /api/orders`, `GET /api/orders/{id}`, `GET /api/orders/{id}/timeline`
- `POST /api/orders/{id}/cancel`
- `POST /api/orders/{id}/returns`, `GET /api/returns`
- `GET|POST /api/disputes`, `POST /api/disputes/{id}/messages`

## Seller
- `GET|POST|PATCH /api/seller/shop`, `GET /api/seller/dashboard`
- `GET|PATCH /api/seller/onboarding`, `PATCH /api/seller/vacation`
- `GET|POST /api/seller/products`, `PATCH|DELETE /api/seller/products/{id}`
- `GET /api/seller/products/{id}/detail`, `PUT .../images`, `PUT .../variants`
- `POST /api/seller/inventory/adjust`, `GET /api/seller/inventory/movements`
- `GET /api/seller/orders`, `PATCH /api/seller/orders/{id}/status`
  (`confirmed → packed → shipped → out_for_delivery → delivered`, plus
  `failed_delivery`, `cancelled`; optional carrier/tracking_number)
- `GET /api/seller/returns`, `POST /api/seller/returns/{id}/decision`
  (`approve|reject|received|inspect`)
- `GET /api/seller/disputes`
- `GET|POST /api/seller/coupons`, `PATCH|DELETE /api/seller/coupons/{id}`
- `GET /api/seller/earnings`, `POST /api/seller/payout-requests`
- `GET /api/seller/reviews`, `POST /api/seller/reviews/{id}/reply`
- `POST /api/seller/flash-sales/{id}/items`

## Admin / staff
Roles: `admin` (all), `support`, `finance`, `moderator` (scoped per route).
- `GET /api/admin/dashboard`
- `GET /api/admin/users`, `PATCH /api/admin/users/{id}` (role/status)
- `GET /api/admin/sellers`, `POST /api/admin/sellers/{id}/decision` (`approve|reject|suspend|reactivate`)
- `GET /api/admin/products`, `POST /api/admin/products/{id}/decision` (`approve|reject|hide`)
- `POST /api/admin/categories`, `PATCH|DELETE /api/admin/categories/{id}`
- `GET /api/admin/orders`, `PATCH /api/admin/orders/{id}/status`
- `GET /api/admin/payments`
- `GET /api/admin/refunds`, `POST /api/admin/refunds/{id}/decision` (`approve|process|complete|reject`)
- `GET /api/admin/returns`
- `GET /api/admin/disputes`, `POST /api/admin/disputes/{id}/decision`
  (`under_review|resolve_refund|resolve_no_refund|close`)
- `GET /api/admin/payouts`, `POST /api/admin/payouts/{id}/decision` (`approve|paid|reject`)
- `GET|POST /api/admin/coupons`, `PATCH /api/admin/coupons/{id}`
- `GET|POST /api/admin/flash-sales`, `PATCH /api/admin/flash-sales/{id}`, `POST /api/admin/flash-sales/{id}/items`
- `GET|POST /api/admin/banners`, `PATCH|DELETE /api/admin/banners/{id}`
- `GET|POST /api/admin/delivery-rates`, `PATCH|DELETE /api/admin/delivery-rates/{id}`
- `GET|POST /api/admin/commission-rules`, `PATCH|DELETE /api/admin/commission-rules/{id}`
- `GET /api/admin/reviews`, `POST /api/admin/reviews/{id}/decision` (`approve|reject`)
- `GET /api/admin/audit-logs`
