/// <reference types="node" />
import { QueryClient } from "@tanstack/react-query";
import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { readFileSync } from "node:fs";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { App } from "../App";
import { fakeApi } from "../test/fakeApi";
import { applyPrefs, readPrefs, systemPrefersDark, STORAGE_KEYS, WORKSPACE_THEME_KEY, THEMES } from "./themes";

// Vitest returns CSS imports empty, so the sources are read from disk.
const read = (rel: string) => readFileSync(new URL(rel, import.meta.url), "utf8");
const themesCss = read("./themes.css");
const tokensCss = read("../design-system/tokens.css");
const componentsCss = read("../design-system/components.css");
const fontsCss = read("./fonts.css");
const bootJs = read("../../public/theme-init.js");
const NEUTRAL = [
  "--color-bg", "--color-surface", "--color-surface-muted", "--color-panel", "--color-border", "--color-border-strong",
  "--color-text", "--color-text-muted", "--color-danger", "--color-success",
];

/** The declarations inside exactly one `selector { … }` block. */
function block(selector: string): string {
  const at = themesCss.indexOf(`${selector} {`);
  expect(at, `missing block ${selector}`).toBeGreaterThanOrEqual(0);
  expect(themesCss.indexOf(`${selector} {`, at + 1), `duplicate block ${selector}`).toBe(-1);
  return themesCss.slice(at, themesCss.indexOf("}", at));
}

// A controllable prefers-color-scheme.
let systemDark = false;
const listeners = new Set<(e: MediaQueryListEvent) => void>();
function setSystemDark(v: boolean) {
  systemDark = v;
  listeners.forEach((l) => l({ matches: v } as MediaQueryListEvent));
}
beforeEach(() => {
  systemDark = false;
  listeners.clear();
  window.matchMedia = ((q: string) => ({
    get matches() {
      return q.includes("dark") && systemDark;
    },
    media: q,
    addEventListener: (_: string, l: (e: MediaQueryListEvent) => void) => listeners.add(l),
    removeEventListener: (_: string, l: (e: MediaQueryListEvent) => void) => listeners.delete(l),
  })) as unknown as typeof window.matchMedia;
});
function resetRoot() {
  localStorage.clear();
  const r = document.documentElement;
  delete r.dataset.theme;
  delete r.dataset.mode;
  r.removeAttribute("style");
}
afterEach(() => {
  resetRoot();
  window.history.replaceState(null, "", "/");
});

describe("theme stylesheets", () => {
  it("every theme sets every neutral role, in light and in dark", () => {
    for (const t of THEMES) {
      for (const sel of [`:root[data-theme="${t.id}"]`, `:root[data-theme="${t.id}"][data-mode="dark"]`]) {
        const decls = block(sel);
        for (const token of NEUTRAL) expect(decls, `${sel} ${token}`).toMatch(new RegExp(`${token}:\\s*#[0-9a-f]{6};`));
      }
      expect(block(`:root[data-theme="${t.id}"]`)).toMatch(/--font-sans:/);
    }
  });

  it("styles no theme that the switcher does not offer", () => {
    const styled = new Set([...themesCss.matchAll(/data-theme="([a-z]+)"/g)].map((m) => m[1]));
    expect([...styled].sort()).toEqual(THEMES.map((t) => t.id).sort());
  });

  it("keeps every edge sharp", () => {
    const css = componentsCss + tokensCss + themesCss;
    for (const m of css.matchAll(/border-radius:\s*([^;]+);/g)) expect(m[1]).toMatch(/^(0|var\(--radius-(sm|md)\))$/);
    for (const m of css.matchAll(/--radius-(sm|md):\s*([^;]+);/g)) expect(m[2]).toBe("0");
  });

  it("loads a self-hosted face for every font a theme names", () => {
    const faces = new Set([...fontsCss.matchAll(/font-family:'([^']+)'/g)].map((m) => m[1]));
    const named = [...themesCss.matchAll(/--font-(?:sans|display|mono):\s*"([^"]+)"/g)].map((m) => m[1]);
    expect(named.length).toBeGreaterThan(5);
    for (const f of named) expect(faces, f).toContain(f);
  });
});

describe("boot script (public/theme-init.js)", () => {
  const boot = new Function(bootJs);
  const snapshot = () => {
    const r = document.documentElement;
    return [r.dataset.theme, r.dataset.mode, r.style.getPropertyValue("--brand")];
  };

  it("offers the same themes as the app", () => {
    const listed = /THEMES = (\[[^\]]+\])/.exec(bootJs)?.[1];
    expect(JSON.parse(listed ?? "[]")).toEqual(THEMES.map((t) => t.id));
  });

  it.each([
    [{}, false],
    [{}, true],
    [{ theme: "atlas", mode: "dark", brand: "#AA3300" }, false],
    [{ theme: "monolith", mode: "light", brand: "#2b59c3" }, true],
    [{ theme: "console", mode: "system" }, true],
    [{ theme: "retro", mode: "sepia", brand: "red" }, false],
    [{ theme: "blueprint", brand: "#12345" }, true],
    // EN-6.2: the cached workspace default, behind a person's own choice.
    [{ workspace: "atlas" }, false],
    [{ theme: "console", workspace: "atlas" }, true],
    [{ theme: "retro", workspace: "blueprint" }, false],
    [{ workspace: "neon" }, true],
  ])("applies %j (system dark: %s) exactly as the app does", (stored: Record<string, string>, dark) => {
    systemDark = dark;
    for (const [k, v] of Object.entries(stored)) localStorage.setItem(k === "workspace" ? WORKSPACE_THEME_KEY : STORAGE_KEYS[k as keyof typeof STORAGE_KEYS], v);
    boot();
    const fromBoot = snapshot();
    document.documentElement.removeAttribute("style");
    delete document.documentElement.dataset.theme;
    delete document.documentElement.dataset.mode;
    applyPrefs(document.documentElement, readPrefs(), systemPrefersDark());
    expect(fromBoot).toEqual(snapshot());
    expect(THEMES.map((t) => t.id)).toContain(fromBoot[0]);
  });

  it("still sets a theme when storage is blocked", () => {
    const original = Object.getOwnPropertyDescriptor(window, "localStorage");
    Object.defineProperty(window, "localStorage", { configurable: true, get: () => { throw new Error("blocked"); } });
    try {
      boot();
      expect(snapshot().slice(0, 2)).toEqual(["ledger", "light"]);
      expect(readPrefs().theme).toBe("ledger");
    } finally {
      if (original) Object.defineProperty(window, "localStorage", original);
    }
  });
});

