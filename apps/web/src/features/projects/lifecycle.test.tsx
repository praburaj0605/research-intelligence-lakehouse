import { QueryClient } from "@tanstack/react-query";
import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it } from "vitest";
import { App } from "../../App";
import { fakeApi, T1, W1 } from "../../test/fakeApi";

afterEach(() => window.history.replaceState(null, "", "/"));

describe("Project lifecycle", () => {
  it("archives, restores, and deletes only after the title is retyped", async () => {
    const api = fakeApi();
    const p = await api.createProject(T1, W1, { title: "Old study" });
    window.history.replaceState(null, "", `/projects/${p.id}`);
    render(<App api={api} queryClient={new QueryClient({ defaultOptions: { queries: { retry: false } } })} />);

    await userEvent.click(await screen.findByRole("button", { name: "Archive project" }));
    expect(await screen.findByText("This project is archived and read-only.")).toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Restore project" }));
    expect(await screen.findByRole("button", { name: "Archive project" })).toBeInTheDocument();
    expect(p.archived_at).toBeNull();

    await userEvent.click(screen.getByRole("button", { name: "Archive project" }));
    await userEvent.click(await screen.findByRole("button", { name: "Delete permanently…" }));
    const del = screen.getByRole("button", { name: "Delete “Old study”" });
    expect(del).toBeDisabled();
    await userEvent.type(screen.getByLabelText("Type “Old study” to confirm"), "old study");
    expect(del).toBeDisabled();
    await userEvent.clear(screen.getByLabelText("Type “Old study” to confirm"));
    await userEvent.type(screen.getByLabelText("Type “Old study” to confirm"), "Old study");
    await userEvent.click(del);
    expect(p.deletion_requested_at).not.toBeNull();
  });

  it("is not offered to people who cannot manage the project", async () => {
    const api = fakeApi();
    api.access = { visibility: "tenant", my_role: null, can_manage: false, members: [] };
    const p = await api.createProject(T1, W1, { title: "Study" });
    window.history.replaceState(null, "", `/projects/${p.id}`);
    render(<App api={api} queryClient={new QueryClient({ defaultOptions: { queries: { retry: false } } })} />);
    expect(await screen.findByText("Whole workspace")).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Archive project" })).toBeNull();
  });
});

describe("Feature links", () => {
  it("hides links to features this deployment does not run", async () => {
    const api = fakeApi();
    api.features = { lakehouse: true, copilot: false, statistics: false };
    const p = await api.createProject(T1, W1, { title: "Study" });
    window.history.replaceState(null, "", `/projects/${p.id}`);
    render(<App api={api} queryClient={new QueryClient({ defaultOptions: { queries: { retry: false } } })} />);
    expect(await screen.findByRole("link", { name: "Query data" })).toBeInTheDocument();
    await screen.findByText("Whole workspace");
    expect(screen.queryByRole("link", { name: "Ask the copilot" })).toBeNull();
    expect(screen.queryByRole("link", { name: "Analyze" })).toBeNull();
  });
});
