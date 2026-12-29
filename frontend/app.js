"use strict";

const API = String(window.ARUVAAM_API_URL || "http://localhost:8080").replace(/\/$/, "");
const $ = (selector) => document.querySelector(selector);

const state = {
  token: sessionStorage.getItem("aruvaam_token") || "",
  user: JSON.parse(sessionStorage.getItem("aruvaam_user") || "null"),
  cart: JSON.parse(localStorage.getItem("aruvaam_cart") || "[]"),
  categories: [],
  products: [],
  activeCategory: null,
  query: "",
  sort: "newest",
  authMode: "login",
  checkoutKey: null,
  sellerShop: null,
};

function escapeHtml(value) {
  return String(value ?? "")
    .replaceAll("&", "&amp;")
    .replaceAll("<", "&lt;")
    .replaceAll(">", "&gt;")
    .replaceAll('"', "&quot;")
    .replaceAll("'", "&#039;");
}

function formatRs(paisa) {
  const rupees = Number(paisa || 0) / 100;
  const text = rupees.toLocaleString("en-IN", {
    minimumFractionDigits: Number(paisa) % 100 === 0 ? 0 : 2,
    maximumFractionDigits: 2,
  });
  return "Rs " + text;
}

// Uploaded photos are stored as paths on the API server; other images are full links.
function imageSrc(url) {
  return String(url).startsWith("/api/uploads/") ? API + url : url;
}

// Shrinks a camera photo to a JPEG the server accepts (under 1 MB).
async function shrinkPhoto(file) {
  const bitmap = await createImageBitmap(file).catch(() => { throw new Error("Could not read that photo"); });
  for (const side of [1200, 900, 600]) {
    const scale = Math.min(1, side / Math.max(bitmap.width, bitmap.height));
    const canvas = document.createElement("canvas");
    canvas.width = Math.max(1, Math.round(bitmap.width * scale));
    canvas.height = Math.max(1, Math.round(bitmap.height * scale));
    const context = canvas.getContext("2d");
    context.fillStyle = "#fff";
    context.fillRect(0, 0, canvas.width, canvas.height);
    context.drawImage(bitmap, 0, 0, canvas.width, canvas.height);
    const blob = await new Promise((resolve) => canvas.toBlob(resolve, "image/jpeg", 0.85));
    if (blob && blob.size <= 1000000) return blob;
  }
  throw new Error("Could not read that photo");
}

async function uploadPhoto(file) {
  const blob = await shrinkPhoto(file);
  const response = await fetch(API + "/api/uploads", {
    method: "POST",
    headers: { "Content-Type": blob.type, Authorization: "Bearer " + state.token },
    body: blob,
  });
  const data = await response.json().catch(() => ({}));
  if (!response.ok) throw new Error((data.error && data.error.message) || "Request failed");
  return data.url;
}

async function api(path, options = {}) {
  const headers = { ...(options.headers || {}) };
  if (options.body !== undefined) headers["Content-Type"] = "application/json";
  if (state.token) headers.Authorization = "Bearer " + state.token;
  let response;
  try {
    response = await fetch(API + path, {
      method: options.method || "GET",
      headers,
      body: options.body !== undefined ? JSON.stringify(options.body) : undefined,
    });
  } catch (_) {
    const err = new Error("Cannot reach the Aruvaam API. Check that the backend is running.");
    err.status = 0;
    throw err;
  }
  const data = await response.json().catch(() => ({}));
  if (!response.ok) {
    const err = new Error((data.error && data.error.message) || "Request failed");
    err.status = response.status;
    if (response.status === 401 && state.token) clearSession();
    throw err;
  }
  return data;
}

let toastTimer = null;
function toast(message) {
  const el = $("#toast");
  el.textContent = message;
  el.hidden = false;
  clearTimeout(toastTimer);
  toastTimer = setTimeout(() => { el.hidden = true; }, 3400);
}

function setState(id, message) {
  const el = $(id);
  if (!message) {
    el.hidden = true;
    el.innerHTML = "";
    return;
  }
  el.hidden = false;
  el.innerHTML = message;
}

function saveCart() {
  localStorage.setItem("aruvaam_cart", JSON.stringify(state.cart));
  updateCartCount();
}

function updateCartCount() {
  $("#cart-count").textContent = state.cart.reduce((sum, item) => sum + item.quantity, 0);
}

