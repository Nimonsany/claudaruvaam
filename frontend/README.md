# Aruvaam storefront

This is the no-build storefront for the Aruvaam marketplace MVP. It uses plain HTML, CSS,
and JavaScript so it can be served locally without a package install:

```bash
python3 -m http.server 3000 --directory frontend
```

The site consumes the Rust API at `http://localhost:8080/api`. Override the URL by setting
`window.ARUVAAM_API_URL` in `index.html` before `app.js`.

The browser cart is stored in local storage. Accounts, products, stock, and orders are stored
by the API in PostgreSQL. Checkout currently supports Cash on Delivery.
