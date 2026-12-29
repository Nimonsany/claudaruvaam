// Opens the website against the running API and fails on any script error.
const { chromium } = require("playwright");
(async () => {
  const browser = await chromium.launch();
  const page = await browser.newPage({ viewport: { width: 390, height: 844 } });
  const errors = [];
  page.on("pageerror", (e) => errors.push(e.message));
  page.on("response", (r) => { if (r.status() >= 500) errors.push(r.status() + " " + r.url()); });
  await page.goto("http://localhost:3000/#/");
  await page.waitForSelector("#product-grid .primary");
  await page.click("#lang-btn");
  await page.getByText("कार्टमा राख्नुहोस्").first().waitFor();
  await page.click("#lang-btn");
  await page.selectOption("#near-district", "Kaski");
  await page.getByText("No products found.").waitFor();
  await page.selectOption("#near-district", "");
  await page.locator("#product-grid [data-action=add]:not([disabled])").first().click();
  for (const route of ["cart", "auth", "checkout", "orders"]) {
    await page.goto("http://localhost:3000/#/" + route);
    await page.waitForTimeout(500);
  }
  await page.goto("http://localhost:3000/#/");
  await page.context().grantPermissions(["geolocation"]);
  await page.context().setGeolocation({ latitude: 27.68, longitude: 84.43 });
  for (const [name, heading] of [["Shops near me", "Shops near me"], ["Today's offers", "Today's offers"], ["Recently viewed", "Recently viewed"]]) {
    await page.locator(".extras-bar").getByRole("button", { name }).click();
    await page.locator("#modal-content h2", { hasText: heading }).waitFor();
    await page.locator("#product-modal [data-close-modal]").last().click();
  }
  await page.screenshot({ path: "home.png" });

  // A seller adds a product with a photo.
  const photo = await page.screenshot({ clip: { x: 0, y: 0, width: 300, height: 300 } });
  await page.goto("http://localhost:3000/#/auth");
  await page.click("#auth-toggle");
  await page.fill("#auth-name", "Photo Seller");
  await page.fill("#auth-email", `ui-${Date.now()}@example.com`);
  await page.fill("#auth-password", "password123");
  await page.selectOption("#auth-type", "seller");
  await page.click("#auth-submit");
  await page.fill("#shop-name", `Photo Shop ${Date.now()}`);
  await page.click("#shop-form button[type=submit]");
  await page.locator("#product-name").waitFor();
  await page.fill("#product-name", "Photo product");
  await page.fill("#product-price", "100");
  await page.fill("#product-stock", "3");
  await page.selectOption("#product-status", "draft");
  await page.setInputFiles("#product-photo", { name: "p.png", mimeType: "image/png", buffer: photo });
  await page.click("#product-form button[type=submit]");
  await page.locator("#seller-products", { hasText: "Photo product" }).waitFor();
  const saved = await page.evaluate(() => api("/api/seller/products").then((d) => d.data[0].image_url));
  if (!/^\/api\/uploads\/[0-9a-f]{32}$/.test(saved)) errors.push("photo not saved: " + saved);
  const width = await page.evaluate((url) => new Promise((done) => {
    const img = new Image();
    img.onload = () => done(img.naturalWidth);
    img.onerror = () => done(0);
    img.src = imageSrc(url);
  }), saved);
  if (width !== 300) errors.push("uploaded photo does not display: " + width);

  // The seller changes price, stock and description.
  await page.locator("#seller-products [data-action=edit-product]").first().click();
  await page.fill("#edit-price", "125.50");
  await page.fill("#edit-stock", "7");
  await page.fill("#edit-description", "<b>Fresh</b> stock");
  await page.click("#edit-form button[type=submit]");
  await page.locator("#seller-products", { hasText: "Stock 7" }).waitFor();
  const edited = await page.evaluate(() => api("/api/seller/products").then((d) => d.data[0]));
  if (edited.price_paisa !== 12550 || edited.description !== "<b>Fresh</b> stock" || edited.image_url !== saved) {
    errors.push("edit not saved: " + JSON.stringify(edited));
  }

  // In Nepali, report any English left on the screens shoppers and sellers use.
  await page.click("#lang-btn");
  const leftover = new Set();
  for (const route of ["", "cart", "checkout", "orders", "seller", "seller-extra", "account", "notifications", "returns", "wishlist", "product/1", "shop/1", "auth"]) {
    await page.goto("http://localhost:3000/#/" + route);
    await page.waitForTimeout(900);
    const found = await page.evaluate(() => {
      const out = [];
      const walker = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT);
      for (let node = walker.nextNode(); node; node = walker.nextNode()) {
        const parent = node.parentElement;
        if (parent.closest("script, style, textarea, #lang-btn, [data-no-translate]") || !parent.checkVisibility()) continue;
        if (/[A-Za-z]{3,}/.test(node.nodeValue.replace(/eSewa|Khalti|WELCOME10|JPEG|SEED_DEMO/g, ""))) out.push(node.nodeValue.trim());
      }
      return out;
    });
    found.forEach((t) => leftover.add((route || "home") + ": " + t));
  }
  console.log("Untranslated:", JSON.stringify([...leftover], null, 1));
  await page.click("#forgot-btn");
  await page.getByText("रिसेट लिङ्क इमेल गर्नुहोस्").waitFor();
  await page.locator("#product-modal [data-close-modal]").last().click();
  await page.goto("http://localhost:3000/#/reset?token=bad");
  await page.fill("#reset-password", "password12345");
  await page.click("#reset-form button[type=submit]");
  await page.getByText("रिसेट लिङ्क गलत वा म्याद सकिएको छ").waitFor();

  // A shared shop link opens the shop directly in a new tab.
  const visitor = await browser.newPage({ viewport: { width: 390, height: 844 } });
  visitor.on("pageerror", (e) => errors.push(e.message));
  await visitor.goto("http://localhost:3000/#/shop/1");
  await visitor.locator("#view-shop h1", { hasText: "Aruvaam Demo Store" }).waitFor();
  await visitor.locator("#view-shop .product-card").first().waitFor();
  await visitor.goto("http://localhost:3000/#/product/1");
  await visitor.reload();
  await visitor.locator("#product-detail h1").waitFor();
  await visitor.screenshot({ path: "shop.png" });

  // A signed-in user can sign out using only the menu.
  await page.locator("#product-modal [data-close-modal]").last().click();
  await page.click("#account-btn");
  await page.click("#account-logout-btn");
  await page.waitForFunction(() => !sessionStorage.getItem("aruvaam_token"));
  await browser.close();
  if (errors.length) { console.error(errors); process.exit(1); }
  console.log("UI PASS");
})().catch((e) => { console.error(e); process.exit(1); });
