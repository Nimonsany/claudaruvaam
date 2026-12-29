# Put Aruvaam online

One service serves both the website and the API. Pick one of the two ways.

## A. Render + Neon (no server to manage, free to try)

1. **Database:** sign up at https://neon.com, create a project in Singapore, open **Connect**,
   turn **Connection pooling** off and copy the connection string.
2. **App:** sign up at https://render.com with GitHub, then open
   https://render.com/deploy?repo=https://github.com/Nimonsany/claudaruvaam
3. Fill in:
   - `DATABASE_URL`: the Neon string
   - `ADMIN_EMAIL`, `ADMIN_PASSWORD`: your admin sign-in (use a long password)
   - `RESEND_API_KEY`, `SMTP_FROM`: for email, or leave empty for now
4. Deploy. The first build takes several minutes. Open the `https://….onrender.com` address it shows.

Free Render services sleep when idle, so the first visit afterwards is slow. Use a paid instance for a real shop.
Do not use Render's own free database: it expires after 30 days.

## B. Your own server (Ubuntu VPS with Docker)

1. Point your domain's DNS `A` record at the server.
2. Run:

```
git clone https://github.com/Nimonsany/claudaruvaam && cd claudaruvaam/deploy
cp .env.example .env && nano .env
docker compose -f docker-compose.prod.yml up -d --build
```

HTTPS is set up automatically. Back up the database regularly:
`docker compose -f docker-compose.prod.yml exec db pg_dump -U aruvaam aruvaam > backup.sql`

## Email (order updates and "Forgot password?")

Create a key at https://resend.com, verify your domain there, set `RESEND_API_KEY` and set `SMTP_FROM`
to an address on that domain, for example `Aruvaam <no-reply@aruvaam.com>`.
Any SMTP server works too (`SMTP_HOST` and friends), but free Render services block SMTP.

## Own domain on Render

In the service's **Settings → Custom Domains** add `www.aruvaam.com` and follow the DNS instructions.
Then set `PUBLIC_WEB_URL` and `PUBLIC_API_URL` to `https://www.aruvaam.com`.

## After it is online

- Sign in as admin and approve sellers.
- Android app: tap **Server address** and enter your `https://` address.
- eSewa and Khalti stay in test mode until you add your merchant keys (`ESEWA_ENV=live`,
  `ESEWA_PRODUCT_CODE`, `ESEWA_SECRET_KEY`, `KHALTI_ENV=live`, `KHALTI_SECRET_KEY`).
