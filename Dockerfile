# Production image: the API and the website in one service.
FROM rust:1-slim-bookworm AS builder
WORKDIR /app
COPY backend/Cargo.toml ./
COPY backend/migrations ./migrations
COPY backend/src ./src
RUN cargo build --release

FROM debian:bookworm-slim
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates \
    && rm -rf /var/lib/apt/lists/*
COPY --from=builder /app/target/release/aruvaam-backend /usr/local/bin/aruvaam-backend
COPY frontend /app/frontend
ENV FRONTEND_DIR=/app/frontend
USER 10001
EXPOSE 8080
CMD ["aruvaam-backend"]
