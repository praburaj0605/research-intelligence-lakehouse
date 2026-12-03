import { QueryClient } from "@tanstack/react-query";
import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it } from "vitest";
import { App } from "../../App";
import { TABLE_GOVERNANCE, fakeApi, T1, W1 } from "../../test/fakeApi";

afterEach(() => window.history.replaceState(null, "", "/"));

describe("SearchPage", () => {
  it("finds datasets as you type and links to them", async () => {
    const api = fakeApi();
    const p = await api.createProject(T1, W1, { title: "Attendance study" });
    api.tables.set("f1", {
      id: crypto.randomUUID(), project_id: p.id, dataset_file_id: "11111111-1111-4111-8111-111111111111", ...TABLE_GOVERNANCE, sensitive_columns: [], catalog_namespace: "n",
      table_name: "t", alias: "visits", title: "Student visits.csv", snapshot_id: "1", row_count: 3, column_count: 2,
      created_at: new Date().toISOString(), updated_at: new Date().toISOString(),
    });
    window.history.replaceState(null, "", "/search");
    render(<App api={api} queryClient={new QueryClient({ defaultOptions: { queries: { retry: false } } })} />);
    await userEvent.type(await screen.findByRole("searchbox", { name: "Search" }), "visits");
    const list = await screen.findByRole("list", { name: "Search results" });
    const link = within(list).getByRole("link", { name: "Student visits.csv" });
    expect(within(list).queryByText("Close in meaning")).toBeNull();
    expect(link).toHaveAttribute("href", `/projects/${p.id}/files/11111111-1111-4111-8111-111111111111`);
    await userEvent.clear(screen.getByRole("searchbox", { name: "Search" }));
    await userEvent.type(screen.getByRole("searchbox", { name: "Search" }), "zebra");
    expect(await screen.findByText(/No datasets match/)).toBeInTheDocument();
  });

  it("marks tables found by meaning", async () => {
    const api = fakeApi();
    const p = await api.createProject(T1, W1, { title: "Attendance study" });
    api.searchDatasets = async () => [
      {
        table_id: crypto.randomUUID(), project_id: p.id, project_title: "Attendance study", dataset_file_id: "11111111-1111-4111-8111-111111111111",
        alias: "enrolment", title: "Enrolment", description: "", tags: [], row_count: 10, column_count: 3, matched_columns: [], rank: 0, similarity: 0.82,
      },
    ];
    window.history.replaceState(null, "", "/search");
    render(<App api={api} queryClient={new QueryClient({ defaultOptions: { queries: { retry: false } } })} />);
    await userEvent.type(await screen.findByRole("searchbox", { name: "Search" }), "pupils");
    const list = await screen.findByRole("list", { name: "Search results" });
    expect(within(list).getByRole("link", { name: "Enrolment" })).toBeInTheDocument();
    expect(within(list).getByText("Close in meaning")).toBeInTheDocument();
  });
});
