# Aruvaam Phase 2 Overlay

This is a downloadable overlay matching the repository layout documented in the
README: `backend/`, `frontend/`, and `docker/`. It was built from the public
README and live design preview because the individual repository source files
were not readable in the chat where Phase 1 was approved, and no repo zip was
attached.

**Merge warning:** diff this overlay against your current working tree before
copying files over it. Do not blindly overwrite working code you want to keep.
If you upload the current repo zip, this can be turned into an exact patch.

## What is implemented

- Step A: PostgreSQL schema for users, shops, categories, products,
  checkout groups, seller sub-orders, and order items. Money is integer paisa.
  Constraints, foreign keys, indexes, updated-at triggers, category seed, and
  opt-in demo catalog seed (`SEED_DEMO=true`, local only).
- Step B: Rust Axum API with Argon2 password hashing, JWT auth, customer and
  seller roles, shop ownership checks, product CRUD with soft archive, search,
  category filter, sorting, pagination, transactional multi-seller checkout,
  stock decrement with row locks, idempotent order creation, customer order
  cancellation with one-time stock restore, seller order status state machine,
  CORS allowlist, 1 MB body limit, and in-memory rate limiting
  (30/min auth, 300/min API per IP).
- Step C: Static storefront wired to the real API. No synthetic catalog in the
  frontend. Search, category chips, sorting, product modal, persistent cart
  with price and stock recheck, sign in and register, COD checkout, customer
  orders and cancellation, Seller Center with shop setup, product creation,
  archive, and seller order updates. Loading, empty, and error states included.
- Step D: Docker Compose for PostgreSQL, optional full profile with API and
  nginx web, backend Dockerfile, `.env.example`, and smoke-test commands below.

## Decisions applied from Phase 1 approval

- Keep Rust plus static frontend. No framework rewrite.
- Cash on Delivery only. eSewa, Khalti, reviews, wishlist, saved addresses,
  image uploads, admin, seller analytics, and email remain deferred.
- One checkout splits into one order per seller shop.
- Delivery fee is charged once per checkout on the first seller order,
  controlled by `DELIVERY_FEE_PAISA` (default 10000 = Rs 100).
- No Cloudinary dependency. `image_url` is a plain URL field until self-hosted
  upload storage is added.
- JWT is stored in `sessionStorage` in the static frontend. This is a known
  tradeoff for a separate-origin static app; all seller and product text is
  HTML-escaped in the frontend. Move to httpOnly refresh cookies when the
  frontend and API share a site.

## Files

- `backend/Cargo.toml`
- `backend/Dockerfile`
- `backend/.env.example`
- `backend/migrations/0001_init.sql`
- `backend/src/main.rs`
- `frontend/index.html`
- `frontend/styles.css`
- `frontend/app.js`
- `docker/docker-compose.yml`
- `.gitignore`

## Environment variables

Backend (`backend/.env`, copy from `.env.example`):

- `DATABASE_URL` required, for example
  `postgres://aruvaam:aruvaam_dev_password@localhost:5432/aruvaam`
- `JWT_SECRET` required, at least 32 characters
- `JWT_EXPIRY_HOURS` default `24`
- `HOST` default `0.0.0.0`
- `PORT` default `8080`
- `CORS_ORIGINS` default `http://localhost:3000`
- `DELIVERY_FEE_PAISA` default `10000`
- `SEED_DEMO` default `false`; set `true` only for local demo data
- `DEMO_SELLER_PASSWORD` used only when seeding the demo seller
- `RUST_LOG` default `info`

Frontend: set `window.ARUVAAM_API_URL` before `app.js` in
`frontend/index.html` if the API is not at `http://localhost:8080`.

## Run locally

```bash
cd docker
docker compose up -d db

cd ../backend
cp .env.example .env
# Edit .env: set a real JWT_SECRET. For local demo data set SEED_DEMO=true.
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
cargo run
```

In another terminal, from the repository root:

```bash
python3 -m http.server 3000 --directory frontend
```

Open http://localhost:3000

Full Docker profile:

```bash
cd docker
JWT_SECRET="$(openssl rand -hex 32)" SEED_DEMO=true docker compose --profile full up --build
```

## Smoke tests

```bash
curl http://localhost:8080/health
curl http://localhost:8080/api/categories
curl "http://localhost:8080/api/products?per_page=5"

curl -X POST http://localhost:8080/api/auth/register \
  -H "Content-Type: application/json" \
  -d '{"email":"test@aruvaam.com","password":"password123","full_name":"Test User"}'

curl -X POST http://localhost:8080/api/auth/login \
  -H "Content-Type: application/json" \
  -d '{"email":"test@aruvaam.com","password":"password123"}'
```

Demo seller after `SEED_DEMO=true`:
`demo-seller@aruvaam.com` with `DEMO_SELLER_PASSWORD`.

## API summary

- `GET /health`
- `POST /api/auth/register`, `POST /api/auth/login`, `GET /api/auth/me`
- `GET /api/categories`
- `GET /api/products?q=&category_id=&shop_id=&sort=&page=&per_page=`
- `GET /api/products/{id}`
- `GET /api/shops`, `GET /api/shops/{id}`
- `GET|POST|PATCH /api/seller/shop`
- `GET|POST /api/seller/products`
- `PATCH|DELETE /api/seller/products/{id}` (delete archives)
- `GET|POST /api/orders`
- `GET /api/orders/{id}`, `POST /api/orders/{id}/cancel`
- `GET /api/seller/orders?status=`, `PATCH /api/seller/orders/{id}`

## Verification status

Verified in the build environment: JavaScript syntax with `node --check`,
frontend element ID wiring, no mock or synthetic catalog strings in the
frontend, and static file serving.

Not verified there because Cargo, Docker, and PostgreSQL were unavailable in
that environment: Rust compilation, Clippy, unit tests, migration execution,
and live checkout against PostgreSQL. Run the commands above and paste any
compiler or migration output back for a fix pass.
