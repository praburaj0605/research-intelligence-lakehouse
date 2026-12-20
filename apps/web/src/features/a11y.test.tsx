// U1: every page is scanned with axe-core. Colour contrast is skipped because jsdom has
// no layout or styles; contrast is checked by the design-token review instead.
import { QueryClient } from "@tanstack/react-query";
import { render, screen } from "@testing-library/react";
import axe from "axe-core";
import { afterEach, describe, expect, it } from "vitest";
import { App } from "../App";
import { fakeApi } from "../test/fakeApi";

afterEach(() => {
  window.history.replaceState(null, "", "/");
  sessionStorage.clear();
});

const PAGES: [string, string][] = [
  ["/projects", "Projects"],
  ["/search", "Search"],
  ["/settings", "Settings"],
  ["/members", "Members"],
  ["/teams", "Teams"],
  ["/access", "Access"],
  ["/platform", "Platform"],
  ["/audit", "Audit"],
  ["/organisations/new", "New organisation"],
];

async function violations(path: string) {
  window.history.replaceState(null, "", path);
  const { container } = render(
    <App api={fakeApi()} queryClient={new QueryClient({ defaultOptions: { queries: { retry: false } } })} />,
  );
  await screen.findAllByRole("heading");
  await new Promise((r) => setTimeout(r, 50));
  const res = await axe.run(container, {
    rules: { "color-contrast": { enabled: false }, region: { enabled: false } },
  });
  return res.violations.map((v) => `${v.id}: ${v.help} (${v.nodes.length}) e.g. ${v.nodes[0]?.html.slice(0, 120)}`);
}

describe("accessibility (axe-core)", () => {
  it.each(PAGES)("%s (%s) has no violations", async (path) => {
    expect(await violations(path)).toEqual([]);
  });
});
