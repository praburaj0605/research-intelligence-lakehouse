import { QueryClient } from "@tanstack/react-query";
import { render, screen, waitFor, within } from "@testing-library/react";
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

  it("shares a final report: organisation links by default, public links only where allowed, then revoked", async () => {
    const api = fakeApi();
    const p = await api.createProject(T1, W1, { title: "Study" });
    const r = await api.createReport(T1, p.id, { title: "Findings", template: "blank" });
    window.history.replaceState(null, "", `/projects/${p.id}/reports/${r.id}`);
    const { unmount } = render(<App api={api} queryClient={new QueryClient({ defaultOptions: { queries: { retry: false } } })} />);
    // Drafts have no share card.
    expect(await screen.findByRole("button", { name: "Finalize report…" })).toBeInTheDocument();
    expect(screen.queryByRole("form", { name: "Create a link to this report" })).toBeNull();
    unmount();

    await api.finalizeReport(T1, r.id);
    render(<App api={api} queryClient={new QueryClient({ defaultOptions: { queries: { retry: false } } })} />);
    const form = await screen.findByRole("form", { name: "Create a link to this report" });
    // Public links are off: no audience choice, organisation only.
    expect(within(form).queryByLabelText("Who can open it")).toBeNull();
    await userEvent.selectOptions(within(form).getByLabelText("Expires after"), "7");
    await userEvent.click(within(form).getByRole("button", { name: "Create link" }));
    expect(await screen.findByText(/it is not shown again/)).toHaveTextContent(`/shared/reports/${"t".repeat(43)}`);
    expect(api.reportShares[0]).toMatchObject({ audience: "organisation" });
    expect(new Date(api.reportShares[0]!.expires_at).getTime() - Date.now()).toBeGreaterThan(6 * 86400000);
    const rows = await screen.findByRole("table", { name: "Links to this report" });
    expect(within(rows).getByText("Organisation members")).toBeInTheDocument();

    // Revoked: gone from the list.
    await userEvent.click(within(rows).getByRole("button", { name: /Revoke link from/ }));
    expect(api.reportShares[0]!.revoked_at).not.toBeNull();
    await waitFor(() => expect(screen.queryByRole("table", { name: "Links to this report" })).toBeNull());

    // PDF download.
    await userEvent.click(screen.getByRole("button", { name: "Download PDF" }));
    expect(api.downloads).toContain(`${r.id}/report.pdf`);
  });

  it("offers links for anyone to admins where the deployment allows them", async () => {
    const api = fakeApi();
    api.features.public_report_links = true;
    const p = await api.createProject(T1, W1, { title: "Study" });
    const r = await api.createReport(T1, p.id, { title: "Findings", template: "blank" });
    await api.finalizeReport(T1, r.id);
    window.history.replaceState(null, "", `/projects/${p.id}/reports/${r.id}`);
    render(<App api={api} queryClient={new QueryClient({ defaultOptions: { queries: { retry: false } } })} />);
    const form = await screen.findByRole("form", { name: "Create a link to this report" });
    await userEvent.selectOptions(await within(form).findByLabelText("Who can open it"), "link");
    expect(within(form).getByText(/without signing in/)).toBeInTheDocument();
    await userEvent.click(within(form).getByRole("button", { name: "Create link" }));
    expect(await screen.findByText(/it is not shown again/)).toHaveTextContent(`/api/public/reports/${"t".repeat(43)}`);
    expect(api.reportShares[0]).toMatchObject({ audience: "link" });
  });

  it("opens a shared report read-only, and explains a dead link", async () => {
    const api = fakeApi();
    const p = await api.createProject(T1, W1, { title: "Study" });
    const r = await api.createReport(T1, p.id, { title: "Findings", template: "blank" });
    await api.finalizeReport(T1, r.id);
    const s = await api.createReportShare(T1, r.id, { audience: "organisation", expires_in_days: 30 });
    window.history.replaceState(null, "", `/shared/reports/${s.token}`);
    const { unmount } = render(<App api={api} queryClient={new QueryClient({ defaultOptions: { queries: { retry: false } } })} />);
    expect(await screen.findByTitle("Shared report")).toHaveAttribute("sandbox", "");
    await userEvent.click(screen.getByRole("button", { name: "Download PDF" }));
    expect(api.downloads).toContain("shared/pdf");
    unmount();

    await api.revokeReportShare(T1, r.id, s.id);
    render(<App api={api} queryClient={new QueryClient({ defaultOptions: { queries: { retry: false } } })} />);
    expect(await screen.findByText("This link does not exist, has expired or was revoked.")).toBeInTheDocument();
    expect(screen.queryByTitle("Shared report")).toBeNull();
  });
});
