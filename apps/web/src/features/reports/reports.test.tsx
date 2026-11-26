import { QueryClient } from "@tanstack/react-query";
import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it } from "vitest";
import { App } from "../../App";
import type { StatsRun } from "../../api/schemas";
import { fakeApi, T1, W1 } from "../../test/fakeApi";

afterEach(() => window.history.replaceState(null, "", "/"));

describe("Reports", () => {
  it("creates a report, adds evidence and text, saves, finalizes after confirmation and exports", async () => {
    const api = fakeApi();
    const p = await api.createProject(T1, W1, { title: "Attendance study" });
    const run = await api.createStatsRun(T1, p.id, { analysis: "ttest", table: "scores", params: { value: "score", group: "school" } });
    Object.assign(api.statsRuns[0]!, { status: "succeeded", result: { analysis: "ttest", method: "Welch's two-sample t-test", n: 6 } } as Partial<StatsRun>);
    window.history.replaceState(null, "", `/projects/${p.id}/reports`);
    render(<App api={api} queryClient={new QueryClient({ defaultOptions: { queries: { retry: false } } })} />);

    expect(await screen.findByText("No reports yet.")).toBeInTheDocument();
    await userEvent.type(screen.getByLabelText("Title"), "Scores by school");
    await userEvent.click(screen.getByRole("button", { name: "Create report" }));
    expect(await screen.findByRole("heading", { name: "Scores by school" })).toBeInTheDocument();

    const sections = screen.getByRole("list", { name: "Report sections" });
    expect(within(sections).getAllByRole("listitem")).toHaveLength(2);
    await userEvent.type(screen.getByLabelText("Section 1 text"), "Do North students score higher?");
    const pick = await screen.findByLabelText("Add evidence");
    await within(pick).findByRole("option", { name: /Welch's two-sample t-test on scores/ });
    await userEvent.selectOptions(pick, `stats_run:${run.id}`);
    await userEvent.click(screen.getByRole("button", { name: "Add to report" }));
    await userEvent.click(screen.getByRole("button", { name: "Move section 3 up" }));
    await userEvent.click(screen.getByRole("button", { name: "Save" }));
    const saved = api.reports[0]!;
    expect(saved.blocks).toEqual([
      { type: "text", heading: "Research question", body: "Do North students score higher?" },
      { type: "stats_run", id: run.id, note: "" },
      { type: "text", heading: "Results", body: "" },
    ]);
    // The preview is the server's HTML in a sandbox that runs nothing.
    const frame = await screen.findByTitle("Report preview");
    expect(frame).toHaveAttribute("sandbox", "");

    // Finalizing asks first, naming the report.
    await userEvent.click(screen.getByRole("button", { name: "Finalize report…" }));
    expect(saved.status).toBe("draft");
    await userEvent.click(screen.getByRole("button", { name: "Finalize “Scores by school”" }));
    expect(await screen.findByText(/This report is final/)).toBeInTheDocument();
    expect(screen.queryByRole("list", { name: "Report sections" })).toBeNull();
    expect(screen.getByText("dddddddddddddddd")).toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Download reproducibility bundle" }));
    expect(api.downloads).toContain(`${saved.id}/bundle.zip`);
  });

  it("keeps editing when finalize is cancelled", async () => {
    const api = fakeApi();
    const p = await api.createProject(T1, W1, { title: "Study" });
    const r = await api.createReport(T1, p.id, { title: "Draft one", template: "blank" });
    window.history.replaceState(null, "", `/projects/${p.id}/reports/${r.id}`);
    render(<App api={api} queryClient={new QueryClient({ defaultOptions: { queries: { retry: false } } })} />);
    await userEvent.click(await screen.findByRole("button", { name: "Add a text section" }));
    await userEvent.type(screen.getByLabelText("Section 1 heading"), "Summary");
    await userEvent.click(screen.getByRole("button", { name: "Finalize report…" }));
    await userEvent.click(screen.getByRole("button", { name: "Keep editing" }));
    expect(api.reports[0]!.status).toBe("draft");
    expect(screen.getByLabelText("Section 1 heading")).toHaveValue("Summary");
  });
});
