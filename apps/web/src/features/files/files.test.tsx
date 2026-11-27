import { QueryClient } from "@tanstack/react-query";
import { act, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it } from "vitest";
import { ApiError } from "../../api/client";
import { App } from "../../App";
import { TABLE_GOVERNANCE, fakeApi, T1, W1 } from "../../test/fakeApi";
import { uploadFile } from "./upload";

afterEach(() => window.history.replaceState(null, "", "/"));

async function withProject() {
  const api = fakeApi();
  const p = await api.createProject(T1, W1, { title: "Attendance study" });
  return { api, p };
}

function renderAt(path: string, api: ReturnType<typeof fakeApi>) {
  window.history.replaceState(null, "", path);
  const qc = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return render(<App api={api} queryClient={qc} />);
}

describe("uploadFile", () => {
  it("splits into parts, retries a failing part, and completes", async () => {
    const api = fakeApi({ failPartTimes: 2 });
    const p = await api.createProject(T1, W1, { title: "P" });
    const file = new File([new Uint8Array(2500)], "data.csv");
    const progress: number[] = [];
    const done = await uploadFile(api, T1, p.id, file, { partSize: 1000, retryDelayMs: 0, onProgress: (f) => progress.push(f) });
    expect(done.file.size).toBe(2500);
    expect(api.putCalls).toBe(5); // 3 parts + 2 retries
    expect(progress).toEqual([0, 0.4, 0.8, 1]);
  });

  it("gives up after the retry budget", async () => {
    const api = fakeApi({ failPartTimes: 10 });
    const p = await api.createProject(T1, W1, { title: "P" });
    await expect(uploadFile(api, T1, p.id, new File(["x"], "a.csv"), { retries: 2, retryDelayMs: 0 })).rejects.toMatchObject({ status: 503 });
  });
});

