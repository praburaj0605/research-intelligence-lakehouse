import { QueryClient } from "@tanstack/react-query";
import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import { App } from "../../App";
import { fakeApi, T1, W1 } from "../../test/fakeApi";

afterEach(() => window.history.replaceState(null, "", "/"));

const SQL = "SELECT school, avg(score) AS mean_score FROM visits GROUP BY school";

async function setup(opts: { aiAdmin?: boolean; aiEnabled?: boolean } = {}) {
  const api = fakeApi(opts);
  if (opts.aiEnabled) api.aiPolicy.enabled = true;
  const p = await api.createProject(T1, W1, { title: "Attendance study" });
  window.history.replaceState(null, "", `/projects/${p.id}/copilot`);
  render(<App api={api} queryClient={new QueryClient({ defaultOptions: { queries: { retry: false } } })} />);
  return { api, p };
}

describe("CopilotPage", () => {
  it("asks, shows the plan for review, runs only after approval and shows checked claims", async () => {
    const { api } = await setup();
    // Off by default; an admin turns it on from the page.
    await userEvent.click(await screen.findByRole("button", { name: "Turn on the copilot" }));
    expect(api.aiPolicy.enabled).toBe(true);

    await userEvent.type(screen.getByLabelText("Question"), "Which school scores higher?");
    await userEvent.click(screen.getByRole("button", { name: "Propose an analysis" }));
    const region = await screen.findByRole("region", { name: "Which school scores higher?" });
    expect(within(region).getByText("Planning")).toBeInTheDocument();

    // The worker proposes a plan.
    const run = api.aiRuns[0]!;
    Object.assign(run, {
      status: "awaiting_approval",
      sql_text: SQL,
      plan: { understanding: "Mean score per school", datasets: ["visits"], steps: ["Group by school"], assumptions: [], expected_output: "", limitations: [],
              analysis: { type: "ttest", table: "visits", params: { kind: "two_sample", value: "score", group: "school" } } },
    });
    expect(await screen.findByText("Mean score per school", {}, { timeout: 3000 })).toBeInTheDocument();
    expect(api.approvals).toHaveLength(0);
    // The proposed test is reviewed with the SQL.
    expect(screen.getByRole("list", { name: "Statistical analysis" })).toHaveTextContent(
      "Compare means (t-test) on table visits: kind = two_sample, value = score, group = school",
    );
    const sql = screen.getByLabelText("SQL to run");
    expect(sql).toHaveValue(SQL);
    // The analysis runs with the SQL unless the researcher says otherwise.
    expect(screen.getByLabelText(/Also run the\s+statistical analysis/)).toBeChecked();

    // An edit that the server refuses is shown, and nothing runs.
    await userEvent.clear(sql);
    await userEvent.type(sql, "DELETE FROM visits");
    await userEvent.click(screen.getByRole("button", { name: "Approve and run" }));
    expect(await screen.findByText("Only SELECT queries are allowed.")).toBeInTheDocument();
    expect(run.status).toBe("awaiting_approval");

    await userEvent.clear(sql);
    await userEvent.type(sql, SQL);
    await userEvent.click(screen.getByRole("button", { name: "Approve and run" }));
    expect(api.approvals).toEqual([{ id: run.id, sql: undefined }]);

    Object.assign(run, {
      status: "succeeded",
      answer: {
        summary: "North scores higher.",
        claims: [
          { text: "North averages 80.", kind: "result", evidence: ["E1"], verified: true, problems: [] },
          { text: "South averages 99.", kind: "result", evidence: ["E1"], verified: false, problems: ["number 99 is not in the result"] },
        ],
        limitations: ["3 rows only"],
        next_steps: [],
        verified: false,
        unverified_claims: 1,
        evidence: [
          { id: "E1", query_run_id: null, sql_sha256: "a".repeat(64), output_sha256: "b".repeat(64), rows: 2, truncated: false },
          { id: "E2", type: "statistical_result", stats_run_id: "s1", analysis: "ttest", table: "visits", output_sha256: "c".repeat(64), n: 8 },
        ],
      },
      stats_run_id: crypto.randomUUID(),
    });
    const claims = await screen.findByRole("list", { name: "Claims" }, { timeout: 3000 });
    expect(within(claims).getAllByRole("listitem")).toHaveLength(2);
    expect(within(claims).getByText("number 99 is not in the result")).toBeInTheDocument();
    expect(screen.getByText("1 claim could not be checked")).toBeInTheDocument();
    expect(screen.getByRole("list", { name: "Limitations" })).toHaveTextContent("3 rows only");
    expect(screen.getByText(/Evidence E2: Compare means \(t-test\) on visits, 8 observations/)).toBeInTheDocument();
    expect(screen.getByRole("link", { name: "Recent analyses" })).toHaveAttribute("href", `/projects/${run.project_id}/analyze`);
  });

  it("approves the SQL without the proposed analysis", async () => {
    const { api } = await setup({ aiEnabled: true });
    await userEvent.type(await screen.findByLabelText("Question"), "Do the schools differ?");
    await userEvent.click(screen.getByRole("button", { name: "Propose an analysis" }));
    await screen.findByRole("region", { name: "Do the schools differ?" });
    const run = api.aiRuns[0]!;
    Object.assign(run, {
      status: "awaiting_approval",
      sql_text: SQL,
      plan: { understanding: "Means and a test", datasets: ["visits"], steps: [], assumptions: [], expected_output: "", limitations: [],
              analysis: { type: "ttest", table: "visits", params: {} } },
    });
    await userEvent.click(await screen.findByLabelText(/Also run the\s+statistical analysis/, {}, { timeout: 3000 }));
    await userEvent.click(screen.getByRole("button", { name: "Approve and run" }));
    await vi.waitFor(() => expect(api.approvals).toEqual([{ id: run.id, sql: undefined, skipAnalysis: true }]));
  });

  it("shows why a question cannot be asked while the copilot is off", async () => {
    await setup({ aiAdmin: false });
    await userEvent.click(await screen.findByRole("button", { name: "Turn on the copilot" }));
    expect(await screen.findByText(/You do not have permission/)).toBeInTheDocument();
    await userEvent.type(screen.getByLabelText("Question"), "Anything?");
    await userEvent.click(screen.getByRole("button", { name: "Propose an analysis" }));
    expect(await screen.findByText(/turned off for this workspace/)).toBeInTheDocument();
  });
});
