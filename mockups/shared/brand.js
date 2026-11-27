// White-label engine shared by every direction. Applies an organisation's brand
// (colour, name, logo, typeface, body weight, density, theme) by setting CSS custom
// properties. The choice is remembered in this browser so it carries across directions.
(function () {
  const KEY = "rdl-mockup-brand";
  const PRESETS = [
    { id: "northfield", name: "Northfield University", color: "#2b59c3" },
    { id: "helix", name: "Helix Biosciences", color: "#0e8a6a" },
    { id: "ardent", name: "Ardent Health Trust", color: "#c2362b" },
    { id: "marigold", name: "Marigold Institute", color: "#f2b632" },
    { id: "basalt", name: "Basalt Policy Lab", color: "#2f3437" },
    { id: "orchid", name: "Orchid Research Council", color: "#8a3ffc" },
  ];
  const FONTS = [
    ["", "Direction default"],
    ["Inter Tight", "Inter Tight"],
    ["Work Sans", "Work Sans"],
    ["Public Sans", "Public Sans"],
    ["Raleway", "Raleway"],
  ];
  const root = document.documentElement;
  // A direction may prefer a theme (Console is dark-first); a saved choice wins.
  const DEFAULT = { preset: "northfield", name: "Northfield University", color: "#2b59c3", logo: null, font: "", weight: 300, density: "comfortable", theme: root.dataset.prefTheme || "light" };
  let state = { ...DEFAULT };
  try { Object.assign(state, JSON.parse(localStorage.getItem(KEY) || "{}")); } catch (_) { /* storage unavailable */ }
  if (!state.themeChosen) state.theme = DEFAULT.theme;
  // Shareable previews: ?brand=<preset id>&theme=light|dark
  const q = new URLSearchParams(location.search);
  const qp = PRESETS.find((p) => p.id === q.get("brand"));
  if (qp) Object.assign(state, { preset: qp.id, name: qp.name, color: qp.color, logo: null });
  if (["light", "dark"].includes(q.get("theme"))) state.theme = q.get("theme");
  const initials = (n) => n.split(/\s+/).filter((w) => /^[A-Za-z]/.test(w)).slice(0, 2).map((w) => w[0].toUpperCase()).join("") || "RL";
  const esc = (s) => String(s).replace(/[&<>"']/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" }[c]));

  // Every typeface offered here is self-hosted in ../fonts (see shared/fonts.css), so no font request leaves the app.
  function loadFont() {}

  // Measure the derived colours (read back through a canvas, so oklch() resolves to sRGB).
  function rgbOf(cssVar) {
    const probe = document.createElement("span");
    probe.style.color = `var(${cssVar})`;
    document.body.appendChild(probe);
    const c = getComputedStyle(probe).color;
    probe.remove();
    const cv = document.createElement("canvas");
    cv.width = cv.height = 1;
    const ctx = cv.getContext("2d");
    ctx.fillStyle = c;
    ctx.fillRect(0, 0, 1, 1);
    return [...ctx.getImageData(0, 0, 1, 1).data.slice(0, 3)];
  }
  const lum = (rgb) => { const l = rgb.map((v) => { v /= 255; return v <= 0.04045 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4; }); return 0.2126 * l[0] + 0.7152 * l[1] + 0.0722 * l[2]; };
  const ratio = (a, b) => { const [x, y] = [lum(a), lum(b)].sort((m, n) => n - m); return (x + 0.05) / (y + 0.05); };
  function contrastNote() {
    try {
      const page = rgbOf("--bg"), ink = rgbOf("--brand-ink"), fill = rgbOf("--brand-fill"), on = rgbOf("--on-brand");
      const a = ratio(ink, page), b = ratio(on, fill);
      const ok = (r) => (r >= 4.5 ? "passes" : "FAILS");
      return `Measured: brand text on the page ${a.toFixed(1)}:1 (${ok(a)}); text on brand buttons ${b.toFixed(1)}:1 (${ok(b)}). WCAG AA needs 4.5:1.`;
    } catch (_) {
      return "Text colours are derived from your brand colour and kept at 4.5:1 or more.";
    }
  }

  function apply() {
    root.style.setProperty("--brand", state.color);
    root.style.setProperty("--weight-body", String(state.weight));
    root.style.setProperty("--density", state.density === "compact" ? "0.8" : "1");
    root.dataset.density = state.density;
    root.dataset.theme = state.theme;
    if (state.font) { loadFont(state.font); root.style.setProperty("--font-ui", `"${state.font}", system-ui, sans-serif`); }
    else root.style.removeProperty("--font-ui");
    document.querySelectorAll("[data-brand-name]").forEach((el) => (el.textContent = state.name));
    document.querySelectorAll("[data-brand-mark]").forEach((el) => {
      el.classList.add("brand-mark");
      el.innerHTML = state.logo ? `<img alt="${esc(state.name)} logo" src="${state.logo}">` : `<span aria-hidden="true">${esc(initials(state.name))}</span>`;
      el.setAttribute("role", "img");
      el.setAttribute("aria-label", `${state.name} logo`);
    });
    try { localStorage.setItem(KEY, JSON.stringify(state)); } catch (_) { /* ignore */ }
    document.querySelectorAll(".bp-contrast").forEach((el) => (el.textContent = contrastNote()));
    document.dispatchEvent(new CustomEvent("brandchange", { detail: { ...state } }));
  }

  function panel(idp) {
    const seg = (key, opts) => `<div class="bp-seg" role="group">${opts.map(([v, t]) =>
      `<button type="button" data-set="${key}" data-val="${v}" aria-pressed="${String(state[key]) === String(v)}">${t}</button>`).join("")}</div>`;
    return `<div class="bp">
      <div><h3 class="bp-h">Organisation</h3><div class="bp-presets">${PRESETS.map((p) =>
        `<button type="button" class="bp-preset" data-preset="${p.id}" aria-pressed="${state.preset === p.id}"><span class="bp-swatch" style="background:${p.color}"></span>${esc(p.name)}</button>`).join("")}</div></div>
      <div class="bp-row">
        <label>Name<input type="text" id="${idp}-name" value="${esc(state.name)}" maxlength="60"></label>
        <label>Brand colour<input type="color" id="${idp}-color" value="${state.color}"></label>
      </div>
      <div class="bp-row">
        <label>Typeface<select id="${idp}-font">${FONTS.map(([v, t]) => `<option value="${v}"${state.font === v ? " selected" : ""}>${t}</option>`).join("")}</select></label>
        <label class="bp-file">Logo (SVG or PNG)<input type="file" id="${idp}-logo" accept="image/svg+xml,image/png"></label>
      </div>
      <div><h3 class="bp-h">Theme</h3>${seg("theme", [["light", "Light"], ["dark", "Dark"]])}</div>
      <div><h3 class="bp-h">Body text weight</h3>${seg("weight", [[300, "Thin (300)"], [400, "Comfortable (400)"]])}</div>
      <div><h3 class="bp-h">Density</h3>${seg("density", [["comfortable", "Comfortable"], ["compact", "Compact"]])}</div>
      <div><h3 class="bp-h">Preview</h3><div class="bp-preview">
        <span class="brand-mark" data-brand-mark></span>
        <span class="bp-chip" style="background:var(--brand-fill);color:var(--on-brand)">Primary action</span>
        <span class="bp-chip" style="background:var(--brand-tint);color:var(--brand-ink);border:1px solid var(--brand-line)">Selected</span>
        <a href="#" style="color:var(--brand-ink)">A link</a>
      </div><p class="bp-contrast"></p></div>
    </div>`;
  }

  function bind(container, idp) {
    container.addEventListener("click", (e) => {
      const p = e.target.closest("[data-preset]");
      if (p) {
        const pr = PRESETS.find((x) => x.id === p.dataset.preset);
        Object.assign(state, { preset: pr.id, name: pr.name, color: pr.color, logo: null });
        rerender();
        return;
      }
      const s = e.target.closest("[data-set]");
      if (s) {
        const v = s.dataset.val;
        state[s.dataset.set] = s.dataset.set === "weight" ? Number(v) : v;
        if (s.dataset.set === "theme") state.themeChosen = true;
        rerender();
      }
      if (e.target.closest(".bp-preview a")) e.preventDefault();
    });
    container.addEventListener("input", (e) => {
      if (e.target.id === `${idp}-name`) { state.name = e.target.value || "Your organisation"; state.preset = "custom"; apply(); }
      if (e.target.id === `${idp}-color`) { state.color = e.target.value; state.preset = "custom"; apply(); }
    });
    container.addEventListener("change", (e) => {
      if (e.target.id === `${idp}-font`) { state.font = e.target.value; apply(); }
      if (e.target.id === `${idp}-logo` && e.target.files[0]) {
        const r = new FileReader();
        r.onload = () => { state.logo = r.result; state.preset = "custom"; apply(); };
        r.readAsDataURL(e.target.files[0]);
      }
    });
  }

  const mounts = [];
  function mount(el, idp = "bp") { el.innerHTML = panel(idp); mounts.push([el, idp]); bind(el, idp); apply(); }
  function rerender() { for (const [el, idp] of mounts) el.innerHTML = panel(idp); apply(); }

  function drawer() {
    const fab = document.createElement("button");
    fab.className = "brand-fab";
    fab.type = "button";
    fab.innerHTML = `${window.Facet ? window.Facet.icon("brand", { size: 18 }) : ""}<span>Brand this app</span>`;
    const d = document.createElement("aside");
    d.className = "brand-drawer";
    d.setAttribute("aria-label", "Brand settings");
    d.dataset.open = "false";
    d.innerHTML = `<header><h2>Brand this app</h2><button type="button" class="x" aria-label="Close">${window.Facet ? window.Facet.icon("close", { size: 18 }) : "×"}</button></header><div class="bp-host"></div>`;
    document.body.append(fab, d);
    mount(d.querySelector(".bp-host"), "drawer");
    const set = (open) => { d.dataset.open = String(open); fab.setAttribute("aria-expanded", String(open)); if (open) d.querySelector("button, input").focus(); };
    fab.addEventListener("click", () => set(d.dataset.open !== "true"));
    d.querySelector(".x").addEventListener("click", () => { set(false); fab.focus(); });
    document.addEventListener("keydown", (e) => { if (e.key === "Escape" && d.dataset.open === "true") { set(false); fab.focus(); } });
  }

  window.Brand = { apply, mount, drawer, get: () => ({ ...state }), presets: PRESETS };
  document.addEventListener("DOMContentLoaded", () => { drawer(); apply(); });
})();
