"use strict";
// Public page of one seller's shop: #/shop/ID. Loaded after phase3.js.
(function () {
  const esc = escapeHtml;

  async function loadShop(id) {
    const host = $("#view-shop");
    host.innerHTML = '<div class="state">Loading...</div>';
    try {
      const [shop, list] = await Promise.all([api("/api/shops/" + id), api("/api/products?per_page=48&shop_id=" + id)]);
      if (location.hash !== "#/shop/" + id) return;
      const products = list.data || [];
      state.products = [...products, ...state.products];
      const image = (url, className) => url ? '<img class="' + className + '" src="' + esc(imageSrc(url)) + '" alt="">' : "";
      const place = [shop.street_address, shop.municipality, shop.district].filter(Boolean).join(", ");
      const about = (title, value) => value
        ? '<article class="card"><h2>' + title + "</h2><p data-no-translate>" + esc(value) + "</p></article>" : "";
      host.innerHTML = image(shop.banner_url, "shop-banner") +
        '<div class="shop-head">' + image(shop.logo_url, "shop-logo") + "<div>" +
          "<h1 data-no-translate>" + esc(shop.name) + "</h1>" +
          '<p class="muted">' + (shop.rating_count ? "★ " + Number(shop.rating_avg).toFixed(1) + " (" + shop.rating_count + ") · " : "") +
            "<span>" + shop.product_count + " products</span></p>" +
          (place ? '<p class="muted" data-no-translate>' + esc(place) + "</p>" : "") +
        "</div></div>" +
        (shop.description ? "<p data-no-translate>" + esc(shop.description) + "</p>" : "") +
        '<div class="actions">' +
          (shop.phone ? '<a class="link-btn" href="tel:' + esc(shop.phone.replace(/[^0-9+]/g, "")) + '">Call</a>' : "") +
          '<button class="secondary" type="button" id="share-shop">Share shop</button></div>' +
        (shop.vacation_mode
          ? '<div class="state"><strong>This shop is taking a break and is not accepting orders.</strong>' +
            (shop.vacation_message ? "<p data-no-translate>" + esc(shop.vacation_message) + "</p>" : "") + "</div>"
          : "<h2>Products</h2>" + (products.length
            ? '<div class="grid">' + products.map(productCard).join("") + "</div>"
            : '<div class="state">No products found.</div>')) +
        about("Shipping policy", shop.shipping_policy) + about("Return policy", shop.return_policy);
      $("#share-shop").addEventListener("click", async () => {
        try {
          if (navigator.share) await navigator.share({ title: shop.name, url: location.href });
          else { await navigator.clipboard.writeText(location.href); toast("Link copied"); }
        } catch (_) { /* sharing was closed */ }
      });
    } catch (err) {
      host.innerHTML = '<div class="state">' + esc(err.message) + "</div>";
    }
  }

  const otherRoutes = window.renderPhase3Route;
  window.renderPhase3Route = function (route) {
    const match = route.match(/^shop\/(\d+)$/);
    if (match) { showView("shop"); loadShop(Number(match[1])); return true; }
    return otherRoutes(route);
  };

  // app.js draws the first page before these routes exist, so a shared link is drawn again here.
  if (location.hash.length > 2) renderRoute();

  // Seller center: shop logo and cover photo.
  document.addEventListener("change", async (event) => {
    const input = event.target.closest("[data-shop-image]");
    if (!input || !input.files[0]) return;
    try {
      const url = await uploadPhoto(input.files[0]);
      await api("/api/seller/onboarding", { method: "PATCH", body: { [input.dataset.shopImage]: url } });
      input.value = "";
      toast("Shop updated");
    } catch (err) {
      toast(err.message);
    }
  });
})();
