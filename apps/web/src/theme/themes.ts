/**
 * Appearance preferences (TD-047): one of five themes from mockups/, a light/dark mode and the
 * organisation's brand colour. Stored per browser. public/theme-init.js applies the same rules
 * before the first paint; theme.test.ts keeps the two in step.
 */
export const THEMES = [
  { id: "ledger", name: "Ledger", description: "Swiss typographic: hairline rules, a side rail, large thin figures." },
  { id: "console", name: "Console", description: "Dense data workbench: icon bar, panels, compact rows." },
  { id: "atlas", name: "Atlas", description: "Research paper: serif headings, a reading column, ruled sections." },
  { id: "blueprint", name: "Blueprint", description: "Technical drawing: a measured grid, ink rules, mono captions." },
  { id: "monolith", name: "Monolith", description: "Colour fields: the brand as a solid plane, flat tiles, big numerals." },
] as const;

export type ThemeId = (typeof THEMES)[number]["id"];
export type Mode = "system" | "light" | "dark";
export interface Prefs {
  theme: ThemeId;
  mode: Mode;
  brand: string;
}

export const DEFAULT_THEME: ThemeId = "ledger";
export const DEFAULT_BRAND = "#2b59c3";
export const STORAGE_KEYS = { theme: "rdl.theme", mode: "rdl.mode", brand: "rdl.brand" } as const;
/** The workspace's default theme (EN-6.2), cached for the first paint; a person's own choice wins. */
export const WORKSPACE_THEME_KEY = "rdl.workspaceTheme";

export const isTheme = (v: unknown): v is ThemeId => THEMES.some((t) => t.id === v);
export const isMode = (v: unknown): v is Mode => v === "system" || v === "light" || v === "dark";
export const isBrand = (v: unknown): v is string => typeof v === "string" && /^#[0-9a-f]{6}$/i.test(v);

function storage(): Storage | null {
  try {
    return window.localStorage;
  } catch {
    return null;
  }
}

/** Stored preferences; anything missing or invalid falls back to the default. */
export function readPrefs(): Prefs {
  const s = storage();
  const get = (k: string) => {
    try {
      return s?.getItem(k) ?? null;
    } catch {
      return null;
    }
  };
  const own = get(STORAGE_KEYS.theme);
  const theme = isTheme(own) ? own : get(WORKSPACE_THEME_KEY);
  const mode = get(STORAGE_KEYS.mode);
  const brand = get(STORAGE_KEYS.brand);
  return {
    theme: isTheme(theme) ? theme : DEFAULT_THEME,
    mode: isMode(mode) ? mode : "system",
    brand: isBrand(brand) ? brand.toLowerCase() : DEFAULT_BRAND,
  };
}

/** Whether this browser has a theme the person chose themselves. */
export function hasOwnTheme(): boolean {
  try {
    return isTheme(storage()?.getItem(STORAGE_KEYS.theme));
  } catch {
    return false;
  }
}

/** Cache (or clear) the workspace's default theme for the next first paint. */
export function writeWorkspaceTheme(theme: ThemeId | null): void {
  try {
    if (theme) storage()?.setItem(WORKSPACE_THEME_KEY, theme);
    else storage()?.removeItem(WORKSPACE_THEME_KEY);
  } catch {
    // Blocked storage: the default still applies for this visit.
  }
}

/** Store the given preferences (all of them by default). */
export function writePrefs(p: Prefs, keys: (keyof Prefs)[] = ["theme", "mode", "brand"]): void {
  const s = storage();
  try {
    if (keys.includes("theme")) s?.setItem(STORAGE_KEYS.theme, p.theme);
    if (keys.includes("mode")) s?.setItem(STORAGE_KEYS.mode, p.mode);
    if (keys.includes("brand")) {
      if (p.brand === DEFAULT_BRAND) s?.removeItem(STORAGE_KEYS.brand);
      else s?.setItem(STORAGE_KEYS.brand, p.brand);
    }
  } catch {
    // Storage full or blocked: the choice still applies for this visit.
  }
}

export function systemPrefersDark(): boolean {
  return typeof window.matchMedia === "function" && window.matchMedia("(prefers-color-scheme: dark)").matches;
}

export const resolveMode = (mode: Mode, systemDark: boolean): "light" | "dark" =>
  mode === "system" ? (systemDark ? "dark" : "light") : mode;

/** Puts the preferences on the root element, where every stylesheet reads them. */
export function applyPrefs(root: HTMLElement, p: Prefs, systemDark: boolean): void {
  root.dataset.theme = p.theme;
  root.dataset.mode = resolveMode(p.mode, systemDark);
  if (p.brand === DEFAULT_BRAND) root.style.removeProperty("--brand");
  else root.style.setProperty("--brand", p.brand);
}
