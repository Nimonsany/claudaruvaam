# EcomAruvaam – Nepal Marketplace

Full-stack multi-vendor e-commerce platform for Nepal.

**Live design reference:** https://www.aruvaam.com

## Current Progress

Not yet compiled or run end to end: run `cargo build` first.

Done: schema, auth (register, login, me), auth guard, product list with filters and near-me,
product detail, categories, seller shop and product management, Cash on Delivery checkout
(one order per shop), order history, cancel, seller order status, demo seed.

Remaining: Next.js frontend and Nepali UI, cart storage, eSewa and Khalti, reviews, wishlist,
addresses, image upload endpoint, admin APIs, seller analytics, email, rate limiting, tests.

## Tech Stack

| Layer          | Technology                          |
|----------------|-------------------------------------|
| Backend        | Rust + Axum                         |
| Primary DB     | PostgreSQL 16                       |
| Secondary DB   | MongoDB 7                           |
| Cache/Session  | Redis 7                             |
| Images         | Cloudinary                          |
| Frontend       | Next.js 15 + TypeScript + Tailwind (coming) |
| Auth           | JWT + Argon2                        |

## Quick Start

### 1. Start databases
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

# Run the API (migrations run automatically)
cargo run

# In another terminal, from the repo root: load demo data
docker exec -i aruvaam-postgres psql -U aruvaam -d aruvaam < backend/seeds/demo.sql
```

API will be available at: http://localhost:8080

### 3. Test endpoints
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
├── frontend/                # Next.js (to be built)
├── docker/
│   └── docker-compose.yml
└── README.md
```

## Environment Variables
See `backend/.env.example`

## License
Private – Aruvaam
