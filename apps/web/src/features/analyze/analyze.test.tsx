import { QueryClient } from "@tanstack/react-query";
import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it } from "vitest";
import { App } from "../../App";
import type { ColumnProfile, StatsResult } from "../../api/schemas";
import { TABLE_GOVERNANCE, fakeApi, T1, W1 } from "../../test/fakeApi";

afterEach(() => window.history.replaceState(null, "", "/"));

const FILE = "11111111-1111-4111-8111-111111111111";
const col = (name: string, kind: ColumnProfile["kind"]): ColumnProfile => ({
  name, data_type: kind === "numeric" ? "Int64" : "Utf8", kind, count: 6, nulls: 0, null_fraction: 0, distinct: 2,
  distinct_is_lower_bound: false, likely_identifier: false,
} as ColumnProfile);

const RESULT: StatsResult = {
  analysis: "ttest", method: "Welch's two-sample t-test", n: 6,
  statistic: { name: "t", value: 2.5, df: 3.9 }, p_value: 0.068,
  effect_size: { name: "hedges_g", value: 1.7, ci: [0.1, 3.3], interpretation: "large (conventional thresholds)" },
  ci: { name: "Mean difference (North − South)", estimate: 16.7, level: 0.95, low: -2, high: 35 },
  assumptions: [
    { name: "Normality of score in North", test: "Shapiro-Wilk", statistic: 0.96, p_value: 0.63, passed: true, note: null },
    { name: "Equal variances", test: "Levene (median)", statistic: 0.4, p_value: 0.01, passed: false, note: "Welch's test does not assume equal variances." },
  ],
  alternatives: [{ method: "Mann-Whitney U", statistic: { name: "U", value: 9 }, p_value: 0.1 }],
  warnings: ["Normality is doubtful with a small sample; prefer the rank-based alternative."],
  tables: [{ name: "Groups", columns: ["group", "n", "mean"], rows: [["North", 3, 81.7], ["South", 3, 65]] }],
  figures: [{ kind: "histogram", title: "Distribution of score", data: { edges: [60, 70, 80, 90], counts: [2, 2, 2] } }],
  summary: "Welch's two-sample t-test of score between North and South: t = 2.500, p = 0.068, n = 6.",
};

async function setup() {
  const api = fakeApi();
  const p = await api.createProject(T1, W1, { title: "Attendance study" });
  api.tables.set(FILE, {
    id: crypto.randomUUID(), project_id: p.id, dataset_file_id: FILE, ...TABLE_GOVERNANCE, sensitive_columns: [], catalog_namespace: "n", table_name: "t", alias: "scores",
    title: "scores.csv", snapshot_id: "9007199254740993", row_count: 6, column_count: 2, created_at: new Date().toISOString(), updated_at: new Date().toISOString(),
  });
  api.profiles.set(FILE, {
    id: crypto.randomUUID(), dataset_file_id: FILE, version: 1, row_count: 6, column_count: 2, duplicate_rows: 0,
    columns: [col("school", "text"), col("score", "numeric")], created_at: new Date().toISOString(),
  });
  window.history.replaceState(null, "", `/projects/${p.id}/analyze`);
  render(<App api={api} queryClient={new QueryClient({ defaultOptions: { queries: { retry: false } } })} />);
  return api;
}

describe("AnalyzePage", () => {
  it("runs a t-test, shows results with diagnostics, reruns pinned and shows the comparison", async () => {
    const api = await setup();
    await userEvent.selectOptions(await screen.findByLabelText("Analysis"), "ttest");
    // Only numeric columns are offered as the measure.
    const measure = await screen.findByLabelText("Measure");
    expect(within(measure).queryByRole("option", { name: "school" })).toBeNull();
    await userEvent.selectOptions(measure, "score");
    await userEvent.selectOptions(screen.getByLabelText("Group"), "school");
    await userEvent.click(screen.getByRole("button", { name: "Run analysis" }));
    const run = api.statsRuns[0]!;
    expect(run.params).toEqual({ kind: "two_sample", value: "score", group: "school" });
    expect(run.table_alias).toBe("scores");

    Object.assign(run, {
      status: "succeeded", result: RESULT, input_rows: 6, snapshots: { scores: "9007199254740993" },
      output_sha256: "a".repeat(64), engine: { engine_version: "1", scipy: "1.18.1", statsmodels: "0.15.0" }, elapsed_ms: 40,
    });
    const assumptions = await screen.findByRole("table", { name: "Assumption checks" }, { timeout: 3000 });
    expect(within(assumptions).getByText("Not met")).toBeInTheDocument();
    expect(screen.getByRole("table", { name: "Key results" })).toHaveTextContent("1.700 (95% CI 0.100 to 3.300), large");
    expect(screen.getByRole("list", { name: "Caveats" })).toHaveTextContent("prefer the rank-based alternative");
    expect(screen.getByRole("table", { name: "Alternative methods" })).toHaveTextContent("Mann-Whitney U");
    expect(screen.getByRole("img", { name: "Distribution of score" })).toBeInTheDocument();
    expect(screen.getByText(/Source: scores at version 9007199254740993/)).toBeInTheDocument();

    await userEvent.click(screen.getByRole("button", { name: "Download code" }));
    expect(api.downloads).toEqual([`${run.id}/code`]);
    await userEvent.click(screen.getByRole("button", { name: "Rerun on the same data" }));
    const rerun = api.statsRuns[0]!;
    expect(rerun.rerun_of).toBe(run.id);
    expect(rerun.pins).toEqual({ scores: "9007199254740993" });
    Object.assign(rerun, { status: "succeeded", result: RESULT, snapshots: { scores: "9007199254740993" }, output_sha256: "a".repeat(64) });
    expect(await screen.findByText("Identical to the original run", {}, { timeout: 3000 })).toBeInTheDocument();
  });

  it("shows the differences when a rerun on new data changes the result", async () => {
    const api = await setup();
    await userEvent.click(await screen.findByRole("button", { name: "Run analysis" }));
    const run = api.statsRuns[0]!;
    Object.assign(run, { analysis: "ttest", status: "succeeded", result: RESULT, snapshots: { scores: "1" }, output_sha256: "a".repeat(64) });
    await userEvent.click(await screen.findByRole("button", { name: "Rerun on the latest data" }, { timeout: 3000 }));
    const rerun = api.statsRuns[0]!;
    expect(rerun.pins).toEqual({});
    Object.assign(rerun, { status: "succeeded", result: { ...RESULT, n: 9, p_value: 0.01 }, snapshots: { scores: "2" }, output_sha256: "b".repeat(64) });
    const cmp = await screen.findByRole("table", { name: "Compared with the original run" }, { timeout: 3000 });
    expect(within(cmp).getByRole("row", { name: /Observations/ })).toHaveTextContent("69");
    expect(within(cmp).getByRole("row", { name: /p-value/ })).toHaveTextContent("0.0680.010");
  });

  it("explains a failed analysis", async () => {
    const api = await setup();
    await userEvent.click(await screen.findByRole("button", { name: "Run analysis" }));
    Object.assign(api.statsRuns[0]!, { status: "failed", error_code: "invalid_params", error_message: "Column 'school' is not numeric." });
    expect(await screen.findByText("Column 'school' is not numeric.", {}, { timeout: 3000 })).toBeInTheDocument();
  });
});
