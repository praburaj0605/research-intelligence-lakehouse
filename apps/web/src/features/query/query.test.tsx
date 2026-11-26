import { QueryClient } from "@tanstack/react-query";
import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it } from "vitest";
import { App } from "../../App";
import { TABLE_GOVERNANCE, fakeApi, T1, W1 } from "../../test/fakeApi";

afterEach(() => window.history.replaceState(null, "", "/"));

async function setup() {
  const api = fakeApi();
  const p = await api.createProject(T1, W1, { title: "Attendance study" });
  api.tables.set("f1", {
    id: crypto.randomUUID(),
    project_id: p.id,
    dataset_file_id: crypto.randomUUID(),
    ...TABLE_GOVERNANCE, sensitive_columns: [], catalog_namespace: "t__p",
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
      run_id: crypto.randomUUID(),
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

describe("QueryPage background runs, explain and history", () => {
  it("runs in the background, shows the finished result and can cancel a queued run", async () => {
    const { api } = await setup();
    await screen.findByText("visits");
    await userEvent.type(screen.getByLabelText("SQL"), "SELECT * FROM visits");
    await userEvent.click(screen.getByRole("button", { name: "Run in background" }));
    const region = await screen.findByRole("region", { name: "Background run" });
    expect(await within(region).findByText("Queued")).toBeInTheDocument();
    await userEvent.click(within(region).getByRole("button", { name: "Cancel run" }));
    expect(await within(region).findByText("Cancelled")).toBeInTheDocument();

    // A second run finishes on the "worker".
    await userEvent.click(screen.getByRole("button", { name: "Run in background" }));
    const run = api.queryRuns[0]!;
    Object.assign(run, { status: "succeeded", row_count: 2, truncated: false, elapsed_ms: 30 });
    api.runPages.set(run.id, { columns: [{ name: "school", data_type: "Utf8" }], rows: [["North"], ["South"]], offset: 0, total_rows: 2 });
    const table = await screen.findByRole("table", { name: "Run results" }, { timeout: 4000 });
    expect(within(table).getAllByRole("row")).toHaveLength(3);
    expect(screen.getByRole("button", { name: "Download CSV" })).toBeInTheDocument();
  }, 10000);

  it("explains a query and lists recent queries that load back into the editor", async () => {
    const { api, p } = await setup();
    api.queryRuns.push({
      id: crypto.randomUUID(), project_id: p.id, actor_id: "u1", mode: "interactive", sql_text: "SELECT 42", snapshots: {},
      status: "succeeded", error_code: null, error_message: null, row_count: 1, truncated: false, elapsed_ms: 3, result_bytes: null,
      job_id: null, created_at: new Date().toISOString(), finished_at: new Date().toISOString(),
    });
    const hist = await screen.findByRole("table", { name: "Recent queries" });
    await userEvent.click(within(hist).getByRole("button", { name: "SELECT 42" }));
    expect(screen.getByLabelText("SQL")).toHaveValue("SELECT 42");
    await userEvent.click(screen.getByRole("button", { name: "Explain" }));
    expect(await screen.findByText(/Projection for SELECT 42/)).toBeInTheDocument();
  });
});
