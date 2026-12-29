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
  await browser.close();
  if (errors.length) { console.error(errors); process.exit(1); }
  console.log("UI PASS");
})().catch((e) => { console.error(e); process.exit(1); });
