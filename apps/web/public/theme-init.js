// Applies the stored appearance before the first paint, so a reload never flashes the default
// theme (TD-047). An external file because the content security policy forbids inline scripts.
// Keep in step with src/theme/themes.ts; src/theme/theme.test.ts checks that it is.
(function () {
  var THEMES = ["ledger", "console", "atlas", "blueprint", "monolith"];
  var root = document.documentElement;
  var get = function (k) {
    try {
      return window.localStorage.getItem(k);
    } catch {
      return null;
    }
  };
  var theme = get("rdl.theme");
  if (THEMES.indexOf(theme) < 0) theme = get("rdl.workspaceTheme");
  var mode = get("rdl.mode");
  var brand = get("rdl.brand");
  root.dataset.theme = THEMES.indexOf(theme) >= 0 ? theme : "ledger";
  if (mode !== "light" && mode !== "dark") {
    mode = typeof window.matchMedia === "function" && window.matchMedia("(prefers-color-scheme: dark)").matches ? "dark" : "light";
  }
  root.dataset.mode = mode;
  if (brand && /^#[0-9a-f]{6}$/i.test(brand) && brand.toLowerCase() !== "#2b59c3") root.style.setProperty("--brand", brand.toLowerCase());
})();
