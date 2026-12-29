# Aruvaam Phase 3

Nepal-focused multi-seller marketplace: Rust (Axum + SQLx) API, PostgreSQL,
and a static storefront. Money is integer paisa everywhere.

## What Phase 3 adds

- Catalog: home sections (banners, flash sale, best sellers, top rated, new
  arrivals, shops), full-text + trigram search, filters, sorting, product
  detail with images, variants, verified reviews, Q&A, wishlist.
- Customer: saved addresses, server cart, notifications + preferences,
  checkout quote (per-seller delivery zones, coupons, free-delivery
  threshold), order timeline/tracking, cancellation, returns, disputes.
- Payments: Cash on Delivery, eSewa (signed form + status verification),
  Khalti (initiate + lookup). Online checkouts reserve stock for 30 minutes;
  the background worker expires unpaid checkouts and restores stock.
- Seller: onboarding documents, payout account, vacation mode, product
  images/variants, inventory ledger, coupons, flash-sale items, review
  replies, earnings ledger with reserve release, payout requests.
- Admin/staff RBAC (`admin`, `support`, `finance`, `moderator`): dashboard,
  users, seller approval, product moderation, orders, payments, refunds,
  returns, disputes, payouts, coupons, flash sales, banners, delivery
  rates, commission rules, review moderation, audit log.
- Worker (every 60s): releases due seller-ledger reserves, expires unpaid
  checkouts, sends queued email via SMTP with retry/backoff.
- Migrations `0002`–`0015` on top of the Phase 2 `0001` schema.
- Product photo uploads, forgot-password by email, English/Nepali interface.

**Putting it online: see [DEPLOY.md](DEPLOY.md).**

## Run locally

```bash
cd docker && docker compose up -d db
cd ../backend
cp .env.example .env   # set JWT_SECRET (32+ chars); optionally ADMIN_EMAIL/PASSWORD, SEED_DEMO=true
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
cargo run
```

Frontend, from the repository root:

```bash
python3 -m http.server 3000 --directory frontend
# open http://localhost:3000
```

Full Docker profile:

```bash
cd docker
JWT_SECRET="$(openssl rand -hex 32)" ADMIN_EMAIL=admin@aruvaam.com \
  ADMIN_PASSWORD='change-me-please' SEED_DEMO=true \
  docker compose --profile full up --build
```

## End-to-end check

With the API running and an admin bootstrapped via `ADMIN_EMAIL` /
`ADMIN_PASSWORD`:

```bash
ADMIN_EMAIL=admin@aruvaam.com ADMIN_PASSWORD='change-me-please' \
  python3 scripts/e2e_phase3.py
```

It registers a seller and customer, approves the shop and product, places a
COD checkout, walks the order to delivered, files and approves a return,
completes the refund, opens a dispute, and requests/approves/pays a seller
payout (skipping the payout leg with a clear message if the reserve period
has not elapsed). Online payment verification needs real eSewa/Khalti
sandbox credentials; the script checks that payment initiation returns a
signed eSewa form or a Khalti payment URL when configured.

## Notes and tradeoffs

- JWT is kept in `sessionStorage` by the static frontend (separate origin);
  all user text is HTML-escaped. Move to httpOnly refresh cookies when the
  frontend and API share a site.
- Refunds and payouts are recorded and state-machined in the API; the actual
  money movement for COD refunds and bank payouts happens outside the system
  and is confirmed by finance with a provider reference. eSewa/Khalti
  refunds likewise need the provider dashboard/API credentials of the
  merchant account.
- Product images are URLs; there is no upload storage yet.
- See `docs/API-PHASE3.md` for the route map and `backend/.env.example` for
  every environment variable.