function updateAccountUI() {
  if (state.user) {
    $("#account-greeting").textContent = "Hello, " + state.user.full_name.split(" ")[0];
    $("#account-action").textContent = "Account";
    $("#logout-btn").hidden = false;
    $("#admin-btn").hidden = !["admin", "support", "finance", "moderator"].includes(state.user.role);
  } else {
    $("#account-greeting").textContent = "Hello, shopper";
    $("#account-action").textContent = "Sign in";
    $("#logout-btn").hidden = true;
    $("#admin-btn").hidden = true;
  }
}

function clearSession() {
  state.token = "";
  state.user = null;
  sessionStorage.removeItem("aruvaam_token");
  sessionStorage.removeItem("aruvaam_user");
  updateAccountUI();
}

function saveSession(data) {
  state.token = data.token;
  state.user = data.user;
  sessionStorage.setItem("aruvaam_token", data.token);
  sessionStorage.setItem("aruvaam_user", JSON.stringify(data.user));
  updateAccountUI();
}

function navigate(view) {
  const target = view === "home" ? "#/" : "#/" + view;
  if (location.hash === target) renderRoute();
  else location.hash = target;
}

function showView(view) {
  document.querySelectorAll(".view").forEach((el) => { el.hidden = true; });
  const el = $("#view-" + view) || $("#view-home");
  el.hidden = false;
  window.scrollTo({ top: 0, behavior: "smooth" });
}

