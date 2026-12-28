(() => {
  "use strict";

  const API_BASE = (window.ARUVAAM_API_URL || "http://localhost:8080/api").replace(/\/$/, "");
  const app = document.querySelector("#app");
  const toast = document.querySelector("#toast");
  const icons = {
    electronics: "◉",
    kitchen: "♨",
    "home-living": "⌂",
    fashion: "✳",
    books: "▤",
    "local-crafts": "❋",
  };
  const state = {
    token: localStorage.getItem("aruvaam-token") || "",
    user: readStoredUser(),
    cart: readCart(),
    categories: [],
  };

  function readStoredUser() {
    try {
      return JSON.parse(localStorage.getItem("aruvaam-user") || "null");
    } catch {
      return null;
    }
  }

  function readCart() {
    try {
      const saved = JSON.parse(localStorage.getItem("aruvaam-cart") || "[]");
      return Array.isArray(saved)
        ? saved
          .filter((item) => item && typeof item.id === "string" && Number.isInteger(item.quantity) && item.quantity > 0)
          .map((item) => ({ ...item, quantity: Math.min(item.quantity, 100) }))
        : [];
    } catch {
      return [];
    }
  }

  function escapeHtml(value) {
    return String(value ?? "").replace(/[&<>"']/g, (char) => ({
      "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;",
    })[char]);
  }

  function money(value) {
    return `Rs. ${Number(value || 0).toLocaleString("en-IN", { maximumFractionDigits: 2 })}`;
  }

  function showToast(message) {
    toast.textContent = message;
    toast.classList.add("visible");
    window.clearTimeout(showToast.timeout);
    showToast.timeout = window.setTimeout(() => toast.classList.remove("visible"), 3200);
  }

  async function request(path, options = {}) {
    const headers = { Accept: "application/json", ...(options.headers || {}) };
    if (options.body) headers["Content-Type"] = "application/json";
    if (state.token) headers.Authorization = `Bearer ${state.token}`;
    let response;
    try {
      response = await fetch(`${API_BASE}${path}`, { ...options, headers });
    } catch {
      throw new Error("The marketplace API is unavailable. Start the backend and try again.");
    }
    let body;
    try {
      body = await response.json();
    } catch {
      throw new Error("The server returned an invalid response.");
    }
    if (!response.ok || !body.success) throw new Error(body.message || "Something went wrong.");
    return body.data;
  }

  function saveCart() {
    localStorage.setItem("aruvaam-cart", JSON.stringify(state.cart));
  }

  function cartCount() {
    return state.cart.reduce((count, item) => count + item.quantity, 0);
  }

  function pageTitle(eyebrow, title, copy = "") {
    return `<div class="page-heading"><span class="eyebrow">${escapeHtml(eyebrow)}</span><h1>${escapeHtml(title)}</h1>${copy ? `<p>${escapeHtml(copy)}</p>` : ""}</div>`;
  }

  function productArt(product, className = "") {
    const image = product.images && product.images.find(Boolean);
    if (image) return `<img class="${className}" src="${escapeHtml(image)}" alt="${escapeHtml(product.title)}" loading="lazy">`;
    const slug = state.categories.find((category) => category.id === product.category_id)?.slug || "";
    return `<div class="product-art ${className} art-${escapeHtml(slug)}" aria-hidden="true"><span>${icons[slug] || "✳"}</span><small>MADE TO FIND</small></div>`;
  }

  function productCard(product) {
    const soldOut = product.stock < 1;
    return `<article class="product-card">
      <a class="product-visual" href="#/product/${encodeURIComponent(product.slug)}">
        ${productArt(product, "product-image")}
        ${product.discount_percent ? `<span class="discount-tag">${product.discount_percent}% off</span>` : ""}
        ${product.is_featured ? '<span class="featured-tag">Local favourite</span>' : ""}
      </a>
      <div class="product-info">
        <div class="product-meta"><span>${escapeHtml(product.seller?.shop_name || "Local seller")}</span><span>${product.rating ? `★ ${Number(product.rating).toFixed(1)}` : "New"}</span></div>
        <a class="product-name" href="#/product/${encodeURIComponent(product.slug)}">${escapeHtml(product.title)}</a>
        <div class="product-price"><strong>${money(product.price)}</strong>${product.compare_at_price ? `<del>${money(product.compare_at_price)}</del>` : ""}</div>
        <button class="button button-outline button-small add-button" data-add="${escapeHtml(product.id)}" ${soldOut ? "disabled" : ""}>${soldOut ? "Sold out" : "Add to bag"}</button>
      </div>
    </article>`;
  }

  function header() {
    const name = state.user ? state.user.full_name.split(" ")[0] : "";
    return `<div class="announcement">A little more local, a little more lovely <span>✳</span> Proudly from Nepal</div>
      <header class="site-header">
        <a class="wordmark" href="#/"><span class="brand-mark">a</span><span>aruvaam<small>FIND YOUR LOCAL</small></span></a>
        <form class="header-search" id="search-form"><input name="search" type="search" placeholder="Search something lovely…" aria-label="Search products"><button aria-label="Search">⌕</button></form>
        <nav class="header-actions" aria-label="Main navigation">
          <a class="nav-link" href="#/orders">Orders</a>
          <a class="nav-link" href="#/seller">Sell with us</a>
          <a class="nav-link account-link" href="${state.user ? "#/account" : "#/login"}">${state.user ? escapeHtml(name) : "Sign in"}</a>
          <a class="cart-link" href="#/cart" aria-label="Shopping bag, ${cartCount()} items"><span>Bag</span><b>${cartCount()}</b></a>
        </nav>
      </header>
      <div class="category-nav"><a href="#/">All finds</a>${state.categories.map((category) => `<a href="#/category/${encodeURIComponent(category.slug)}">${escapeHtml(category.name)}</a>`).join("")}</div>`;
  }

  function shell(content) {
    app.innerHTML = `${header()}<main>${content}</main><footer class="site-footer"><a class="wordmark footer-mark" href="#/"><span class="brand-mark">a</span><span>aruvaam<small>FIND YOUR LOCAL</small></span></a><p>A marketplace for the things, people and places that make Nepal feel like home.</p><span>Made with care, in Nepal <b>♥</b></span></footer>`;
    document.querySelector("#search-form")?.addEventListener("submit", (event) => {
      event.preventDefault();
      const text = new FormData(event.currentTarget).get("search").toString().trim();
      navigate(text ? `#/search/${encodeURIComponent(text)}` : "#/");
    });
    document.querySelectorAll("[data-add]").forEach((button) => {
      button.addEventListener("click", () => addToCart(button.dataset.add));
    });
  }

  function navigate(hash) {
    window.location.hash = hash;
    if (window.location.hash === hash) render();
  }

  async function loadCategories() {
    if (!state.categories.length) state.categories = await request("/categories");
    return state.categories;
  }

  async function renderHome(categorySlug, searchText) {
    const params = new URLSearchParams({ per_page: "24", sort: "popular" });
    if (categorySlug) params.set("category", categorySlug);
    if (searchText) params.set("search", searchText);
    const [result, categories] = await Promise.all([
      request(`/products?${params}`),
      loadCategories(),
    ]);
    const products = result.products || [];
    const selected = categories.find((category) => category.slug === categorySlug);
    const heading = searchText ? `Finds for “${searchText}”` : selected?.name || "Good things, close to home";
    const categoryTiles = categories.map((category) => `<a class="category-tile" href="#/category/${encodeURIComponent(category.slug)}"><span>${icons[category.slug] || "✳"}</span><b>${escapeHtml(category.name)}</b><small>Explore the edit <i>↗</i></small></a>`).join("");
    const resultBody = products.length
      ? `<div class="product-grid">${products.map(productCard).join("")}</div>`
      : `<div class="empty-state"><span>⌕</span><h2>No finds just yet</h2><p>Try another search or explore all the local favourites.</p><a class="button button-dark" href="#/">Browse everything</a></div>`;
    shell(`<section class="hero">
        <div class="hero-copy"><span class="eyebrow">A market with a little more meaning</span><h1>Find your kind<br>of <em>local.</em></h1><p>Lovely things, made and found by people right here in Nepal.</p><a class="button button-dark" href="#/discover">Explore the marketplace <span>↗</span></a><div class="hero-note"><span class="hero-stamp">NPL</span><span>Small shops. Good stories.<br>All proudly local.</span></div></div>
        <div class="hero-art" aria-label="An illustrated collection of local goods"><span class="sun-disc"></span><span class="hero-orbit orbit-one"></span><span class="hero-orbit orbit-two"></span><div class="hero-pot">❋</div><div class="hero-flower">✿</div><div class="hero-card"><b>Made here,</b><br>loved everywhere.</div><span class="hero-caption">THE LOCAL EDIT · 01</span></div>
      </section>
      <section class="section category-section"><div class="section-top"><div><span class="eyebrow">A good place to start</span><h2>Shop by feeling</h2></div><a class="text-link" href="#/discover">See everything <span>↗</span></a></div><div class="category-grid">${categoryTiles}</div></section>
      <section class="section products-section" id="products"><div class="section-top"><div><span class="eyebrow">${searchText ? "The search is on" : "Picked for you"}</span><h2>${escapeHtml(heading)}</h2></div><span class="result-count">${result.meta?.total || products.length} local finds</span></div>${resultBody}</section>
      <section class="maker-banner"><div class="maker-flower">✿</div><div><span class="eyebrow">A shop of your own?</span><h2>Your next chapter<br>could be local.</h2><p>Meet shoppers who value the story behind every good thing.</p><a class="button button-light" href="#/seller">Start selling <span>↗</span></a></div><span class="maker-scribble">made<br>with care</span></section>`);
  }

  async function renderProduct(slug) {
    const product = await request(`/products/${encodeURIComponent(slug)}`);
    const category = state.categories.find((item) => item.id === product.category_id);
    shell(`<section class="section detail-layout"><div class="detail-visual">${productArt(product, "detail-image")}<span class="detail-visual-note">A LITTLE LOCAL LOVE</span></div>
      <div class="detail-copy"><a class="back-link" href="#/">← Back to the market</a><span class="eyebrow">${escapeHtml(category?.name || "Local find")}</span><h1>${escapeHtml(product.title)}</h1><p class="detail-maker">Thoughtfully found at <strong>${escapeHtml(product.seller?.shop_name || "a local shop")}</strong>${product.seller?.city ? ` · ${escapeHtml(product.seller.city)}` : ""}</p><div class="detail-price"><strong>${money(product.price)}</strong>${product.compare_at_price ? `<del>${money(product.compare_at_price)}</del><span>${product.discount_percent}% off</span>` : ""}</div><p class="stock-note">${product.stock > 0 ? `${product.stock} ready to find a new home` : "Currently out of stock"}</p><button class="button button-dark detail-add" data-add="${escapeHtml(product.id)}" ${product.stock < 1 ? "disabled" : ""}>Add to bag <span>↗</span></button><div class="detail-description"><h3>A little about it</h3><p>${escapeHtml(product.description || product.short_description || "A lovely find from a small local seller. Every purchase helps independent makers and shops thrive.")}</p></div><div class="detail-promise"><span>✳</span><span>From a local seller<br><small>Supporting independent shops across Nepal</small></span></div></div></section>`);
  }

  function updateCart(product, quantityDelta) {
    const existing = state.cart.find((item) => item.id === product.id);
    const quantity = (existing?.quantity || 0) + quantityDelta;
    if (quantity < 1) state.cart = state.cart.filter((item) => item.id !== product.id);
    else if (existing) {
      existing.quantity = Math.min(quantity, Math.min(Number(product.stock || 100), 100));
      existing.price = Number(product.price);
      existing.stock = Number(product.stock);
      existing.title = product.title;
      existing.slug = product.slug;
      existing.image = product.images?.[0] || "";
    } else {
      state.cart.push({ id: product.id, quantity: Math.min(quantity, Math.min(Number(product.stock || 100), 100)), price: Number(product.price), stock: Number(product.stock), title: product.title, slug: product.slug, image: product.images?.[0] || "" });
    }
    saveCart();
  }

  async function addToCart(id) {
    try {
      const product = await request(`/products/${encodeURIComponent(id)}`);
      if (product.stock < 1) throw new Error("This find is currently sold out.");
      updateCart(product, 1);
      showToast(`${product.title} is in your bag.`);
      render();
    } catch (error) {
      showToast(error.message);
    }
  }

  async function renderCart() {
    if (!state.cart.length) {
      shell(`<section class="section">${pageTitle("Your market bag", "A little room for something lovely", "Your bag is waiting for its first local find.")}<div class="empty-state"><span>♡</span><h2>Nothing in your bag yet</h2><p>Browse independent shops and find something you love.</p><a class="button button-dark" href="#/">Find something good</a></div></section>`);
      return;
    }
    const checked = await Promise.all(state.cart.map(async (item) => {
      try { return { ...item, live: await request(`/products/${encodeURIComponent(item.id)}`) }; }
      catch { return { ...item, unavailable: true }; }
    }));
    const rows = checked.map((item) => `<article class="cart-row ${item.unavailable ? "is-unavailable" : ""}">
      <div class="cart-product-art">${item.live ? productArt(item.live, "cart-image") : `<div class="product-art cart-image"><span>✳</span></div>`}</div>
      <div class="cart-product-info"><span class="eyebrow">${escapeHtml(item.live?.seller?.shop_name || "Local seller")}</span><a href="#/product/${encodeURIComponent(item.slug)}">${escapeHtml(item.live?.title || item.title)}</a><small>${item.unavailable ? "No longer available" : item.live.stock < item.quantity ? `Only ${item.live.stock} left` : "Ships from a local shop"}</small></div>
      <div class="quantity-control"><button data-quantity="${escapeHtml(item.id)}" data-delta="-1" aria-label="Decrease quantity">−</button><span>${item.quantity}</span><button data-quantity="${escapeHtml(item.id)}" data-delta="1" aria-label="Increase quantity" ${item.quantity >= (item.live?.stock || 0) ? "disabled" : ""}>+</button></div>
      <strong>${money((item.live?.price || item.price) * item.quantity)}</strong><button class="remove-button" data-remove="${escapeHtml(item.id)}" aria-label="Remove item">×</button>
    </article>`).join("");
    const subtotal = checked.reduce((sum, item) => sum + Number(item.live?.price || item.price) * item.quantity, 0);
    const unavailable = checked.some((item) => item.unavailable || item.live.stock < item.quantity);
    shell(`<section class="section">${pageTitle("Your market bag", "Good finds, all together", `${cartCount()} ${cartCount() === 1 ? "item" : "items"} from independent local shops.`)}
      <div class="cart-layout"><div class="cart-items">${rows}<a class="text-link continue-link" href="#/">← Keep exploring</a></div><aside class="summary-card"><span class="eyebrow">A little order summary</span><h2>Almost yours</h2><div class="summary-line"><span>Subtotal</span><strong>${money(subtotal)}</strong></div><div class="summary-line"><span>Delivery</span><span>Calculated at checkout</span></div><p>Rs. 100 delivery per shop. Free over Rs. 2,000 per shop.</p>${unavailable ? '<p class="form-error">Update your bag to match current stock before checkout.</p>' : ""}<a class="button button-dark checkout-button ${unavailable ? "button-disabled" : ""}" href="${unavailable ? "#/cart" : "#/checkout"}">Go to checkout <span>↗</span></a><div class="secure-note">✳ &nbsp;Cash on delivery, no surprises</div></aside></div></section>`);
    document.querySelectorAll("[data-quantity]").forEach((button) => button.addEventListener("click", async () => {
      const item = state.cart.find((entry) => entry.id === button.dataset.quantity);
      if (!item) return;
      try {
        const product = await request(`/products/${encodeURIComponent(item.id)}`);
        updateCart(product, Number(button.dataset.delta));
        render();
      } catch (error) { showToast(error.message); }
    }));
    document.querySelectorAll("[data-remove]").forEach((button) => button.addEventListener("click", () => {
      state.cart = state.cart.filter((item) => item.id !== button.dataset.remove);
      saveCart();
      render();
    }));
  }

  function requireSignIn(next) {
    sessionStorage.setItem("aruvaam-after-login", next);
    navigate("#/login");
  }

  async function renderCheckout() {
    if (!state.token) return requireSignIn("#/checkout");
    if (!state.cart.length) return navigate("#/cart");
    const products = await Promise.all(state.cart.map((item) => request(`/products/${encodeURIComponent(item.id)}`)));
    const groups = new Map();
    products.forEach((product, index) => {
      if (!product.stock || state.cart[index].quantity > product.stock) throw new Error(`${product.title} does not have enough stock.`);
      const shopId = product.seller?.id || product.id;
      const group = groups.get(shopId) || { subtotal: 0 };
      group.subtotal += Number(product.price) * state.cart[index].quantity;
      groups.set(shopId, group);
    });
    const subtotal = products.reduce((sum, product, index) => sum + Number(product.price) * state.cart[index].quantity, 0);
    const delivery = [...groups.values()].reduce((sum, group) => sum + (group.subtotal >= 2000 ? 0 : 100), 0);
    shell(`<section class="section checkout-section">${pageTitle("One last thing", "Where should your finds go?", "Each shop packs and sends its own parcel.")}<form class="checkout-layout" id="checkout-form">
        <div class="form-card"><span class="eyebrow">Delivery details</span><label>Full name<input name="shipping_name" required minlength="2" value="${escapeHtml(state.user?.full_name || "")}" autocomplete="name"></label><label>Phone number<input name="shipping_phone" required autocomplete="tel" value="${escapeHtml(state.user?.phone || "")}" placeholder="98XXXXXXXX"></label><label>Address<input name="shipping_address" required autocomplete="street-address" placeholder="Street, tole, house number"></label><div class="form-row"><label>City<input name="shipping_city" required autocomplete="address-level2" placeholder="Kathmandu"></label><label>District<input name="shipping_district" autocomplete="address-level1" placeholder="Bagmati"></label></div><label>Note for the sellers <span class="optional">(optional)</span><textarea name="notes" rows="3" placeholder="Anything they should know?"></textarea></label><div class="payment-choice"><span class="payment-icon">रु</span><span><b>Cash on delivery</b><small>Pay in cash when your parcel arrives.</small></span><span class="payment-check">✓</span></div><p class="form-error" id="checkout-error" hidden></p><button class="button button-dark submit-order" type="submit">Place order · ${money(subtotal + delivery)} <span>↗</span></button></div>
        <aside class="summary-card"><span class="eyebrow">Your parcels</span><h2>${cartCount()} good ${cartCount() === 1 ? "find" : "finds"}</h2><div class="checkout-mini-list">${products.map((product, index) => `<div><span>${escapeHtml(product.title)} <small>× ${state.cart[index].quantity}</small></span><strong>${money(product.price * state.cart[index].quantity)}</strong></div>`).join("")}</div><div class="summary-line"><span>Items</span><strong>${money(subtotal)}</strong></div><div class="summary-line"><span>Delivery</span><strong>${money(delivery)}</strong></div><div class="summary-line summary-total"><span>Total</span><strong>${money(subtotal + delivery)}</strong></div><p>Delivery is Rs. 100 per shop, free when that shop's items total Rs. 2,000 or more.</p></aside>
      </form></section>`);
    document.querySelector("#checkout-form").addEventListener("submit", async (event) => {
      event.preventDefault();
      const button = event.currentTarget.querySelector("button[type=submit]");
      const error = document.querySelector("#checkout-error");
      button.disabled = true;
      button.textContent = "Placing your order…";
      error.hidden = true;
      const form = Object.fromEntries(new FormData(event.currentTarget));
      try {
        const orders = await request("/orders", { method: "POST", body: JSON.stringify({ ...form, payment_method: "COD", items: state.cart.map(({ id, quantity }) => ({ product_id: id, quantity })) }) });
        state.cart = [];
        saveCart();
        sessionStorage.removeItem("aruvaam-after-login");
        navigate(`#/order-success/${encodeURIComponent(orders[0]?.order_number || "")}`);
      } catch (failure) {
        error.textContent = failure.message;
        error.hidden = false;
        button.disabled = false;
        button.innerHTML = `Place order · ${money(subtotal + delivery)} <span>↗</span>`;
      }
    });
  }

  async function renderOrders() {
    if (!state.token) return requireSignIn("#/orders");
    const orders = await request("/orders");
    const content = orders.length ? `<div class="order-list">${orders.map((order) => `<article class="order-card"><div class="order-heading"><div><span class="eyebrow">Order ${escapeHtml(order.order_number)}</span><h2>${escapeHtml(order.status)}</h2></div><strong>${money(order.total)}</strong></div><div class="order-items">${order.items.map((item) => `<div><span>${escapeHtml(item.product_title)} <small>× ${item.quantity}</small></span><strong>${money(item.total_price)}</strong></div>`).join("")}</div><div class="order-footer"><span>${new Date(order.created_at).toLocaleDateString()} · Cash on delivery</span>${order.status === "PENDING" ? `<button class="text-button" data-cancel="${escapeHtml(order.id)}">Cancel order</button>` : ""}</div></article>`).join("")}</div>` : `<div class="empty-state"><span>⌂</span><h2>Your first good find is waiting</h2><a class="button button-dark" href="#/">Browse the market</a></div>`;
    shell(`<section class="section">${pageTitle("Your Aruvaam", "The things you've found", "Your orders from local shops, all in one place.")}<div class="orders-heading"><a class="text-link" href="#/account">Account settings ↗</a></div>${content}</section>`);
    document.querySelectorAll("[data-cancel]").forEach((button) => button.addEventListener("click", async () => {
      if (!window.confirm("Cancel this order?")) return;
      try {
        await request(`/orders/${encodeURIComponent(button.dataset.cancel)}/cancel`, { method: "POST" });
        showToast("Your order has been cancelled.");
        render();
      } catch (error) { showToast(error.message); }
    }));
  }

  function authForm(isRegister) {
    return `<section class="section auth-section"><div class="auth-card"><span class="auth-mark">a</span><span class="eyebrow">${isRegister ? "A good thing starts here" : "Lovely to see you again"}</span><h1>${isRegister ? "Join the local side." : "Welcome back."}</h1><p>${isRegister ? "Create an account to find, save and shop local." : "Sign in to pick up where you left off."}</p><form id="auth-form">${isRegister ? '<label>Your name<input name="full_name" required minlength="2" autocomplete="name"></label>' : ""}<label>Email address<input name="email" type="email" required autocomplete="email"></label>${isRegister ? '<label>Phone number <span class="optional">(optional)</span><input name="phone" autocomplete="tel"></label>' : ""}<label>Password<input name="password" type="password" required minlength="6" autocomplete="${isRegister ? "new-password" : "current-password"}"></label><p class="form-error" id="auth-error" hidden></p><button class="button button-dark" type="submit">${isRegister ? "Create my account" : "Sign in"} <span>↗</span></button></form><p class="auth-switch">${isRegister ? "Already have an account?" : "New to Aruvaam?"} <a href="${isRegister ? "#/login" : "#/register"}">${isRegister ? "Sign in" : "Create an account"}</a></p><p class="auth-fineprint">By continuing, you're supporting local shops across Nepal.</p></div></section>`;
  }

  function renderAuth(isRegister) {
    shell(authForm(isRegister));
    document.querySelector("#auth-form").addEventListener("submit", async (event) => {
      event.preventDefault();
      const button = event.currentTarget.querySelector("button[type=submit]");
      const error = document.querySelector("#auth-error");
      button.disabled = true;
      error.hidden = true;
      try {
        const data = await request(`/auth/${isRegister ? "register" : "login"}`, { method: "POST", body: JSON.stringify(Object.fromEntries(new FormData(event.currentTarget))) });
        state.token = data.token;
        state.user = data.user;
        localStorage.setItem("aruvaam-token", state.token);
        localStorage.setItem("aruvaam-user", JSON.stringify(state.user));
        showToast(isRegister ? "Your local account is ready." : `Welcome back, ${data.user.full_name.split(" ")[0]}.`);
        const next = sessionStorage.getItem("aruvaam-after-login");
        sessionStorage.removeItem("aruvaam-after-login");
        navigate(next || "#/account");
      } catch (failure) {
        error.textContent = failure.message;
        error.hidden = false;
        button.disabled = false;
      }
    });
  }

  async function renderAccount() {
    if (!state.token) return requireSignIn("#/account");
    try {
      const user = await request("/auth/me");
      state.user = user;
      localStorage.setItem("aruvaam-user", JSON.stringify(user));
      shell(`<section class="section account-section">${pageTitle("Your Aruvaam", `Hello, ${user.full_name.split(" ")[0]}.`, "A little space for your local finds.")}<div class="account-grid"><a class="account-tile" href="#/orders"><span>01</span><h2>Your orders</h2><p>Parcels, updates and all the good stuff.</p><b>View orders ↗</b></a><a class="account-tile" href="#/seller"><span>02</span><h2>Your shop</h2><p>Manage a shop or start selling locally.</p><b>Visit seller studio ↗</b></a></div><div class="profile-card"><span class="eyebrow">Account details</span><p><strong>${escapeHtml(user.full_name)}</strong><br>${escapeHtml(user.email)}${user.phone ? `<br>${escapeHtml(user.phone)}` : ""}</p><button class="text-button" id="sign-out">Sign out</button></div></section>`);
      document.querySelector("#sign-out").addEventListener("click", () => {
        state.token = "";
        state.user = null;
        localStorage.removeItem("aruvaam-token");
        localStorage.removeItem("aruvaam-user");
        showToast("You're signed out.");
        navigate("#/");
      });
    } catch (error) {
      showToast(error.message);
      if (error.message.includes("sign in")) {
        state.token = "";
        localStorage.removeItem("aruvaam-token");
        navigate("#/login");
      }
    }
  }

  async function renderSeller() {
    if (!state.token) return requireSignIn("#/seller");
    try {
      const shop = await request("/seller");
      const [products, orders, categories] = await Promise.all([request("/seller/products"), request("/seller/orders"), loadCategories()]);
      const openOrders = orders.length ? orders.map((order) => `<article class="seller-order"><div><span class="eyebrow">${escapeHtml(order.order_number)}</span><h3>${escapeHtml(order.shipping_name)} · ${money(order.total)}</h3><p>${order.items.map((item) => `${escapeHtml(item.product_title)} × ${item.quantity}`).join(" · ")}</p></div><div class="seller-order-actions"><span class="status-chip">${escapeHtml(order.status)}</span>${sellerNextStatus(order.status) ? `<button class="button button-outline button-small" data-status="${escapeHtml(order.id)}" data-next="${sellerNextStatus(order.status)}">Mark ${sellerNextStatus(order.status).toLowerCase()}</button>` : ""}</div></article>`).join("") : '<div class="empty-note">Orders from your customers will show up here.</div>';
      const items = products.length ? `<div class="seller-products">${products.map((product) => `<article class="seller-product">${productArt(product, "seller-product-image")}<div><b>${escapeHtml(product.title)}</b><small>${money(product.price)} · ${product.stock} in stock</small></div><span class="${product.is_active ? "status-live" : "status-off"}">${product.is_active ? "Live" : "Hidden"}</span><button class="text-button" data-toggle="${escapeHtml(product.id)}" data-active="${product.is_active}">${product.is_active ? "Hide" : "Publish"}</button></article>`).join("")}</div>` : '<div class="empty-note">Add your first product and bring your shop to life.</div>';
      shell(`<section class="section seller-section"><div class="seller-welcome"><div><span class="eyebrow">Your seller studio</span><h1>${escapeHtml(shop.shop_name)}</h1><p>${escapeHtml(shop.city || "Your local shop")} · ${shop.is_verified ? "Verified seller" : "Seller account"}</p></div><span class="seller-star">✳</span></div><div class="seller-stats"><div><span>Products</span><b>${products.length}</b></div><div><span>Orders</span><b>${orders.length}</b></div><div><span>Shop status</span><b>${shop.is_active ? "Open" : "Paused"}</b></div></div>
        <section class="seller-panel"><div class="section-top"><div><span class="eyebrow">Add to your shelves</span><h2>Create a product</h2></div></div><form class="product-form" id="product-form"><label>Product name<input name="title" required minlength="2" maxlength="500" placeholder="What are you selling?"></label><label>Category<select name="category_id" required>${categories.map((category) => `<option value="${escapeHtml(category.id)}">${escapeHtml(category.name)}</option>`).join("")}</select></label><label>Price (Rs.)<input type="number" name="price" min="1" max="10000000" step="0.01" required></label><label>Stock<input type="number" name="stock" min="0" max="100000" value="1" required></label><label class="form-wide">Short description<input name="short_description" maxlength="500" placeholder="What makes it special?"></label><label class="form-wide">Product image URL <span class="optional">(optional)</span><input name="image_url" type="url" placeholder="https://…"></label><button class="button button-dark" type="submit">Add product <span>↗</span></button></form></section>
        <section class="seller-panel"><div class="section-top"><div><span class="eyebrow">Your catalogue</span><h2>On the shelves</h2></div></div>${items}</section>
        <section class="seller-panel"><div class="section-top"><div><span class="eyebrow">From your customers</span><h2>Shop orders</h2></div></div><div class="seller-orders">${openOrders}</div></section></section>`);
      document.querySelector("#product-form").addEventListener("submit", async (event) => {
        event.preventDefault();
        const formData = Object.fromEntries(new FormData(event.currentTarget));
        const image = formData.image_url.trim();
        try {
          await request("/seller/products", { method: "POST", body: JSON.stringify({ category_id: formData.category_id, title: formData.title, price: Number(formData.price), stock: Number(formData.stock), short_description: formData.short_description || null, images: image ? [image] : [] }) });
          showToast("Your product is now on the shelves.");
          render();
        } catch (error) { showToast(error.message); }
      });
      document.querySelectorAll("[data-toggle]").forEach((button) => button.addEventListener("click", async () => {
        try {
          await request(`/seller/products/${encodeURIComponent(button.dataset.toggle)}`, { method: "PUT", body: JSON.stringify({ is_active: button.dataset.active !== "true" }) });
          render();
        } catch (error) { showToast(error.message); }
      }));
      document.querySelectorAll("[data-status]").forEach((button) => button.addEventListener("click", async () => {
        try {
          await request(`/seller/orders/${encodeURIComponent(button.dataset.status)}/status`, { method: "PATCH", body: JSON.stringify({ status: button.dataset.next }) });
          showToast("Order status updated.");
          render();
        } catch (error) { showToast(error.message); }
      }));
    } catch (error) {
      if (!error.message.includes("active seller shop")) throw error;
      renderShopSetup();
    }
  }

  function sellerNextStatus(status) {
    return ({ PENDING: "CONFIRMED", CONFIRMED: "PROCESSING", PROCESSING: "SHIPPED", SHIPPED: "DELIVERED" })[status] || "";
  }

  function renderShopSetup() {
    shell(`<section class="section auth-section"><div class="auth-card shop-setup"><span class="auth-mark">✳</span><span class="eyebrow">A shop of your own</span><h1>Let's make it local.</h1><p>Tell us a little about your shop and start meeting your next customers.</p><form id="shop-form"><label>Shop name<input name="shop_name" required minlength="2" maxlength="100" placeholder="Your lovely shop"></label><label>What do you make or sell?<textarea name="description" rows="3" placeholder="A short introduction"></textarea></label><div class="form-row"><label>City<input name="city" placeholder="Kathmandu"></label><label>District<input name="district" placeholder="Bagmati"></label></div><label>Shop address<input name="address" placeholder="Neighbourhood or street"></label><div class="form-row"><label>Latitude<input name="latitude" type="number" step="any" value="27.7172" required></label><label>Longitude<input name="longitude" type="number" step="any" value="85.3240" required></label></div><label>Contact phone<input name="phone" autocomplete="tel"></label><p class="form-hint">Shop coordinates help customers discover nearby sellers. The defaults are Kathmandu; update them to your shop's location.</p><button class="button button-dark" type="submit">Open my shop <span>↗</span></button></form></div></section>`);
    document.querySelector("#shop-form").addEventListener("submit", async (event) => {
      event.preventDefault();
      const data = Object.fromEntries(new FormData(event.currentTarget));
      data.latitude = Number(data.latitude);
      data.longitude = Number(data.longitude);
      try {
        await request("/seller", { method: "POST", body: JSON.stringify(data) });
        showToast("Your seller studio is ready.");
        render();
      } catch (error) { showToast(error.message); }
    });
  }

  function renderSuccess(orderNumber) {
    shell(`<section class="section success-section"><span class="success-bloom">✓</span><span class="eyebrow">It's official</span><h1>Good finds are<br>on their way.</h1><p>Your order ${orderNumber ? `<strong>${escapeHtml(orderNumber)}</strong>` : ""} is placed. Your local shop will get it ready soon.</p><div class="success-actions"><a class="button button-dark" href="#/orders">Follow your orders <span>↗</span></a><a class="text-link" href="#/">Back to the market</a></div><small>Payment: cash on delivery</small></section>`);
  }

  async function render() {
    const raw = window.location.hash.replace(/^#\/?/, "");
    const [route, ...parts] = raw.split("/").map((part) => decodeURIComponent(part));
    try {
      if (route === "product" && parts[0]) {
        await loadCategories();
        await renderProduct(parts.join("/"));
      } else if (route === "category" && parts[0]) await renderHome(parts[0]);
      else if (route === "search" && parts[0]) await renderHome(undefined, parts.join("/"));
      else if (route === "discover") await renderHome();
      else if (route === "cart") await renderCart();
      else if (route === "checkout") await renderCheckout();
      else if (route === "orders") await renderOrders();
      else if (route === "login") renderAuth(false);
      else if (route === "register") renderAuth(true);
      else if (route === "account") await renderAccount();
      else if (route === "seller") await renderSeller();
      else if (route === "order-success") renderSuccess(parts[0]);
      else await renderHome();
    } catch (error) {
      console.error("Page render failed", error);
      shell(`<section class="section error-page">${pageTitle("A small hiccup", "That didn't quite work", error.message)}<button class="button button-dark" id="retry">Try again</button></section>`);
      document.querySelector("#retry").addEventListener("click", render);
    }
  }

  window.addEventListener("hashchange", render);
  render();
})();
