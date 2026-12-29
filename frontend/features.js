"use strict";
// Shops by distance, today's offers, recently viewed, password change, shop location, app install.
(function () {
  const bar = document.querySelector(".extras-bar");
  const inApp = Boolean(window.Capacitor);

  function dialog(html) {
    document.querySelector("#modal-content").innerHTML = html;
    document.querySelector("#product-modal").hidden = false;
  }
  function button(text, onClick) {
    const el = document.createElement("button");
    el.type = "button";
    el.className = "secondary";
    el.textContent = text;
    el.addEventListener("click", () => Promise.resolve(onClick()).catch((e) => toast(e.message)));
    bar.append(el);
    return el;
  }
  function position() {
    return new Promise((resolve, reject) => {
      if (!navigator.geolocation) return reject(new Error("Location is not available"));
      navigator.geolocation.getCurrentPosition((p) => resolve(p.coords), () => reject(new Error("Please allow location access")),
        { timeout: 15000 });
    });
  }
  function list(title, products) {
    return "<h2>" + title + '</h2><div class="grid">' +
      (products.length ? products.map(productCard).join("") : "<p>No products found.</p>") + "</div>";
  }

  button("Shops near me", async () => {
    const here = await position();
    async function show(radius) {
      const data = await api("/api/shops/near?lat=" + here.latitude + "&lng=" + here.longitude + "&radius_km=" + radius);
      dialog('<h2 id="modal-title">Shops near me</h2><label>Within <select id="near-radius">' +
        [1, 5, 10, 25, 50].map((r) => "<option" + (r === radius ? " selected" : "") + ">" + r + "</option>").join("") +
        "</select> km</label>" + (data.data.map((s) => '<div class="card"><a href="#/shop/' + Number(s.id) + '"><strong data-no-translate>' + escapeHtml(s.name) + "</strong></a><p>" +
          Number(s.distance_km).toFixed(1) + " km · " + s.product_count + " products</p></div>").join("") ||
          "<p>No shops found in this distance.</p>"));
      document.querySelector("#near-radius").addEventListener("change", (e) => show(Number(e.target.value)).catch((x) => toast(x.message)));
    }
    await show(10);
  });

  button("Today's offers", async () => {
    const data = await api("/api/products?discount=true&per_page=40");
    state.products = [...data.data, ...state.products];
    dialog(list("Today's offers", data.data));
  });

  button("Recently viewed", async () => {
    const ids = JSON.parse(localStorage.getItem("aruvaam_recent") || "[]");
    const results = await Promise.allSettled(ids.map((id) => api("/api/products/" + id)));
    const products = results.filter((r) => r.status === "fulfilled").map((r) => r.value);
    state.products = [...products, ...state.products];
    dialog(list("Recently viewed", products));
  });

  button("Change password", () => {
    if (!state.token) { navigate("auth"); return; }
    dialog('<h2 id="modal-title">Change password</h2><form id="password-form">' +
      '<label>Current password <input id="pw-old" type="password" required autocomplete="current-password"></label>' +
      '<label>New password <input id="pw-new" type="password" required minlength="8" maxlength="128" autocomplete="new-password"></label>' +
      '<button class="primary" type="submit">Save password</button></form>');
    document.querySelector("#password-form").addEventListener("submit", async (event) => {
      event.preventDefault();
      try {
        await api("/api/auth/password", { method: "POST", body: {
          current_password: document.querySelector("#pw-old").value, new_password: document.querySelector("#pw-new").value } });
        closeModal();
        toast("Password changed");
      } catch (e) { toast(e.message); }
    });
  });

  button("Set my shop location", async () => {
    if (!state.token) { navigate("auth"); return; }
    if (!confirm("Use where you are now as your shop's location?")) return;
    const here = await position();
    await api("/api/seller/location", { method: "PUT", body: { latitude: here.latitude, longitude: here.longitude } });
    toast("Shop location saved");
  });

  // A card opened from a list in the dialog should not stay covered by it.
  window.addEventListener("hashchange", () => {
    closeModal();
    const match = location.hash.match(/^#\/product\/(\d+)/);
    if (!match) return;
    const id = Number(match[1]);
    const ids = JSON.parse(localStorage.getItem("aruvaam_recent") || "[]").filter((x) => x !== id);
    localStorage.setItem("aruvaam_recent", JSON.stringify([id, ...ids].slice(0, 8)));
  });

  document.querySelector("#forgot-btn").addEventListener("click", () => {
    dialog('<h2 id="modal-title">Reset password</h2><form id="forgot-form" class="form">' +
      '<label>Email <input id="forgot-email" type="email" required autocomplete="email"></label>' +
      '<button class="primary" type="submit">Email me a reset link</button></form>');
    document.querySelector("#forgot-email").value = document.querySelector("#auth-email").value;
    document.querySelector("#forgot-form").addEventListener("submit", async (event) => {
      event.preventDefault();
      try {
        await api("/api/auth/forgot", { method: "POST", body: { email: document.querySelector("#forgot-email").value } });
        closeModal();
        toast("If that email has an account, a reset link is on its way.");
      } catch (e) { toast(e.message); }
    });
  });

  // Opened from the link in the reset email: #/reset?token=...
  function showReset() {
    if (!location.hash.startsWith("#/reset?")) return;
    const token = new URLSearchParams(location.hash.split("?")[1]).get("token") || "";
    dialog('<h2 id="modal-title">Choose a new password</h2><form id="reset-form" class="form">' +
      '<label>New password <input id="reset-password" type="password" required minlength="8" maxlength="128" autocomplete="new-password"></label>' +
      '<button class="primary" type="submit">Save password</button></form>');
    document.querySelector("#reset-form").addEventListener("submit", async (event) => {
      event.preventDefault();
      try {
        await api("/api/auth/reset", { method: "POST", body: { token, password: document.querySelector("#reset-password").value } });
        clearSession();
        closeModal();
        toast("Password changed. Sign in with your new password.");
        navigate("auth");
      } catch (e) { toast(e.message); }
    });
  }
  window.addEventListener("hashchange", showReset);
  showReset();

  if (inApp) {
    button("Server address", () => {
      const next = prompt("Address of your Aruvaam server", API);
      if (next === null) return;
      localStorage.setItem("aruvaam_api", next.trim());
      location.reload();
    });
  } else if ("serviceWorker" in navigator && location.protocol.startsWith("http")) {
    navigator.serviceWorker.register("sw.js").catch(() => {});
  }
})();
