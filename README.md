# EcomAruvaam – Nepal Marketplace

Full-stack multi-vendor e-commerce platform for Nepal.

**Live design reference:** https://www.aruvaam.com

## Current Progress

The repository includes a Rust API, PostgreSQL schema/migrations, repeatable demo catalog,
and a responsive storefront. The marketplace MVP supports browsing and search, registration
and sign-in, a persistent browser cart, Cash on Delivery checkout, order history/cancellation,
and seller shop, product, and order management.

eSewa/Khalti, reviews, wishlist, saved addresses, image uploads, admin workflows, seller
analytics, email, and rate limiting are not part of this MVP.

## Tech Stack

| Layer          | Technology                          |
|----------------|-------------------------------------|
| Backend        | Rust + Axum                         |
| Primary DB     | PostgreSQL 16                       |
| Images         | Cloudinary                          |
| Frontend       | Static HTML, CSS, and JavaScript (no build step) |
| Auth           | JWT + Argon2                        |

## Quick Start

### 1. Start PostgreSQL
```bash
cd docker
docker compose up -d
```

### 2. Backend setup
```bash
cd backend
cp .env.example .env
# Edit .env if needed

# Set JWT_SECRET (32+ characters), e.g. with: openssl rand -hex 32

# Run the API (schema, categories, and demo catalog migrations run automatically)
cargo run
```

API will be available at: http://localhost:8080

### 3. Start the storefront
In another terminal, from the repository root:
```bash
python3 -m http.server 3000 --directory frontend
```

Open http://localhost:3000. The storefront expects the API at http://localhost:8080;
set `window.ARUVAAM_API_URL` before `app.js` in `frontend/index.html` to use another API URL.

### 4. Test endpoints
```bash
# Health
curl http://localhost:8080/health

# Register
curl -X POST http://localhost:8080/api/auth/register \
  -H "Content-Type: application/json" \
  -d '{"email":"test@aruvaam.com","password":"password123","full_name":"Test User"}'

# Login
curl -X POST http://localhost:8080/api/auth/login \
  -H "Content-Type: application/json" \
  -d '{"email":"test@aruvaam.com","password":"password123"}'

# Categories
curl http://localhost:8080/api/categories

# Products
curl http://localhost:8080/api/products
```

## Project Structure
```
aruvaam/
├── backend/                 # Rust Axum API
│   ├── migrations/          # SQL migrations
│   ├── src/
│   │   ├── config/
│   │   ├── db/
│   │   ├── models/
│   │   ├── handlers/
│   │   ├── routes/
│   │   ├── utils/
│   │   └── main.rs
│   ├── Cargo.toml
│   └── .env.example
├── frontend/                # Responsive static storefront
├── docker/
│   └── docker-compose.yml
└── README.md
```

## Environment Variables
See `backend/.env.example`

## License
Private – Aruvaam