describe("files UI", () => {
  it("uploads from the project page and lists the file with its status", async () => {
    const { api, p } = await withProject();
    renderAt(`/projects/${p.id}`, api);
    expect(await screen.findByText(/No files yet/)).toBeInTheDocument();
    const input = screen.getByLabelText("Upload a file");
    await userEvent.upload(input, new File(["id,score\n1,2\n"], "grades.csv", { type: "text/csv" }));
    const table = await screen.findByRole("table", { name: "Files" });
    expect(within(table).getByRole("link", { name: "grades.csv" })).toBeInTheDocument();
    expect(within(table).getByText("Scanning")).toBeInTheDocument();
  });

  it("shows a rejected file's reason", async () => {
    const { api, p } = await withProject();
    await uploadFile(api, T1, p.id, new File(["MZ"], "tool.csv"));
    Object.assign(api.files[0]!, { status: "rejected", rejection_reason: "malware detected; the file was not stored" });
    renderAt(`/projects/${p.id}/files/${api.files[0]!.id}`, api);
    expect(await screen.findByRole("alert")).toHaveTextContent("malware detected");
  });

  it("renders the column profile of a ready file, marking identifier columns", async () => {
    const { api, p } = await withProject();
    await uploadFile(api, T1, p.id, new File(["id,group\n1,A\n"], "cohort.csv"));
    const f = api.files[0]!;
    Object.assign(f, { status: "ready", format: "csv", row_count: 2, column_count: 2 });
    api.profiles.set(f.id, {
      id: crypto.randomUUID(),
      dataset_file_id: f.id,
      version: 1,
      row_count: 2,
      column_count: 2,
      duplicate_rows: 0,
      created_at: new Date().toISOString(),
      columns: [
        { name: "student_id", data_type: "Int64", kind: "numeric", count: 2, nulls: 0, null_fraction: 0, distinct: 2, distinct_is_lower_bound: false, likely_identifier: true,
          numeric: { min: 1, max: 2, mean: 1.5, stddev: 0.7, median: 1.5 },
          semantic: { role: "identifier", confidence: 0.95, evidence: ["100% of values are unique"] } },
        { name: "group", data_type: "Utf8", kind: "text", count: 1, nulls: 1, null_fraction: 0.5, distinct: 1, distinct_is_lower_bound: false, likely_identifier: false,
          text: { min_length: 1, max_length: 1, blank: 0 }, top_values: [{ value: "A", count: 1 }] },
      ],
    });
    renderAt(`/projects/${p.id}/files/${f.id}`, api);
    const table = await screen.findByRole("table", { name: "Column profile" });
    const rows = within(table).getAllByRole("row");
    expect(rows).toHaveLength(3);
    expect(within(rows[1]!).getByText("identifier")).toBeInTheDocument();
    expect(within(rows[1]!).getByText(/1 – 2 · mean 1.5/)).toBeInTheDocument();
    expect(within(rows[1]!).getByText("Identifier")).toBeInTheDocument();
    expect(within(rows[1]!).getByText("95% confidence")).toBeInTheDocument();
    // Profiles made before meanings existed show a dash.
    expect(within(rows[2]!).getByText("—")).toBeInTheDocument();
    expect(within(rows[2]!).getByText("50.0%")).toBeInTheDocument();
    expect(within(rows[2]!).getByText("A (1)")).toBeInTheDocument();
    expect(screen.getByText(/2 rows · 0 duplicate rows · version 1/)).toBeInTheDocument();
  });

  it("shows the lakehouse table once the table job has recorded it", async () => {
    const { api, p } = await withProject();
    await uploadFile(api, T1, p.id, new File(["x\n1\n"], "a.csv"));
    const f = api.files[0]!;
    Object.assign(f, { status: "ready", format: "csv", row_count: 1, column_count: 1 });
    renderAt(`/projects/${p.id}/files/${f.id}`, api);
    expect(await screen.findByText("Creating the table…")).toBeInTheDocument();
    // A snapshot id beyond 2^53 must render exactly.
    api.tables.set(f.id, {
      id: crypto.randomUUID(),
      project_id: p.id,
      dataset_file_id: f.id,
      ...TABLE_GOVERNANCE, sensitive_columns: [], catalog_namespace: "t_1__p_2",
      table_name: "ds_3",
      alias: "a",
      snapshot_id: "9007199254740993123",
      row_count: 1234,
      column_count: 1,
      created_at: new Date().toISOString(),
      updated_at: new Date().toISOString(),
    });
    await act(async () => {
      await new Promise((r) => setTimeout(r, 3300));
    });
    expect(await screen.findByText("t_1__p_2.ds_3")).toBeInTheDocument();
    expect(screen.getByText("9007199254740993123")).toBeInTheDocument();
    expect(screen.getByText("1,234")).toBeInTheDocument();
  }, 10000);

  it("hides the lakehouse table for a file that is not ready", async () => {
    const { api, p } = await withProject();
    await uploadFile(api, T1, p.id, new File(["x\n1\n"], "a.csv"));
    const f = api.files[0]!;
    Object.assign(f, { status: "rejected", rejection_reason: "bad file" });
    renderAt(`/projects/${p.id}/files/${f.id}`, api);
    expect(await screen.findByText("bad file")).toBeInTheDocument();
    expect(screen.queryByText("Lakehouse table")).not.toBeInTheDocument();
  });

  it("polls a processing file until it is ready", async () => {
    const { api, p } = await withProject();
    await uploadFile(api, T1, p.id, new File(["x\n1\n"], "a.csv"));
    renderAt(`/projects/${p.id}`, api);
    expect(await screen.findByText("Scanning")).toBeInTheDocument();
    Object.assign(api.files[0]!, { status: "ready", row_count: 1, column_count: 1 });
    await act(async () => {
      await new Promise((r) => setTimeout(r, 2300));
    });
    expect(await screen.findByText("Ready")).toBeInTheDocument();
  }, 10000);

  it("lists a document as a document and offers its original, with no table or profile", async () => {
    const { api, p } = await withProject();
    await uploadFile(api, T1, p.id, new File(["%PDF-1.7"], "consent-form.pdf", { type: "application/pdf" }));
    const f = api.files[0]!;
    expect(f.kind).toBe("document");
    Object.assign(f, { status: "ready", format: "pdf" });
    let tableCalls = 0;
    const getFileTable = api.getFileTable;
    api.getFileTable = async (...a) => { tableCalls++; return getFileTable(...a); };
    const downloads: string[] = [];
    api.downloadFile = async (_t, id) => { downloads.push(id); return new Blob(["%PDF-1.7"]); };
    URL.createObjectURL = () => "blob:x";
    URL.revokeObjectURL = () => {};

    renderAt(`/projects/${p.id}`, api);
    const table = await screen.findByRole("table", { name: "Files" });
    expect(within(table).getByText(/Document/)).toBeInTheDocument();

    await userEvent.click(within(table).getByRole("link", { name: "consent-form.pdf" }));
    await userEvent.click(await screen.findByRole("button", { name: "Download the original" }));
    expect(downloads).toEqual([f.id]);
    expect(screen.queryByText("Lakehouse table")).not.toBeInTheDocument();
    expect(screen.queryByRole("heading", { name: "Column profile" })).not.toBeInTheDocument();
    expect(tableCalls).toBe(0);
  });

  it("shows the server's reason when a download is refused", async () => {
    const { api, p } = await withProject();
    await uploadFile(api, T1, p.id, new File(["a,b\n1,2\n"], "grades.csv"));
    Object.assign(api.files[0]!, { status: "ready", format: "csv" });
    api.downloadFile = async () => { throw new ApiError(403, "forbidden", "Downloads are turned off for this project."); };
    renderAt(`/projects/${p.id}/files/${api.files[0]!.id}`, api);
    await userEvent.click(await screen.findByRole("button", { name: "Download the original" }));
    expect(await screen.findByText("Downloads are turned off for this project.")).toBeInTheDocument();
  });
});
