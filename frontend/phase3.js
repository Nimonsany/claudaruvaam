
// Phase 3 screens: product detail, wishlist, notifications, account,
// returns/disputes, seller earnings and admin. Loaded after app.js and
// reuses its state/api/toast/productCard helpers.
(function () {
  const rows = (data) => Array.isArray(data) ? data : (data && data.data) || [];
  const esc = escapeHtml;
  const money = (v) => formatRs(Number(v || 0));
  const when = (v) => v ? new Date(v).toLocaleString() : "";
  const badge = (v) => '<span class="badge">' + esc(String(v || "")) + "</span>";
  function requireAuth(view) {
    if (state.user) return true;
    navigate("auth"); toast("Sign in to continue"); return false;
  }
  function genericCard(item, actions) {
    const skip = new Set(["password_hash", "raw_response", "metadata", "details"]);
    const lines = Object.entries(item || {}).filter(([k, v]) => !skip.has(k) && v !== null && typeof v !== "object")
      .slice(0, 10).map(([k, v]) => '<div class="row"><span class="muted">' + esc(k.replaceAll("_", " ")) + "</span><span>" +
        esc(k.endsWith("_paisa") ? money(v) : k.endsWith("_at") ? when(v) : String(v)) + "</span></div>").join("");
    return '<article class="order-card"><div class="row" style="padding:0"><strong>#' + esc(item.id ?? "") + "</strong>" +
      (item.status ? badge(item.status) : "") + "</div>" + lines + (actions || "") + "</article>";
  }
  function decisionButtons(kind, id, actions) {
    return '<div class="actions">' + actions.map((a) =>
      '<button class="secondary" type="button" data-p3="' + kind + '" data-id="' + id + '" data-decision="' + a + '">' + a.replaceAll("_", " ") + "</button>").join("") + "</div>";
  }

  window.startOnlinePayment = function (payment) {
    if (!payment) return;
    if (payment.provider === "khalti" && payment.payment_url) { location.href = payment.payment_url; return; }
    if (payment.provider === "esewa" && payment.form_url && payment.fields) {
      const form = document.createElement("form");
      form.method = "POST"; form.action = payment.form_url;
      Object.entries(payment.fields).forEach(([name, value]) => {
        const input = document.createElement("input");
        input.type = "hidden"; input.name = name; input.value = value; form.appendChild(input);
      });
      document.body.appendChild(form); form.submit(); return;
    }
    toast("Payment could not start. Use Pay now on your order.");
    navigate("orders");
  };

  async function loadHomeSections() {
    if (document.querySelector("#home-sections")) return;
    const host = document.querySelector("#view-home .container") || document.querySelector("#view-home");
    if (!host) return;
    const section = document.createElement("div"); section.id = "home-sections";
    host.prepend(section);
    try {
      const home = await api("/api/home");
      state.products = [...(home.flash_products || []), ...(home.best_sellers || []), ...state.products];
      const block = (title, items) => items && items.length ?
        "<h2>" + esc(title) + '</h2><div class="grid">' + items.slice(0, 8).map(productCard).join("") + "</div>" : "";
      section.innerHTML =
        (home.banners || []).map((b) => '<div class="card banner-card" data-no-translate><strong>' + esc(b.title) + "</strong><p>" + esc(b.subtitle || "") + "</p></div>").join("") +
        (home.flash_sale ? "<p class=\"badge\">Flash sale: " + esc(home.flash_sale.title) + " ends " + when(home.flash_sale.ends_at) + "</p>" : "") +
        block("Flash sale", home.flash_products) + block("Best sellers", home.best_sellers) +
        block("Top rated", home.top_rated) + block("New arrivals", home.new_arrivals) +
        ((home.shops || []).length ? "<h2>Popular shops</h2><div class=\"grid\">" + home.shops.map((s) =>
          '<article class="card"><a href="#/shop/' + Number(s.id) + '"><strong data-no-translate>' + esc(s.name) + '</strong></a><p class="muted">' + esc(s.municipality || s.district || "") +
          " · ★ " + Number(s.rating_avg || 0).toFixed(1) + " · " + s.product_count + " products</p></article>").join("") + "</div>" : "");
    } catch (_) { /* catalog below still works */ }
  }

  let currentProduct = null;
  async function loadProduct(id) {
    const host = $("#product-detail"); host.innerHTML = '<div class="state">Loading product...</div>';
    try {
      const [product, reviews, questions] = await Promise.all([
        api("/api/products/" + id), api("/api/products/" + id + "/reviews"), api("/api/products/" + id + "/questions")]);
      currentProduct = product;
      if (!state.products.some((p) => p.id === product.id)) state.products.push(product);
      const images = (product.images || []).map((i) => i.url || i).filter(Boolean);
      if (!images.length && product.image_url) images.push(product.image_url);
      const variants = product.variants || [];
      host.innerHTML = '<button class="link-btn" type="button" onclick="location.hash=\'#/\'">← Back to products</button>' +
        '<div class="two-col"><div>' + (images.length ? images.map((u) => '<img class="detail-img" src="' + esc(imageSrc(u)) + '" alt="">').join("") : mediaHtml(product, "modal-media")) + "</div>" +
        "<div><p class=\"muted\"><a href='#/shop/" + Number(product.shop_id) + "' data-no-translate>" + esc(product.shop_name || "") + "</a> · <span>" + esc(product.category_name || "") + "</span></p><h1 data-no-translate>" + esc(product.name) + "</h1>" +
        '<div class="price">' + money(product.effective_price_paisa ?? product.price_paisa) + "</div>" +
        (product.rating_count ? "<p>★ " + Number(product.rating_avg || 0).toFixed(1) + " from " + product.rating_count + " reviews</p>" : "") +
        (product.description ? "<p data-no-translate>" + esc(product.description) + "</p>" : "<p>No description provided.</p>") +
        (product.highlights ? "<p>" + esc(product.highlights) + "</p>" : "") +
        (variants.length ? '<label>Variant <select id="variant-select">' + variants.map((v) =>
          '<option value="' + v.id + '" data-price="' + (v.price_paisa ?? product.price_paisa) + '" data-name="' + esc(v.name) + '">' +
          esc(v.name) + " — " + money(v.price_paisa ?? product.price_paisa) + " (stock " + v.stock + ")</option>").join("") + "</select></label>" : "") +
        '<label>Quantity <input id="detail-qty" type="number" min="1" max="99" value="1"></label>' +
        '<div class="actions"><button class="primary" type="button" data-p3="add-variant" data-id="' + product.id + '">Add to cart</button>' +
        '<button class="secondary" type="button" data-action="wishlist" data-id="' + product.id + '">♡ Wishlist</button></div>' +
        (product.return_policy ? "<p class=\"muted\">Returns: " + esc(product.return_policy) + "</p>" : "") +
        "</div></div>" +
        "<h2>Reviews</h2><div class=\"stack\">" + (rows(reviews).map((r) =>
          '<article class="card"><strong>' + "★".repeat(r.rating) + "</strong> " + esc(r.title || "") +
          '<p>' + esc(r.body || "") + '</p><p class="muted small">' + esc(r.customer_name || "Verified buyer") + " · " + when(r.created_at) + "</p>" +
          (r.seller_response ? '<p><strong>Seller:</strong> ' + esc(r.seller_response) + "</p>" : "") +
          '<button class="link-btn" type="button" data-p3="helpful" data-id="' + r.id + '">Helpful (' + (r.helpful_count || 0) + ')</button> ' +
          '<button class="link-btn" type="button" data-p3="report-review" data-id="' + r.id + '">Report</button></article>').join("") || '<div class="state">No reviews yet.</div>') + "</div>" +
        '<form id="review-form" class="card form"><h3>Review a delivered item</h3>' +
        '<label>Order item ID (shown under Track on your order) <input id="review-item" type="number" required></label>' +
        '<label>Rating <select id="review-rating"><option>5</option><option>4</option><option>3</option><option>2</option><option>1</option></select></label>' +
        '<label>Title <input id="review-title"></label><label>Review <textarea id="review-body" rows="3"></textarea></label>' +
        '<button class="primary" type="submit">Submit review</button></form>' +
        "<h2>Questions</h2><div class=\"stack\">" + (rows(questions).map((q) =>
          '<article class="card"><strong>' + esc(q.question) + '</strong><p class="muted small">' + esc(q.customer_name || "") + " · " + when(q.created_at) + "</p>" +
          (q.answers || []).map((a) => "<p>" + esc(a.answer) + "</p>").join("") + "</article>").join("") || '<div class="state">No questions yet.</div>') + "</div>" +
        '<form id="question-form" class="card form"><label>Ask the seller <input id="question-text" required minlength="3"></label><button class="secondary" type="submit">Ask question</button></form>';
      $("#review-form").addEventListener("submit", async (e) => { e.preventDefault();
        try { await api("/api/products/" + id + "/reviews", { method: "POST", body: {
          order_item_id: Number($("#review-item").value), rating: Number($("#review-rating").value),
          title: $("#review-title").value || null, body: $("#review-body").value || null } });
          toast("Review published"); loadProduct(id); } catch (err) { toast(err.message); } });
      $("#question-form").addEventListener("submit", async (e) => { e.preventDefault();
        try { await api("/api/products/" + id + "/questions", { method: "POST", body: { question: $("#question-text").value } });
          toast("Question posted"); loadProduct(id); } catch (err) { toast(err.message); } });
    } catch (err) { host.innerHTML = '<div class="state">' + esc(err.message) + "</div>"; }
  }

  async function loadWishlist() {
    try { const data = await api("/api/wishlist"); const items = rows(data);
      state.products = [...items, ...state.products];
      setState("#wishlist-state", items.length ? "" : "<strong>Your wishlist is empty.</strong>");
      $("#wishlist-grid").innerHTML = items.map((p) => productCard(p) +
        '<button class="link-btn" type="button" data-p3="unwishlist" data-id="' + p.id + '">Remove from wishlist</button>').join("");
    } catch (err) { setState("#wishlist-state", esc(err.message)); }
  }
  async function loadNotifications() {
    try { const [data, prefs] = await Promise.all([api("/api/notifications"), api("/api/notification-preferences")]);
      $("#notifications-list").innerHTML = rows(data).map((n) =>
        '<article class="card' + (n.is_read ? "" : " unread") + '"><strong>' + esc(n.title) + "</strong><p>" + esc(n.body) + '</p><p class="muted small">' + when(n.created_at) + "</p>" +
        (n.link ? '<a class="link-btn" href="' + esc(n.link) + '">Open</a> ' : "") +
        (n.is_read ? "" : '<button class="link-btn" type="button" data-p3="read-notification" data-id="' + n.id + '">Mark read</button>') + "</article>").join("") ||
        '<div class="state">No notifications.</div>';
      $("#pref-email").checked = !!prefs.email_enabled; $("#pref-orders").checked = !!prefs.order_updates;
      $("#pref-promotions").checked = !!prefs.promotions; $("#pref-seller").checked = !!prefs.seller_alerts;
    } catch (err) { $("#notifications-list").innerHTML = '<div class="state">' + esc(err.message) + "</div>"; }
  }
  async function loadAccount() {
    try { const data = await api("/api/account/addresses");
      $("#addresses-list").innerHTML = rows(data).map((a) => genericCard(a,
        '<button class="link-btn" type="button" data-p3="delete-address" data-id="' + a.id + '">Delete</button>')).join("") ||
        '<div class="state">No saved addresses.</div>';
    } catch (err) { $("#addresses-list").innerHTML = '<div class="state">' + esc(err.message) + "</div>"; }
  }
  async function loadReturns() {
    try { const [rets, disputes] = await Promise.all([api("/api/returns"), api("/api/disputes")]);
      $("#returns-list").innerHTML = rows(rets).map((r) => genericCard(r)).join("") || '<div class="state">No returns.</div>';
      $("#disputes-list").innerHTML = rows(disputes).map((d) => genericCard(d,
        (d.messages || []).map((m) => "<p><strong>" + esc(m.sender_role) + ":</strong> " + esc(m.message) + "</p>").join("") +
        '<div class="actions"><input id="dispute-msg-' + d.id + '" placeholder="Reply"><button class="secondary" type="button" data-p3="dispute-message" data-id="' + d.id + '">Send</button></div>')).join("") ||
        '<div class="state">No disputes.</div>';
    } catch (err) { $("#returns-list").innerHTML = '<div class="state">' + esc(err.message) + "</div>"; }
  }
  async function loadPaymentResult(route) {
    const params = new URLSearchParams(route.split("?")[1] || "");
    const attempt = params.get("attempt");
    const host = $("#payment-result");
    if (!attempt) { host.textContent = "Payment status: " + (params.get("status") || "unknown"); return; }
    host.textContent = "Verifying payment...";
    try { const data = await api("/api/payments/" + encodeURIComponent(attempt) + "/verify", { method: "POST", body: {} });
      host.innerHTML = "<strong>Payment " + esc(data.status || params.get("status") || "") + "</strong><p>" +
        esc((data.attempt || {}).provider || "") + " · " + money((data.attempt || {}).amount_paisa) + "</p>";
    } catch (err) { host.textContent = err.message; }
  }

  async function loadSellerExtra() {
    const host = $("#seller-extra"); host.innerHTML = '<div class="state">Loading...</div>';
    try {
      const [dash, earnings, onboarding, rets, disputes, coupons, reviews] = await Promise.all([
        api("/api/seller/dashboard"), api("/api/seller/earnings"), api("/api/seller/onboarding"),
        api("/api/seller/returns"), api("/api/seller/disputes"), api("/api/seller/coupons"), api("/api/seller/reviews")]);
      const b = earnings.balance || {};
      host.innerHTML =
        '<div class="grid">' +
        [["Available", b.available_paisa], ["Pending reserve", b.pending_paisa], ["Settled unpaid", b.settled_unpaid_paisa], ["Paid out", b.paid_out_paisa],
         ["Sales today", dash.sales_today_paisa], ["Sales 30 days", dash.sales_month_paisa]].map(([label, v]) =>
          '<article class="card"><span class="muted">' + label + '</span><div class="price">' + money(v) + "</div></article>").join("") + "</div>" +
        '<form id="payout-form" class="card form"><h2>Request payout</h2><label>Amount (Rs) <input id="payout-amount" type="number" min="100" step="0.01" required></label><button class="primary" type="submit">Request payout</button></form>' +
        "<h2>Payout requests</h2><div class=\"stack\">" + (earnings.payout_requests || []).map((r) => genericCard(r)).join("") + "</div>" +
        "<h2>Ledger</h2><div class=\"stack\">" + (earnings.ledger || []).slice(0, 30).map((r) => genericCard(r)).join("") + "</div>" +
        '<form id="onboarding-form" class="card form"><h2>Onboarding and payout account</h2>' +
        ["legal_name", "pan_vat_number", "citizenship_front_url", "citizenship_back_url", "business_registration_url"].map((f) =>
          '<label>' + f.replaceAll("_", " ") + ' <input id="ob-' + f + '" value="' + esc((onboarding.profile || {})[f] || "") + '"></label>').join("") +
        '<label>Payout method <select id="ob-method"><option>bank</option><option>esewa</option><option>khalti</option></select></label>' +
        '<label>Account name <input id="ob-account-name"></label><label>Account number <input id="ob-account-number"></label><label>Bank name <input id="ob-bank"></label>' +
        '<label>Logo URL <input id="ob-logo"></label><label>Banner URL <input id="ob-banner"></label>' +
        '<label>Return policy <textarea id="ob-return-policy"></textarea></label><label>Shipping policy <textarea id="ob-shipping-policy"></textarea></label>' +
        '<button class="primary" type="submit">Save onboarding</button></form>' +
        '<form id="vacation-form" class="card form"><h2>Vacation mode</h2><label class="check"><input type="checkbox" id="vacation-on"> Pause new orders</label>' +
        '<label>Message <input id="vacation-message"></label><button class="secondary" type="submit">Save</button></form>' +
        '<form id="coupon-form" class="card form"><h2>Create shop coupon</h2><label>Code <input id="coupon-code" required></label>' +
        '<label>Type <select id="coupon-type"><option value="percent">Percent</option><option value="fixed">Fixed Rs</option></select></label>' +
        '<label>Value <input id="coupon-value" type="number" min="1" required></label><button class="secondary" type="submit">Create coupon</button></form>' +
        "<h2>Coupons</h2><div class=\"stack\">" + rows(coupons).map((c) => genericCard(c,
          '<button class="link-btn" type="button" data-p3="delete-coupon" data-id="' + c.id + '">Deactivate</button>')).join("") + "</div>" +
        "<h2>Returns</h2><div class=\"stack\">" + rows(rets).map((r) => genericCard(r, decisionButtons("seller-return", r.id, ["approve", "reject", "received", "inspect"]))).join("") + "</div>" +
        "<h2>Disputes</h2><div class=\"stack\">" + rows(disputes).map((d) => genericCard(d,
          '<div class="actions"><input id="dispute-msg-' + d.id + '" placeholder="Reply"><button class="secondary" type="button" data-p3="dispute-message" data-id="' + d.id + '">Send</button></div>')).join("") + "</div>" +
        "<h2>Reviews</h2><div class=\"stack\">" + rows(reviews).map((r) => genericCard(r,
          '<div class="actions"><input id="review-reply-' + r.id + '" placeholder="Reply to review"><button class="secondary" type="button" data-p3="review-reply" data-id="' + r.id + '">Reply</button></div>')).join("") + "</div>";
      const submit = (id, fn) => { const el = document.querySelector(id); if (el) el.addEventListener("submit", async (e) => { e.preventDefault(); try { await fn(); toast("Saved"); loadSellerExtra(); } catch (err) { toast(err.message); } }); };
      submit("#payout-form", () => api("/api/seller/payout-requests", { method: "POST", body: { amount_paisa: Math.round(Number($("#payout-amount").value) * 100) } }));
      submit("#onboarding-form", () => api("/api/seller/onboarding", { method: "PATCH", body: {
        legal_name: $("#ob-legal_name").value || null, pan_vat_number: $("#ob-pan_vat_number").value || null,
        citizenship_front_url: $("#ob-citizenship_front_url").value || null, citizenship_back_url: $("#ob-citizenship_back_url").value || null,
        business_registration_url: $("#ob-business_registration_url").value || null, payout_method: $("#ob-method").value,
        payout_account_name: $("#ob-account-name").value || null, payout_account_number: $("#ob-account-number").value || null,
        payout_bank_name: $("#ob-bank").value || null, logo_url: $("#ob-logo").value || null, banner_url: $("#ob-banner").value || null,
        return_policy: $("#ob-return-policy").value || null, shipping_policy: $("#ob-shipping-policy").value || null } }));
      submit("#vacation-form", () => api("/api/seller/vacation", { method: "PATCH", body: { vacation_mode: $("#vacation-on").checked, vacation_message: $("#vacation-message").value || null } }));
      submit("#coupon-form", () => api("/api/seller/coupons", { method: "POST", body: { code: $("#coupon-code").value,
        discount_type: $("#coupon-type").value, discount_value: $("#coupon-type").value === "fixed" ? Math.round(Number($("#coupon-value").value) * 100) : Number($("#coupon-value").value) } }));
    } catch (err) { host.innerHTML = '<div class="state">' + esc(err.message) + "</div>"; }
  }

  const adminTabs = {
    dashboard: ["/api/admin/dashboard", []], users: ["/api/admin/users", []], sellers: ["/api/admin/sellers", ["approve", "reject", "suspend", "reactivate"]],
    products: ["/api/admin/products", ["approve", "reject", "hide"]], orders: ["/api/admin/orders", []],
    payments: ["/api/admin/payments", []], refunds: ["/api/admin/refunds", ["approve", "process", "complete", "reject"]],
    returns: ["/api/admin/returns", []], disputes: ["/api/admin/disputes", ["under_review", "resolve_refund", "resolve_no_refund", "close"]],
    payouts: ["/api/admin/payouts", ["approve", "paid", "reject"]], coupons: ["/api/admin/coupons", []],
    "flash-sales": ["/api/admin/flash-sales", []], banners: ["/api/admin/banners", []],
    "delivery-rates": ["/api/admin/delivery-rates", []], "commission-rules": ["/api/admin/commission-rules", []],
    reviews: ["/api/admin/reviews", ["approve", "reject"]], "audit-logs": ["/api/admin/audit-logs", []],
  };
  let adminTab = "dashboard";
  async function loadAdmin() {
    $("#admin-tabs").innerHTML = Object.keys(adminTabs).map((t) =>
      '<button class="chip' + (t === adminTab ? " active" : "") + '" type="button" data-p3="admin-tab" data-tab="' + t + '">' + t.replaceAll("-", " ") + "</button>").join("");
    const [url, decisions] = adminTabs[adminTab];
    $("#admin-content").innerHTML = '<div class="state">Loading...</div>';
    try {
      const data = await api(url);
      if (adminTab === "dashboard") {
        $("#admin-content").innerHTML = '<div class="grid">' + Object.entries(data).filter(([, v]) => typeof v === "number").map(([k, v]) =>
          '<article class="card"><span class="muted">' + esc(k.replaceAll("_", " ")) + '</span><div class="price">' + (k.endsWith("_paisa") ? money(v) : v) + "</div></article>").join("") + "</div>" +
          "<h2>Recent orders</h2>" + (data.recent_orders || []).map((o) => genericCard(o)).join("");
        return;
      }
      const createBtn = ["coupons", "flash-sales", "banners", "delivery-rates", "commission-rules"].includes(adminTab) ?
        '<button class="primary" type="button" data-p3="admin-create">Create ' + adminTab.replaceAll("-", " ") + "</button>" : "";
      $("#admin-content").innerHTML = createBtn + (rows(data).map((item) =>
        genericCard(item, decisions.length ? decisionButtons("admin-decision", item.id, decisions) : "")).join("") || '<div class="state">Nothing here.</div>');
    } catch (err) { $("#admin-content").innerHTML = '<div class="state">' + esc(err.message) + "</div>"; }
  }
  async function adminCreate() {
    const ask = (label, fallback = "") => { const v = prompt(label, fallback); if (v === null) throw new Error("Cancelled"); return v; };
    let url, body;
    if (adminTab === "coupons") { url = "/api/admin/coupons"; body = { code: ask("Coupon code"), discount_type: ask("percent or fixed", "percent"), discount_value: Number(ask("Value (percent, or paisa for fixed)", "10")) }; }
    else if (adminTab === "flash-sales") { url = "/api/admin/flash-sales"; body = { title: ask("Title"), starts_at: new Date(ask("Starts (ISO)", new Date().toISOString())).toISOString(), ends_at: new Date(ask("Ends (ISO)", new Date(Date.now() + 86400000).toISOString())).toISOString(), is_active: true }; }
    else if (adminTab === "banners") { url = "/api/admin/banners"; body = { title: ask("Title"), subtitle: ask("Subtitle"), image_url: ask("Image URL") || null, link_url: ask("Link URL", "#/") || null, is_active: true }; }
    else if (adminTab === "delivery-rates") { url = "/api/admin/delivery-rates"; body = { district: ask("District"), municipality: ask("Municipality (blank for district-wide)") || null, fee_paisa: Math.round(Number(ask("Fee Rs", "150")) * 100), eta_min_days: 1, eta_max_days: 3, cod_available: true, is_active: true }; }
    else { url = "/api/admin/commission-rules"; body = { category_id: Number(ask("Category ID (blank for default)")) || null, commission_bps: Number(ask("Commission bps (1000 = 10%)", "1000")), payment_fee_bps: Number(ask("Payment fee bps", "0")), is_active: true }; }
    await api(url, { method: "POST", body }); toast("Created"); loadAdmin();
  }

  window.renderPhase3Route = function (route) {
    const [name, arg] = route.split("/");
    const simple = { wishlist: ["wishlist", loadWishlist], notifications: ["notifications", loadNotifications],
      account: ["account", loadAccount], returns: ["returns", loadReturns],
      "seller-extra": ["seller-extra", loadSellerExtra], admin: ["admin", loadAdmin] };
    if (name === "product" && arg) { showView("product"); loadProduct(Number(arg)); return true; }
    if (name === "payment-result" || route.startsWith("payment-result")) { showView("payment-result"); loadPaymentResult(route); return true; }
    if (simple[name]) { if (!requireAuth(name)) return true; showView(simple[name][0]); simple[name][1](); return true; }
    if (name === "home" || route === "") loadHomeSections();
    return false;
  };

  document.addEventListener("click", async (event) => {
    const wishlistBtn = event.target.closest('[data-action="wishlist"]');
    const detailsBtn = event.target.closest('[data-action="details"]');
    if (detailsBtn) { event.stopImmediatePropagation(); location.hash = "#/product/" + detailsBtn.dataset.id; return; }
    const btn = event.target.closest("[data-p3], [data-action='timeline'], [data-action='pay-order'], [data-action='return-order'], [data-action='dispute-order']");
    try {
      if (wishlistBtn) {
        if (!requireAuth()) return;
        await api("/api/wishlist/" + wishlistBtn.dataset.id, { method: "POST", body: {} }); toast("Saved to wishlist"); return;
      }
      if (!btn) return;
      const id = Number(btn.dataset.id || 0); const kind = btn.dataset.p3 || btn.dataset.action;
      if (kind === "add-variant" && currentProduct) {
        const select = $("#variant-select");
        const product = { ...currentProduct, variant_id: select ? Number(select.value) : null,
          variant_name: select ? select.selectedOptions[0].dataset.name : "",
          price_paisa: select ? Number(select.selectedOptions[0].dataset.price) : currentProduct.price_paisa };
        addToCart(product, Math.max(1, Number($("#detail-qty").value || 1)));
      }
      if (kind === "unwishlist") { await api("/api/wishlist/" + id, { method: "DELETE" }); loadWishlist(); }
      if (kind === "helpful") { await api("/api/reviews/" + id + "/helpful", { method: "POST", body: {} }); toast("Thanks for the feedback"); }
      if (kind === "report-review") { const reason = prompt("Why are you reporting this review?"); if (reason) await api("/api/reviews/" + id + "/report", { method: "POST", body: { reason } }); }
      if (kind === "read-notification") { await api("/api/notifications/" + id + "/read", { method: "POST", body: {} }); loadNotifications(); }
      if (kind === "delete-address") { await api("/api/account/addresses/" + id, { method: "DELETE" }); loadAccount(); }
      if (kind === "dispute-message") { const input = $("#dispute-msg-" + id); await api("/api/disputes/" + id + "/messages", { method: "POST", body: { message: input.value } }); toast("Message sent"); }
      if (kind === "seller-return") { await api("/api/seller/returns/" + id + "/decision", { method: "POST", body: { action: btn.dataset.decision, note: prompt("Note (optional)") || null } }); loadSellerExtra(); }
      if (kind === "delete-coupon") { await api("/api/seller/coupons/" + id, { method: "DELETE" }); loadSellerExtra(); }
      if (kind === "review-reply") { await api("/api/seller/reviews/" + id + "/reply", { method: "POST", body: { reply: $("#review-reply-" + id).value } }); loadSellerExtra(); }
      if (kind === "admin-tab") { adminTab = btn.dataset.tab; loadAdmin(); }
      if (kind === "admin-create") await adminCreate();
      if (kind === "admin-decision") {
        const action = btn.dataset.decision;
        const urls = { sellers: "/api/admin/sellers/" + id + "/decision", products: "/api/admin/products/" + id + "/decision",
          refunds: "/api/admin/refunds/" + id + "/decision", disputes: "/api/admin/disputes/" + id + "/decision",
          payouts: "/api/admin/payouts/" + id + "/decision", reviews: "/api/admin/reviews/" + id + "/decision" };
        const body = { action, note: prompt("Note (optional)") || null };
        if (adminTab === "payouts" && action === "paid") body.provider_ref = prompt("Provider / bank reference") || null;
        if (adminTab === "refunds" && action === "complete") body.provider_ref = prompt("Provider reference") || null;
        if (adminTab === "disputes" && action === "resolve_refund") body.refund_amount_paisa = Math.round(Number(prompt("Refund amount Rs")) * 100);
        await api(urls[adminTab], { method: "POST", body }); toast("Done"); loadAdmin();
      }
      if (kind === "timeline") {
        const data = await api("/api/orders/" + id + "/timeline");
        $("#order-extra-" + id).innerHTML = "<h3>Tracking</h3>" + (data.shipment ? genericCard(data.shipment) : "") +
          (data.events || []).map((e) => "<p>" + badge(e.to_status || e.event_type) + " " + esc(e.message || "") + ' <span class="muted small">' + when(e.created_at) + "</span></p>").join("") +
          ((data.reviewable_items || []).length ? "<p class=\"muted\">Reviewable order item IDs: " + data.reviewable_items.map((i) => i.id ?? i.order_item_id).join(", ") + "</p>" : "");
      }
      if (kind === "pay-order") {
        const method = prompt("Pay with esewa or khalti?", "esewa"); if (!method) return;
        const payment = await api("/api/checkout/" + id + "/pay", { method: "POST", body: { payment_method: method.toLowerCase() } });
        window.startOnlinePayment(payment);
      }
      if (kind === "return-order") {
        const itemId = Number(prompt("Order item ID to return (see Track)")); if (!itemId) return;
        const reason = prompt("Reason: damaged, wrong_item, not_as_described, missing_item, quality_issue, changed_mind, other", "damaged");
        await api("/api/orders/" + id + "/returns", { method: "POST", body: { reason, description: prompt("Describe the issue") || null,
          items: [{ order_item_id: itemId, quantity: 1 }] } });
        toast("Return requested"); location.hash = "#/returns";
      }
      if (kind === "dispute-order") {
        const type = prompt("Type: not_received, damaged, wrong_item, refund_not_received, seller_unresponsive, other", "other");
        const description = prompt("Describe the problem"); if (!description) return;
        await api("/api/disputes", { method: "POST", body: { order_id: id, type, description } });
        toast("Dispute opened"); location.hash = "#/returns";
      }
    } catch (err) { if (err.message !== "Cancelled") toast(err.message); }
  }, true);

  const bind = (selector, eventName, fn) => { const el = document.querySelector(selector); if (el) el.addEventListener(eventName, fn); };
  bind("#wishlist-btn", "click", () => navigate("wishlist"));
  bind("#notifications-btn", "click", () => navigate("notifications"));
  bind("#admin-btn", "click", () => navigate("admin"));
  bind("#account-btn", "click", () => { if (state.user) setTimeout(() => navigate("account"), 0); });
  bind("#read-all-btn", "click", async () => { await api("/api/notifications/read-all", { method: "POST", body: {} }); loadNotifications(); });
  bind("#prefs-form", "submit", async (e) => { e.preventDefault();
    await api("/api/notification-preferences", { method: "PATCH", body: { email_enabled: $("#pref-email").checked,
      order_updates: $("#pref-orders").checked, promotions: $("#pref-promotions").checked, seller_alerts: $("#pref-seller").checked } });
    toast("Preferences saved"); });
  bind("#address-form", "submit", async (e) => { e.preventDefault();
    try { await api("/api/account/addresses", { method: "POST", body: { label: $("#addr-label").value, full_name: $("#addr-name").value,
      phone: $("#addr-phone").value, district: $("#addr-district").value, municipality: $("#addr-municipality").value,
      ward: $("#addr-ward").value || null, street_address: $("#addr-street").value, landmark: $("#addr-landmark").value || null,
      is_default: $("#addr-default").checked } }); toast("Address saved"); loadAccount(); } catch (err) { toast(err.message); } });
  bind("#quote-btn", "click", async () => {
    try { const q = await api("/api/checkout/quote", { method: "POST", body: {
        items: state.cart.map((i) => ({ product_id: i.product_id, variant_id: i.variant_id || null, quantity: i.quantity })),
        district: $("#co-district").value, municipality: $("#co-municipality").value,
        payment_method: (document.querySelector('input[name="payment"]:checked') || {}).value || "cod",
        coupon_code: $("#co-coupon").value.trim() || null } });
      $("#quote-result").innerHTML = (q.shops || []).map((s) => '<div class="row"><span>' + esc(s.shop_name) + " delivery (" + s.eta_min_days + "-" + s.eta_max_days + " days)</span><strong>" + money(s.delivery_fee_paisa) + "</strong></div>").join("") +
        '<div class="row"><span>Discount</span><strong>-' + money(q.discount_paisa) + '</strong></div><div class="row"><strong>Total</strong><strong>' + money(q.total_paisa) + "</strong></div>";
    } catch (err) { toast(err.message); } });
  loadHomeSections();
})();