function renderRoute() {
  const route = location.hash.replace(/^#\/?/, "") || "home";
  if (window.renderPhase3Route && window.renderPhase3Route(route)) return;
  if (route === "cart") {
    showView("cart");
    renderCart();
  } else if (route === "checkout") {
    if (!state.user) { navigate("auth"); toast("Sign in to checkout"); return; }
    if (!state.cart.length) { navigate("cart"); toast("Your cart is empty"); return; }
    showView("checkout");
    renderCheckoutSummary();
  } else if (route === "auth") {
    showView("auth");
  } else if (route === "orders") {
    if (!state.user) { navigate("auth"); toast("Sign in to see your orders"); return; }
    showView("orders");
    loadOrders();
  } else if (route === "seller") {
    if (!state.user) { navigate("auth"); toast("Sign in to open Seller Center"); return; }
    showView("seller");
    loadSeller();
  } else {
    showView("home");
  }
}

async function loadCategories() {
  try {
    const data = await api("/api/categories");
    state.categories = data.data || [];
  } catch (_) {
    state.categories = [];
  }
  const chips = ['<button class="chip' + (state.activeCategory === null ? " active" : "") +
    '" type="button" data-category="">All</button>'];
  for (const category of state.categories) {
    chips.push('<button class="chip' + (state.activeCategory === category.id ? " active" : "") +
      '" type="button" data-category="' + category.id + '">' +
      escapeHtml(category.name) + "</button>");
  }
  $("#category-chips").innerHTML = chips.join("");
  $("#product-category").innerHTML = state.categories.map((category) =>
    '<option value="' + category.id + '">' + escapeHtml(category.name) + "</option>"
  ).join("");
}

function mediaHtml(product, className) {
  if (product.image_url) {
    return '<div class="' + className + '"><img src="' + escapeHtml(imageSrc(product.image_url)) +
      '" alt="' + escapeHtml(product.name) + '" loading="lazy"></div>';
  }
  const initial = escapeHtml((product.name || "A").trim().charAt(0).toUpperCase() || "A");
  return '<div class="' + className + '" aria-hidden="true">' + initial + "</div>";
}

function productCard(product) {
  const stock = product.stock <= 0
    ? '<span class="stock-low">Out of stock</span>'
    : product.stock <= 5
      ? '<span class="stock-low">Only ' + product.stock + " left</span>"
      : '<span class="muted">In stock</span>';
  return '<article class="product-card">' + mediaHtml(product, "product-media") +
    '<div class="product-body">' +
      '<span class="muted small">' +
        (product.shop_name ? '<a href="#/shop/' + Number(product.shop_id) + '" data-no-translate>' + escapeHtml(product.shop_name) + "</a>" : "<span>Aruvaam seller</span>") +
        " · <span>" + escapeHtml(product.category_name || "") + "</span></span>" +
      "<h3 data-no-translate>" + escapeHtml(product.name) + "</h3>" +
      '<div class="price">' + formatRs(product.price_paisa) + "</div>" +
      (product.rating_count ? '<div class="muted small">★ ' + Number(product.rating_avg || 0).toFixed(1) + " (" + product.rating_count + ")</div>" : "") +
      "<div>" + stock + "</div>" +
      '<div style="margin-top:auto;display:flex;gap:8px;flex-wrap:wrap">' +
        '<button class="secondary" type="button" data-action="details" data-id="' + product.id + '">Details</button>' +
        '<button class="secondary" type="button" data-action="wishlist" data-id="' + product.id + '">♡ Save</button>' +
        '<button class="primary" type="button" data-action="add" data-id="' + product.id + '"' +
          (product.stock <= 0 ? " disabled" : "") + ">Add to cart</button>" +
      "</div>" +
    "</div></article>";
}

async function loadProducts() {
  setState("#products-state", "Loading products...");
  $("#product-grid").innerHTML = "";
  const params = new URLSearchParams({ per_page: "48", sort: state.sort });
  if (state.query) params.set("q", state.query);
  if (state.activeCategory) params.set("category_id", String(state.activeCategory));
  if (state.district) params.set("district", state.district);
  try {
    const data = await api("/api/products?" + params.toString());
    state.products = data.data || [];
    $("#products-meta").textContent = data.total + " product" + (data.total === 1 ? "" : "s");
    $("#products-title").textContent = state.query
      ? 'Results for "' + state.query + '"'
      : "Products";
    if (!state.products.length) {
      setState("#products-state",
        "<strong>No products found.</strong><br>Try another search, or seed the demo catalog locally with SEED_DEMO=true.");
      return;
    }
    setState("#products-state", "");
    $("#product-grid").innerHTML = state.products.map(productCard).join("");
  } catch (err) {
    $("#products-meta").textContent = "";
    setState("#products-state",
      "<strong>Could not load products.</strong><br>" + escapeHtml(err.message) +
      '<br><br><button class="secondary" type="button" data-action="retry-products">Retry</button>');
  }
}

async function openProduct(id) {
  let product = state.products.find((p) => p.id === id);
  try {
    product = await api("/api/products/" + id);
  } catch (err) {
    if (!product) { toast(err.message); return; }
  }
  $("#modal-content").innerHTML = mediaHtml(product, "modal-media") +
    '<p class="muted">' + escapeHtml(product.shop_name || "") + " · " +
      escapeHtml(product.category_name || "") + "</p>" +
    '<h2 id="modal-title" data-no-translate>' + escapeHtml(product.name) + "</h2>" +
    '<div class="price">' + formatRs(product.price_paisa) + "</div>" +
    "<p>" + escapeHtml(product.description || "No description provided.") + "</p>" +
    '<p class="muted">' + (product.stock > 0 ? product.stock + " in stock" : "Out of stock") + "</p>" +
    '<button class="primary" type="button" data-action="add" data-id="' + product.id + '"' +
      (product.stock <= 0 ? " disabled" : "") + ">Add to cart</button>";
  $("#product-modal").hidden = false;
  if (!state.products.some((p) => p.id === product.id)) state.products.push(product);
}

function closeModal() { $("#product-modal").hidden = true; }

function addToCart(product, quantity = 1) {
  const variantId = product.variant_id || null;
  const existing = state.cart.find((item) => item.product_id === product.id && (item.variant_id || null) === variantId);
  if (existing) {
    existing.quantity = Math.min(99, existing.quantity + quantity);
    existing.name = product.name;
    existing.price_paisa = product.price_paisa;
    existing.shop_name = product.shop_name || existing.shop_name || "";
  } else {
    state.cart.push({
      product_id: product.id,
      variant_id: variantId,
      variant_name: product.variant_name || "",
      quantity,
      name: product.name,
      price_paisa: product.price_paisa,
      shop_name: product.shop_name || "",
    });
  }
  saveCart();
  toast(product.name + " added to cart");
}

function cartSubtotal() {
  return state.cart.reduce((sum, item) => sum + item.price_paisa * item.quantity, 0);
}

async function refreshCartSnapshots() {
  const results = await Promise.allSettled(
    state.cart.map((item) => api("/api/products/" + item.product_id))
  );
  let changed = false;
  const kept = [];
  results.forEach((result, index) => {
    const item = state.cart[index];
    if (result.status === "fulfilled") {
      item.name = result.value.name;
      item.price_paisa = result.value.price_paisa;
      item.shop_name = result.value.shop_name || "";
      item.stock = result.value.stock;
      kept.push(item);
    } else if (result.reason && result.reason.status === 404) {
      changed = true;
    } else {
      kept.push(item);
    }
  });
  if (changed) {
    state.cart = kept;
    saveCart();
    toast("Unavailable items were removed from your cart");
  }
}

async function renderCart() {
  if (!state.cart.length) {
    setState("#cart-state", '<strong>Your cart is empty.</strong><br><br>' +
      '<button class="primary" type="button" data-action="go-home">Browse products</button>');
    $("#cart-items").innerHTML = "";
    $("#cart-subtotal").textContent = formatRs(0);
    $("#checkout-btn").disabled = true;
    return;
  }
  setState("#cart-state", "Checking latest prices and stock...");
  await refreshCartSnapshots();
  if (!state.cart.length) { renderCart(); return; }
  setState("#cart-state", "");
  $("#checkout-btn").disabled = !state.cart.length;
  $("#cart-items").innerHTML = state.cart.map((item) =>
    '<div class="cart-line"><div>' +
      "<strong data-no-translate>" + escapeHtml(item.name) + "</strong>" +
      '<div class="muted small" data-no-translate>' + escapeHtml(item.shop_name || "") + "</div>" +
      '<div class="price" style="font-size:17px">' + formatRs(item.price_paisa) + "</div>" +
      (item.stock !== undefined && item.stock < item.quantity
        ? '<div class="stock-low">Only ' + item.stock + " in stock</div>" : "") +
    "</div><div>" +
      '<div class="qty">' +
        '<button type="button" data-action="qty-dec" data-id="' + item.product_id + '" aria-label="Decrease quantity">-</button>' +
        "<strong>" + item.quantity + "</strong>" +
        '<button type="button" data-action="qty-inc" data-id="' + item.product_id + '" aria-label="Increase quantity">+</button>' +
      "</div>" +
      '<div style="text-align:right;margin-top:8px"><strong>' +
        formatRs(item.price_paisa * item.quantity) + "</strong></div>" +
      '<button class="link-btn" type="button" data-action="remove" data-id="' + item.product_id + '">Remove</button>' +
    "</div></div>"
  ).join("");
  $("#cart-subtotal").textContent = formatRs(cartSubtotal());
}

function renderCheckoutSummary() {
  const lines = state.cart.map((item) =>
    '<div class="row"><span data-no-translate>' + escapeHtml(item.name) + " x " + item.quantity +
    "</span><strong>" + formatRs(item.price_paisa * item.quantity) + "</strong></div>"
  ).join("");
  $("#checkout-summary").innerHTML = lines +
    '<div class="row"><span>Subtotal</span><strong>' + formatRs(cartSubtotal()) + "</strong></div>" +
    '<div class="row"><span>Delivery</span><span>Added by server, once per checkout</span></div>';
  if (state.user) {
    if (!$("#co-name").value) $("#co-name").value = state.user.full_name || "";
    if (!$("#co-phone").value && state.user.phone) $("#co-phone").value = state.user.phone;
  }
}

function newIdempotencyKey() {
  if (window.crypto && crypto.randomUUID) return crypto.randomUUID();
  return "checkout-" + Date.now() + "-" + Math.random().toString(16).slice(2);
}

async function placeOrder(event) {
  event.preventDefault();
  const button = $("#place-order-btn");
  const errorEl = $("#checkout-error");
  errorEl.hidden = true;
  button.disabled = true;
  button.textContent = "Placing order...";
  if (!state.checkoutKey) state.checkoutKey = newIdempotencyKey();
  try {
    const paymentMethod = (document.querySelector('input[name="payment"]:checked') || {}).value || "cod";
    const data = await api("/api/checkout", {
      method: "POST",
      body: {
        items: state.cart.map((item) => ({
          product_id: item.product_id,
          variant_id: item.variant_id || null,
          quantity: item.quantity,
        })),
        delivery: {
          full_name: $("#co-name").value,
          phone: $("#co-phone").value,
          district: $("#co-district").value,
          municipality: $("#co-municipality").value,
          street_address: $("#co-street").value,
          landmark: $("#co-landmark").value || null,
        },
        idempotency_key: state.checkoutKey,
        payment_method: paymentMethod,
        coupon_code: $("#co-coupon").value.trim() || null,
      },
    });
    state.cart = [];
    state.checkoutKey = null;
    saveCart();
    if (data.payment && window.startOnlinePayment) { window.startOnlinePayment(data.payment); return; }
    if (data.payment_error) toast("Order reserved, but payment could not start. Use Pay now on your order.");
    else toast("Order placed. " + data.orders.length + " seller order" + (data.orders.length === 1 ? "" : "s") + " created.");
    navigate("orders");
  } catch (err) {
    errorEl.textContent = err.message;
    errorEl.hidden = false;
  } finally {
    button.disabled = false;
    button.textContent = "Place order";
  }
}

function setAuthMode(mode) {
  state.authMode = mode;
  const register = mode === "register";
  $("#auth-title").textContent = register ? "Create account" : "Sign in";
  $("#auth-submit").textContent = register ? "Create account" : "Sign in";
  $("#auth-toggle").textContent = register
    ? "Already have an account? Sign in"
    : "New to Aruvaam? Create account";
  $("#auth-name-wrap").hidden = !register;
  $("#auth-type-wrap").hidden = !register;
  $("#auth-name").required = register;
  $("#auth-password").autocomplete = register ? "new-password" : "current-password";
  $("#auth-error").hidden = true;
}

async function submitAuth(event) {
  event.preventDefault();
  const errorEl = $("#auth-error");
  const button = $("#auth-submit");
  errorEl.hidden = true;
  button.disabled = true;
  try {
    const body = {
      email: $("#auth-email").value,
      password: $("#auth-password").value,
    };
    let data;
    if (state.authMode === "register") {
      body.full_name = $("#auth-name").value;
      body.account_type = $("#auth-type").value;
      data = await api("/api/auth/register", { method: "POST", body });
    } else {
      data = await api("/api/auth/login", { method: "POST", body });
    }
    saveSession(data);
    toast("Welcome, " + data.user.full_name.split(" ")[0]);
    navigate(data.user.role === "seller" ? "seller" : "home");
  } catch (err) {
    errorEl.textContent = err.message;
    errorEl.hidden = false;
  } finally {
    button.disabled = false;
  }
}

function orderCard(order, sellerMode) {
  const items = (order.items || []).map((item) =>
    "<li data-no-translate>" + escapeHtml(item.product_name) + " x " + item.quantity +
    " - " + formatRs(item.line_total_paisa) + "</li>"
  ).join("");
  const date = new Date(order.created_at).toLocaleString();
  let actions = "";
  if (!sellerMode) {
    actions = '<div class="actions"><button class="secondary" type="button" data-action="timeline" data-id="' + order.id + '">Track</button>';
    if (order.status === "pending_payment") actions += '<button class="primary" type="button" data-action="pay-order" data-id="' + order.checkout_id + '">Pay now</button>';
    if (["pending_payment", "pending", "confirmed"].includes(order.status)) actions += '<button class="danger-outline" type="button" data-action="cancel-order" data-id="' + order.id + '">Cancel order</button>';
    if (order.status === "delivered") actions += '<button class="secondary" type="button" data-action="return-order" data-id="' + order.id + '">Request return</button><button class="secondary" type="button" data-action="dispute-order" data-id="' + order.id + '">Open dispute</button>';
    actions += "</div><div id=\"order-extra-" + order.id + "\"></div>";
  }
  if (sellerMode) {
    const next = {
      pending: ["confirmed", "cancelled"],
      confirmed: ["packed", "cancelled"],
      packed: ["shipped", "cancelled"],
      shipped: ["out_for_delivery", "failed_delivery"],
      out_for_delivery: ["delivered", "failed_delivery"],
      failed_delivery: ["out_for_delivery", "returned"],
    }[order.status] || [];
    if (next.length) {
      actions = '<label>Update status <select id="seller-status-' + order.id + '">' +
        next.map((s) => '<option value="' + s + '">' + s + "</option>").join("") +
        '</select></label> <button class="secondary" type="button" data-action="seller-order-status" data-id="' +
        order.id + '">Update</button>';
    }
  }
  return '<article class="order-card">' +
    '<div class="row" style="padding:0"><strong>Order #' + order.id + "</strong>" +
      '<span class="badge">' + escapeHtml(order.status) + "</span></div>" +
    '<div class="muted small">' + escapeHtml(order.shop_name || "") + " · " + escapeHtml(date) +
      " · " + escapeHtml(order.payment_method.toUpperCase()) + " · " +
      escapeHtml(order.payment_status) + "</div>" +
    '<ul class="order-items">' + items + "</ul>" +
    '<div class="row"><span>Subtotal</span><span>' + formatRs(order.subtotal_paisa) + "</span></div>" +
    '<div class="row"><span>Delivery</span><span>' + formatRs(order.delivery_fee_paisa) + "</span></div>" +
    '<div class="row"><strong>Total</strong><strong>' + formatRs(order.total_paisa) + "</strong></div>" +
    '<p class="muted small">Deliver to ' + escapeHtml(order.delivery_full_name) + ", " +
      escapeHtml(order.delivery_street) + ", " + escapeHtml(order.delivery_municipality) +
      ", " + escapeHtml(order.delivery_district) + " · " + escapeHtml(order.delivery_phone) + "</p>" +
    actions +
  "</article>";
}

async function loadOrders() {
  setState("#orders-state", "Loading orders...");
  $("#orders-list").innerHTML = "";
  try {
    const data = await api("/api/orders");
    if (!data.data.length) {
      setState("#orders-state", "<strong>No orders yet.</strong><br>Your orders will appear here.");
      return;
    }
    setState("#orders-state", "");
    $("#orders-list").innerHTML = data.data.map((order) => orderCard(order, false)).join("");
  } catch (err) {
    setState("#orders-state", "<strong>Could not load orders.</strong><br>" + escapeHtml(err.message));
  }
}

function fillShopForm(shop) {
  $("#shop-form-title").textContent = shop ? "Your shop" : "Create your shop";
  $("#shop-name").value = shop ? shop.name : "";
  $("#shop-description").value = shop ? (shop.description || "") : "";
  $("#shop-phone").value = shop ? (shop.phone || "") : "";
  $("#shop-district").value = shop ? (shop.district || "") : "";
  $("#shop-municipality").value = shop ? (shop.municipality || "") : "";
  $("#shop-street").value = shop ? (shop.street_address || "") : "";
}

async function loadSeller() {
  setState("#seller-state", "Loading Seller Center...");
  $("#shop-form").hidden = true;
  $("#seller-dashboard").hidden = true;
  $("#shop-page-tools").hidden = true;
  try {
    if (!state.categories.length) await loadCategories();
    try {
      state.sellerShop = await api("/api/seller/shop");
    } catch (err) {
      if (err.status !== 404) throw err;
      state.sellerShop = null;
    }
    setState("#seller-state", "");
    fillShopForm(state.sellerShop);
    $("#shop-form").hidden = false;
    if (!state.sellerShop) return;
    $("#seller-dashboard").hidden = false;
    $("#shop-page-tools").hidden = false;
    const approved = state.sellerShop.status === "active";
    $("#my-shop-link").href = "#/shop/" + state.sellerShop.id;
    $("#my-shop-link").hidden = !approved;
    $("#shop-pending").hidden = approved;
    const [products, orders] = await Promise.all([
      api("/api/seller/products"),
      api("/api/seller/orders"),
    ]);
    state.sellerProducts = products.data;
    $("#seller-products").innerHTML = products.data.length
      ? products.data.map((product) =>
          '<div class="seller-line"><div class="row" style="padding:0">' +
            "<strong data-no-translate>" + escapeHtml(product.name) + "</strong>" +
            '<span class="badge">' + escapeHtml(product.status) + "</span></div>" +
            '<div class="muted small">' + escapeHtml(product.category_name || "") +
              " · Stock " + product.stock + "</div>" +
            '<div class="price" style="font-size:17px">' + formatRs(product.price_paisa) + "</div>" +
            (product.status === "active" || product.status === "draft"
              ? '<button class="link-btn" type="button" data-action="edit-product" data-id="' + product.id + '">Edit</button> '
              : "") +
            '<button class="link-btn" type="button" data-action="archive-product" data-id="' +
              product.id + '">Archive</button>' +
            (product.status === "archived" ? "" :
              ' <label class="link-btn">Change photo<input type="file" accept="image/*" data-photo-for="' + product.id + '" hidden></label>') +
            "</div>"
        ).join("")
      : '<div class="state">No products yet. Add your first product.</div>';
    $("#seller-orders").innerHTML = orders.data.length
      ? orders.data.map((order) => orderCard(order, true)).join("")
      : '<div class="state">No seller orders yet.</div>';
  } catch (err) {
    setState("#seller-state", "<strong>Could not load Seller Center.</strong><br>" + escapeHtml(err.message));
  }
}

async function submitShop(event) {
  event.preventDefault();
  const errorEl = $("#shop-error");
  errorEl.hidden = true;
  try {
    const body = {
      name: $("#shop-name").value,
      description: $("#shop-description").value || null,
      phone: $("#shop-phone").value || null,
      district: $("#shop-district").value || null,
      municipality: $("#shop-municipality").value || null,
      street_address: $("#shop-street").value || null,
    };
    state.sellerShop = await api("/api/seller/shop", {
      method: state.sellerShop ? "PATCH" : "POST",
      body,
    });
    toast("Shop saved");
    loadSeller();
  } catch (err) {
    errorEl.textContent = err.message;
    errorEl.hidden = false;
  }
}

function editProduct(id) {
  const product = (state.sellerProducts || []).find((p) => p.id === id);
  if (!product) return;
  const option = (value, label, selected) =>
    '<option value="' + value + '"' + (selected ? " selected" : "") + ">" + escapeHtml(label) + "</option>";
  $("#modal-content").innerHTML = '<h2 id="modal-title">Edit product</h2><form id="edit-form" class="form">' +
    '<label>Name <input id="edit-name" required minlength="2" maxlength="180"></label>' +
    '<label>Category <select id="edit-category">' +
      state.categories.map((c) => option(c.id, c.name, c.id === product.category_id)).join("") + "</select></label>" +
    '<label>Description <textarea id="edit-description" rows="3" maxlength="5000"></textarea></label>' +
    '<label>Price (Rs) <input id="edit-price" type="number" min="0" step="0.01" required></label>' +
    '<label>Stock <input id="edit-stock" type="number" min="0" step="1" required></label>' +
    '<label>Status <select id="edit-status">' + option("active", "Active", product.status === "active") +
      option("draft", "Draft", product.status === "draft") + "</select></label>" +
    '<p id="edit-error" class="error" role="alert" hidden></p>' +
    '<button class="primary" type="submit">Save changes</button></form>';
  // Set as values, so that typed text is never read as HTML or translated.
  $("#edit-name").value = product.name;
  $("#edit-description").value = product.description || "";
  $("#edit-price").value = product.price_paisa / 100;
  $("#edit-stock").value = product.stock;
  $("#product-modal").hidden = false;
  $("#edit-form").addEventListener("submit", async (event) => {
    event.preventDefault();
    const button = event.target.querySelector('button[type="submit"]');
    button.disabled = true;
    try {
      await api("/api/seller/products/" + id, {
        method: "PATCH",
        body: {
          name: $("#edit-name").value,
          category_id: Number($("#edit-category").value),
          description: $("#edit-description").value,
          price_paisa: Math.round(Number($("#edit-price").value) * 100),
          stock: Number($("#edit-stock").value),
          status: $("#edit-status").value,
        },
      });
      closeModal();
      toast("Product updated");
      loadSeller();
      loadProducts();
    } catch (err) {
      $("#edit-error").textContent = err.message;
      $("#edit-error").hidden = false;
      button.disabled = false;
    }
  });
}

async function submitProduct(event) {
  event.preventDefault();
  const errorEl = $("#product-error");
  errorEl.hidden = true;
  const button = event.target.querySelector('button[type="submit"]');
  button.disabled = true;
  try {
    const photo = $("#product-photo").files[0];
    const imageUrl = photo ? await uploadPhoto(photo) : $("#product-image").value || null;
    await api("/api/seller/products", {
      method: "POST",
      body: {
        name: $("#product-name").value,
        category_id: Number($("#product-category").value),
        description: $("#product-description").value || null,
        price_paisa: Math.round(Number($("#product-price").value) * 100),
        stock: Number($("#product-stock").value),
        image_url: imageUrl,
        status: $("#product-status").value,
      },
    });
    event.target.reset();
    toast("Product added");
    loadSeller();
    loadProducts();
  } catch (err) {
    errorEl.textContent = err.message;
    errorEl.hidden = false;
  } finally {
    button.disabled = false;
  }
}

document.addEventListener("change", async (event) => {
  const input = event.target.closest("[data-photo-for]");
  if (!input || !input.files[0]) return;
  try {
    const url = await uploadPhoto(input.files[0]);
    await api("/api/seller/products/" + input.dataset.photoFor, { method: "PATCH", body: { image_url: url } });
    toast("Photo updated");
    loadSeller();
    loadProducts();
  } catch (err) {
    toast(err.message);
  }
});

document.addEventListener("click", async (event) => {
  const chip = event.target.closest("[data-category]");
  if (chip) {
    state.activeCategory = chip.dataset.category ? Number(chip.dataset.category) : null;
    await loadCategories();
    loadProducts();
    return;
  }
  if (event.target.closest("[data-close-modal]")) {
    closeModal();
    return;
  }
  const button = event.target.closest("[data-action]");
  if (!button) return;
  const action = button.dataset.action;
  const id = Number(button.dataset.id || 0);
  try {
    if (action === "retry-products") loadProducts();
    if (action === "go-home") navigate("home");
    if (action === "details") openProduct(id);
    if (action === "add") {
      let product = state.products.find((p) => p.id === id);
      if (!product) product = await api("/api/products/" + id);
      addToCart(product);
      closeModal();
    }
    if (action === "qty-inc" || action === "qty-dec" || action === "remove") {
      const item = state.cart.find((i) => i.product_id === id);
      if (item) {
        if (action === "qty-inc") item.quantity = Math.min(99, item.quantity + 1);
        if (action === "qty-dec") item.quantity -= 1;
        if (action === "remove" || item.quantity <= 0) {
          state.cart = state.cart.filter((i) => i.product_id !== id);
        }
        saveCart();
        renderCart();
      }
    }
    if (action === "cancel-order") {
      if (!confirm("Cancel this order? Stock will be restored.")) return;
      await api("/api/orders/" + id + "/cancel", { method: "POST", body: {} });
      toast("Order cancelled");
      loadOrders();
    }
    if (action === "edit-product") editProduct(id);
    if (action === "archive-product") {
      if (!confirm("Archive this product?")) return;
      await api("/api/seller/products/" + id, { method: "DELETE" });
      toast("Product archived");
      loadSeller();
      loadProducts();
    }
    if (action === "seller-order-status") {
      const select = $("#seller-status-" + id);
      await api("/api/seller/orders/" + id + "/status", {
        method: "PATCH",
        body: { status: select.value },
      });
      toast("Order status updated");
      loadSeller();
    }
  } catch (err) {
    toast(err.message);
  }
});

$("#search-form").addEventListener("submit", (event) => {
  event.preventDefault();
  state.query = $("#search-input").value.trim();
  navigate("home");
  loadProducts();
});
$("#sort-select").addEventListener("change", (event) => {
  state.sort = event.target.value;
  loadProducts();
});
$("#account-btn").addEventListener("click", () => navigate("auth"));
$("#orders-btn").addEventListener("click", () => navigate("orders"));
$("#seller-btn").addEventListener("click", () => navigate("seller"));
$("#cart-btn").addEventListener("click", () => navigate("cart"));
$("#checkout-btn").addEventListener("click", () => navigate("checkout"));
$("#auth-form").addEventListener("submit", submitAuth);
$("#auth-toggle").addEventListener("click", () =>
  setAuthMode(state.authMode === "login" ? "register" : "login"));
function signOut() {
  clearSession();
  toast("Signed out");
  navigate("home");
}
$("#logout-btn").addEventListener("click", signOut);
$("#account-logout-btn").addEventListener("click", signOut);
$("#checkout-form").addEventListener("submit", placeOrder);
$("#shop-form").addEventListener("submit", submitShop);
$("#product-form").addEventListener("submit", submitProduct);
window.addEventListener("hashchange", renderRoute);
document.addEventListener("keydown", (event) => {
  if (event.key === "Escape") closeModal();
});

updateAccountUI();
updateCartCount();
setAuthMode("login");
loadCategories().then(loadProducts);
renderRoute();
