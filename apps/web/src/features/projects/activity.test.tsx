import { QueryClient } from "@tanstack/react-query";
import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it } from "vitest";
import { App } from "../../App";
import type { ActivityEvent } from "../../api/schemas";
import { fakeApi, T1, W1 } from "../../test/fakeApi";

afterEach(() => window.history.replaceState(null, "", "/"));

const event = (i: number, over: Partial<ActivityEvent> = {}): ActivityEvent => ({
  kind: "query",
  id: `00000000-0000-4000-8000-${String(i).padStart(12, "0")}`,
  title: `SELECT ${i}`,
  status: "succeeded",
  actor_id: T1,
  actor: "Ana Lima",
  at: new Date(Date.UTC(2026, 10, 1, 0, i)).toISOString(),
  ...over,
});

describe("Project activity", () => {
  it("lists what was done, newest first, with links, and pages back", async () => {
    const api = fakeApi();
    const p = await api.createProject(T1, W1, { title: "Attendance study" });
    api.activity.push(...Array.from({ length: 24 }, (_, i) => event(i)));
    api.activity.push(event(30, { kind: "report", title: "Findings", status: "draft" }));
    window.history.replaceState(null, "", `/projects/${p.id}`);
    render(<App api={api} queryClient={new QueryClient({ defaultOptions: { queries: { retry: false } } })} />);

    const list = await screen.findByRole("list", { name: "Project activity" });
    const items = await within(list).findAllByRole("listitem");
    expect(items[0]).toHaveTextContent("Report: Findings");
    expect(items[0]).toHaveTextContent("Ana Lima");
    expect(within(items[0]!).getByRole("link", { name: "Findings" })).toHaveAttribute("href", `/projects/${p.id}/reports/${event(30).id}`);
    // 20 events, then the button for older ones.
    const queries = () => within(list).getAllByRole("listitem").filter((li) => li.textContent?.startsWith("Query:")).length;
    expect(queries()).toBe(19);
    await userEvent.click(within(list).getByRole("button", { name: "Show older activity" }));
    expect(await within(list).findByText("SELECT 0")).toBeInTheDocument();
    expect(queries()).toBe(24);
    expect(within(list).queryByRole("button", { name: "Show older activity" })).not.toBeInTheDocument();
  });

  it("says when nothing has been done yet", async () => {
    const api = fakeApi();
    const p = await api.createProject(T1, W1, { title: "Empty" });
    window.history.replaceState(null, "", `/projects/${p.id}`);
    render(<App api={api} queryClient={new QueryClient({ defaultOptions: { queries: { retry: false } } })} />);
    expect(await screen.findByText("Nothing has been done in this project yet.")).toBeInTheDocument();
  });
});
