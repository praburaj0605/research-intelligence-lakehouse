import { QueryClient } from "@tanstack/react-query";
import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it } from "vitest";
import { App } from "../../App";
import { fakeApi, T1, W1 } from "../../test/fakeApi";

afterEach(() => window.history.replaceState(null, "", "/"));

async function setup() {
  const api = fakeApi();
  const p = await api.createProject(T1, W1, { title: "Attendance study" });
  api.tables.set("f1", {
    id: crypto.randomUUID(),
    project_id: p.id,
    dataset_file_id: crypto.randomUUID(),
    catalog_namespace: "t__p",
    table_name: "ds_1",
    alias: "visits",
    snapshot_id: "1",
    row_count: 3,
    column_count: 2,
    created_at: new Date().toISOString(),
    updated_at: new Date().toISOString(),
  });
  window.history.replaceState(null, "", `/projects/${p.id}/query`);
  const qc = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  render(<App api={api} queryClient={qc} />);
  return { api, p };
}

describe("QueryPage", () => {
  it("lists the project's tables and runs the default query", async () => {
    const { api } = await setup();
    api.queryResults.set("SELECT * FROM visits LIMIT 100", {
      columns: [{ name: "school", data_type: "Utf8" }, { name: "n", data_type: "Int64" }],
      rows: [["North", "9007199254740993"], ["South", null]],
      row_count: 2,
      truncated: true,
      elapsed_ms: 12,
      tables: ["visits"],
    });
    expect(await screen.findByText("visits")).toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Run query" }));
    const table = await screen.findByRole("table", { name: "Query results" });
    const rows = within(table).getAllByRole("row");
    expect(rows).toHaveLength(3);
    expect(within(rows[1]!).getByText("9007199254740993")).toBeInTheDocument();
    expect(within(rows[2]!).getByText("NULL")).toBeInTheDocument();
    expect(screen.getByText(/Showing the first 2 rows/)).toBeInTheDocument();
  });

  it("shows the server's message when a query is rejected", async () => {
    await setup();
    await screen.findByText("visits");
    await userEvent.type(screen.getByLabelText("SQL"), "SELECT * FROM nope");
    await userEvent.click(screen.getByRole("button", { name: "Run query" }));
    expect(await screen.findByText("Table 'nope' not found")).toBeInTheDocument();
  });

  it("is linked from the project page", async () => {
    const api = fakeApi();
    const p = await api.createProject(T1, W1, { title: "Linked study" });
    window.history.replaceState(null, "", `/projects/${p.id}`);
    render(<App api={api} queryClient={new QueryClient({ defaultOptions: { queries: { retry: false } } })} />);
    const link = await screen.findByRole("link", { name: "Query data" });
    expect(link).toHaveAttribute("href", `/projects/${p.id}/query`);
  });
});
