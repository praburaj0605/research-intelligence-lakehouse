import { QueryClient } from "@tanstack/react-query";
import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it } from "vitest";
import { App } from "../../App";
import { fakeApi, TABLE_GOVERNANCE, T1, W1 } from "../../test/fakeApi";
import { uploadFile } from "./upload";

afterEach(() => window.history.replaceState(null, "", "/"));

async function setup(canClassify: boolean) {
  const api = fakeApi();
  api.canClassify = canClassify;
  const p = await api.createProject(T1, W1, { title: "Visits" });
  await uploadFile(api, T1, p.id, new File(["school,score,email\n"], "visits.csv"));
  const file = api.files[0]!;
  Object.assign(file, { status: "ready", format: "csv", row_count: 0, column_count: 3 });
  api.tables.set(file.id, {
    ...TABLE_GOVERNANCE, sensitive_columns: [], id: crypto.randomUUID(), project_id: p.id, dataset_file_id: file.id, catalog_namespace: "n",
    table_name: "t", alias: "visits", snapshot_id: "1", row_count: 3, column_count: 3, created_at: new Date().toISOString(), updated_at: new Date().toISOString(),
  });
  window.history.replaceState(null, "", `/projects/${p.id}/files/${file.id}`);
  render(<App api={api} queryClient={new QueryClient({ defaultOptions: { queries: { retry: false } } })} />);
  return { api, fileId: file.id };
}

describe("Sensitivity classification", () => {
  it("lets a steward apply the suggestion, flag columns and save with a note", async () => {
    const { api, fileId } = await setup(true);
    expect(await screen.findByText("Not reviewed by a data steward yet.", { exact: false })).toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Use the suggestion" }));
    expect(screen.getByLabelText("Sensitivity label")).toHaveValue("sensitive");
    expect(screen.getByRole("checkbox", { name: "email" })).toBeChecked();
    await userEvent.type(screen.getByLabelText("Review note"), "Student emails.");
    await userEvent.click(screen.getByRole("button", { name: "Save classification" }));
    const t = api.tables.get(fileId)!;
    expect([t.sensitivity, t.sensitive_columns, t.classification_note]).toEqual(["sensitive", ["email"], "Student emails."]);
    expect(await screen.findByText(/^Reviewed .*Sensitive columns: email\. Note: Student emails\./)).toBeInTheDocument();
  });

  it("shows researchers the label and the suggestion without the form", async () => {
    await setup(false);
    expect(await screen.findByText(/Ask a data steward to review/)).toBeInTheDocument();
    expect(screen.queryByRole("form", { name: "Classify this table" })).toBeNull();
  });
});