describe("switching themes in the app", () => {
  function open(path: string, api = fakeApi()) {
    window.history.replaceState(null, "", path);
    render(<App api={api} queryClient={new QueryClient({ defaultOptions: { queries: { retry: false } } })} />);
  }
  const root = document.documentElement;

  it("applies, persists and keeps both switches in step", async () => {
    open("/settings");
    const card = await screen.findByRole("region", { name: "Appearance" });
    const header = await screen.findByLabelText("Theme", { selector: "select" });
    expect([root.dataset.theme, root.dataset.mode]).toEqual(["ledger", "light"]);

    // Last to first, so the default (already selected) is a real change at the end.
    for (const t of [...THEMES].reverse()) {
      await userEvent.click(within(card).getByRole("radio", { name: new RegExp(`^${t.name}`) }));
      expect(root.dataset.theme).toBe(t.id);
      expect(localStorage.getItem("rdl.theme")).toBe(t.id);
      expect(header).toHaveValue(t.id);
    }
    await userEvent.selectOptions(header, "console");
    expect(root.dataset.theme).toBe("console");
    expect(within(card).getByRole("radio", { name: /^Console/ })).toBeChecked();

    const dark = screen.getByRole("button", { name: "Dark mode" });
    await userEvent.click(dark);
    expect([root.dataset.mode, localStorage.getItem("rdl.mode")]).toEqual(["dark", "dark"]);
    expect(dark).toHaveAttribute("aria-pressed", "true");
    expect(within(card).getByLabelText("Light or dark")).toHaveValue("dark");
    await userEvent.click(dark);
    expect(root.dataset.mode).toBe("light");
  });

  it("follows the device while set to match it", async () => {
    open("/settings");
    const card = await screen.findByRole("region", { name: "Appearance" });
    await userEvent.selectOptions(within(card).getByLabelText("Light or dark"), "system");
    expect(root.dataset.mode).toBe("light");
    act(() => setSystemDark(true));
    expect(root.dataset.mode).toBe("dark");
    expect(screen.getByRole("button", { name: "Dark mode" })).toHaveAttribute("aria-pressed", "true");
    await userEvent.selectOptions(within(card).getByLabelText("Light or dark"), "light");
    act(() => setSystemDark(false));
    act(() => setSystemDark(true));
    expect(root.dataset.mode).toBe("light");
  });

  it("applies the workspace brand for every member and caches it for the next first paint", async () => {
    const api = fakeApi();
    api.branding = { brand_color: "#0a7d5a" };
    api.settingsForbidden = true; // a member who is not an admin
    window.history.replaceState(null, "", "/settings");
    render(<App api={api} queryClient={new QueryClient({ defaultOptions: { queries: { retry: false } } })} />);
    const card = await screen.findByRole("region", { name: "Appearance" });
    await waitFor(() => expect(root.style.getPropertyValue("--brand")).toBe("#0a7d5a"));
    expect(localStorage.getItem("rdl.brand")).toBe("#0a7d5a");
    expect(within(card).queryByLabelText("Brand colour")).toBeNull();
    expect(await screen.findByText(/Only workspace admins/)).toBeInTheDocument();
    expect(screen.queryByRole("form", { name: "Workspace brand" })).toBeNull();
  });

  it("lets an admin set and reset the brand for the workspace", async () => {
    const api = fakeApi();
    window.history.replaceState(null, "", "/settings");
    render(<App api={api} queryClient={new QueryClient({ defaultOptions: { queries: { retry: false } } })} />);
    const form = await screen.findByRole("form", { name: "Workspace brand" });
    const colour = within(form).getByLabelText("Brand colour");
    act(() => {
      // Colour inputs cannot be typed into; set the value the way the picker does.
      Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")?.set?.call(colour, "#a01f5c");
      colour.dispatchEvent(new Event("input", { bubbles: true }));
    });
    expect(root.style.getPropertyValue("--brand")).toBe(""); // nothing applies until saved
    await userEvent.click(within(form).getByRole("button", { name: "Save brand" }));
    await waitFor(() => expect(root.style.getPropertyValue("--brand")).toBe("#a01f5c"));
    expect(api.branding).toEqual({ brand_color: "#a01f5c", default_theme: null });
    await userEvent.click(within(form).getByRole("button", { name: "Use the default colour" }));
    await waitFor(() => expect(root.style.getPropertyValue("--brand")).toBe(""));
    expect(api.branding).toEqual({ brand_color: null, default_theme: null });
    expect(localStorage.getItem("rdl.brand")).toBeNull();
    expect(screen.getByRole("heading", { level: 1, name: "Workspace settings" })).toBeInTheDocument();
  });

  it("applies the workspace's default theme unless someone chose their own (EN-6.2)", async () => {
    const api = fakeApi();
    window.history.replaceState(null, "", "/settings");
    render(<App api={api} queryClient={new QueryClient({ defaultOptions: { queries: { retry: false } } })} />);
    const form = await screen.findByRole("form", { name: "Workspace brand" });
    await userEvent.selectOptions(within(form).getByLabelText("Default theme"), "atlas");
    await userEvent.click(within(form).getByRole("button", { name: "Save brand" }));
    await waitFor(() => expect(api.branding).toEqual({ brand_color: "#2b59c3", default_theme: "atlas" }));
    await waitFor(() => expect(root.dataset.theme).toBe("atlas"));
    expect(localStorage.getItem("rdl.theme")).toBeNull(); // not remembered as this person's choice
    expect(localStorage.getItem("rdl.workspaceTheme")).toBe("atlas"); // cached for the first paint

    // A person's own choice wins, and is remembered.
    await userEvent.selectOptions(screen.getAllByLabelText("Theme", { selector: "select" })[0] as HTMLElement, "monolith");
    expect(localStorage.getItem("rdl.theme")).toBe("monolith");
  });

  it("keeps someone's own theme when the workspace has a default", async () => {
    localStorage.setItem("rdl.theme", "console");
    const api = fakeApi();
    api.branding = { brand_color: null, default_theme: "blueprint" };
    open("/projects", api);
    await waitFor(() => expect(localStorage.getItem("rdl.workspaceTheme")).toBe("blueprint"));
    expect(root.dataset.theme).toBe("console");
  });

  it("restores the stored choice on the next visit", async () => {
    localStorage.setItem("rdl.theme", "blueprint");
    localStorage.setItem("rdl.mode", "dark");
    open("/projects");
    expect(await screen.findByLabelText("Theme", { selector: "select" })).toHaveValue("blueprint");
    expect([root.dataset.theme, root.dataset.mode]).toEqual(["blueprint", "dark"]);
  });

  it("keeps the navigation named for screen readers with icons", async () => {
    open("/projects");
    const nav = await screen.findByRole("navigation", { name: "Main" });
    expect(within(nav).getAllByRole("link").map((a) => a.textContent)).toEqual(["Projects", "Find datasets", "Members", "Teams", "Access", "Audit log", "Settings"]);
    expect(within(nav).getByRole("link", { name: "Projects" })).toHaveAttribute("aria-current", "page");
  });
});
