"use strict";
// Nepali interface text and "Shop Near You" (by district).
(function () {
  const NE = window.ARUVAAM_NE;
  const texts = new WeakMap();
  const attributes = new WeakMap();
  let lang = localStorage.getItem("aruvaam_lang") || "en";
  const watch = { childList: true, subtree: true, characterData: true };
  // Text people typed (product names, reviews) is marked data-no-translate.
  const SKIP = "script, style, textarea, #lang-btn, [data-no-translate]";
  const CODES = ".badge, .chip, option[value], button[data-decision], .card .muted, .row .muted";

  function toNepali(english, parent) {
    const key = english.trim();
    if (!key) return english;
    let found = NE.text[key];
    if (!found && parent && parent.matches(CODES)) found = NE.status[key];
    if (!found) {
      for (const [pattern, build] of NE.patterns) {
        const match = key.match(pattern);
        if (match) { found = build(match); break; }
      }
    }
    return found ? english.replace(key, () => found) : english;
  }

  // Remembers the English so switching back is exact, and notices when the page rewrites a value.
  function swap(store, id, current, parent) {
    const saved = store.get(id);
    const english = saved && current === saved.shown ? saved.english : current;
    const shown = lang === "ne" ? toNepali(english, parent) : english;
    store.set(id, { english, shown });
    return shown;
  }

  function translate() {
    observer.disconnect();
    const walker = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT);
    for (let node = walker.nextNode(); node; node = walker.nextNode()) {
      const parent = node.parentElement;
      if (parent.closest(SKIP)) continue;
      // An option without a value uses its text as the value, which must stay English.
      if (parent.tagName === "OPTION" && !parent.hasAttribute("value")) parent.setAttribute("value", node.nodeValue);
      const shown = swap(texts, node, node.nodeValue, parent);
      if (node.nodeValue !== shown) node.nodeValue = shown;
    }
    for (const element of document.querySelectorAll("[placeholder]")) {
      let store = attributes.get(element);
      if (!store) attributes.set(element, (store = new Map()));
      element.placeholder = swap(store, "placeholder", element.placeholder, element);
    }
    document.title = swap(texts, document.documentElement, document.title, null);
    document.documentElement.lang = lang;
    observer.observe(document.body, watch);
  }
  const observer = new MutationObserver(translate);

  // Browser question boxes are not part of the page, so they are translated on the way in.
  const nativePrompt = window.prompt.bind(window);
  const nativeConfirm = window.confirm.bind(window);
  const spoken = (message) => (lang === "ne" ? toNepali(String(message), null) : message);
  window.prompt = (message, value) => nativePrompt(spoken(message), value);
  window.confirm = (message) => nativeConfirm(spoken(message));

  const bar = document.createElement("div");
  bar.className = "extras-bar";
  bar.innerHTML = '<label><span>Shop Near You</span> <select id="near-district"><option value="">All Nepal</option>' +
    ["Chitwan", "Kathmandu", "Lalitpur", "Bhaktapur", "Kaski", "Rupandehi", "Morang", "Sunsari", "Jhapa", "Banke"]
      .map((d) => '<option value="' + d + '">' + d + "</option>").join("") +
    '</select></label> <button type="button" id="lang-btn" class="secondary"></button>';
  document.querySelector("header").after(bar);
  const button = document.querySelector("#lang-btn");
  button.textContent = lang === "ne" ? "English" : "नेपाली";
  button.addEventListener("click", () => {
    lang = lang === "ne" ? "en" : "ne";
    localStorage.setItem("aruvaam_lang", lang);
    button.textContent = lang === "ne" ? "English" : "नेपाली";
    translate();
  });
  document.querySelector("#near-district").addEventListener("change", (event) => {
    state.district = event.target.value;
    if (location.hash !== "#/") location.hash = "#/";
    loadProducts();
  });
  translate();
})();
