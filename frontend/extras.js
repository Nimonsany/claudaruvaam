"use strict";
// Nepali interface text and "Shop Near You" (by district).
(function () {
  const NE = {
    "Sign in": "साइन इन", "Sign out": "साइन आउट", "Create account": "खाता खोल्नुहोस्", "Cart": "कार्ट",
    "Orders": "अर्डर", "Home": "गृहपृष्ठ", "Products": "सामान", "Add to cart": "कार्टमा राख्नुहोस्",
    "Details": "विवरण", "Place order": "अर्डर पुष्टि गर्नुहोस्", "Newest": "नयाँ",
    "Price: low to high": "मूल्य: कमदेखि बढी", "Price: high to low": "मूल्य: बढीदेखि कम",
    "Best sellers": "धेरै बिक्ने", "Top rated": "उत्कृष्ट", "New arrivals": "भर्खरै आएका",
    "Popular shops": "लोकप्रिय पसल", "Flash sale": "फ्ल्यास सेल", "Shop Near You": "नजिकैको पसल",
    "Your wishlist": "तपाईंको इच्छा सूची", "Shops near me": "मेरो नजिकका पसल", "Today's offers": "आजका अफर",
    "Recently viewed": "हालै हेरिएका", "Change password": "पासवर्ड बदल्नुहोस्", "Set my shop location": "पसलको स्थान राख्नुहोस्", "Returns and disputes": "फिर्ता र विवाद",
  };
  const originals = new WeakMap();
  let lang = localStorage.getItem("aruvaam_lang") || "en";
  const watch = { childList: true, subtree: true, characterData: true };

  // Translates whole text nodes that match the table; product names are left as they are.
  function translate() {
    observer.disconnect();
    const walker = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT);
    for (let node = walker.nextNode(); node; node = walker.nextNode()) {
      if (node.parentElement.closest("h3, script, #lang-btn")) continue;
      const saved = originals.get(node);
      const english = saved && node.nodeValue === saved.shown ? saved.english : node.nodeValue;
      const key = english.trim();
      const shown = lang === "ne" && NE[key] ? english.replace(key, NE[key]) : english;
      originals.set(node, { english, shown });
      if (node.nodeValue !== shown) node.nodeValue = shown;
    }
    document.documentElement.lang = lang;
    observer.observe(document.body, watch);
  }
  const observer = new MutationObserver(translate);

  const bar = document.createElement("div");
  bar.className = "extras-bar";
  bar.innerHTML = '<label><span>Shop Near You</span> <select id="near-district"><option value="">All Nepal</option>' +
    ["Chitwan", "Kathmandu", "Lalitpur", "Bhaktapur", "Kaski", "Rupandehi", "Morang", "Sunsari", "Jhapa", "Banke"]
      .map((d) => "<option>" + d + "</option>").join("") +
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
