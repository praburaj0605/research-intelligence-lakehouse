import { QueryClient } from "@tanstack/react-query";
import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import { App } from "../../App";
import { fakeApi, T1, W1 } from "../../test/fakeApi";

afterEach(() => window.history.replaceState(null, "", "/"));

async function open(api = fakeApi(), archived = false) {
  const p = await api.createProject(T1, W1, { title: "Attendance study" });
  if (archived) await api.archiveProject(T1, p.id);
  window.history.replaceState(null, "", `/projects/${p.id}`);
  render(<App api={api} queryClient={new QueryClient({ defaultOptions: { queries: { retry: false } } })} />);
  return { api, p };
}

describe("Research design", () => {
  it("adds hypotheses, variables, notes and milestones and updates them", async () => {
    const { api } = await open();
    const form = await screen.findByRole("form", { name: "Add to the research design" });
    await userEvent.type(within(form).getByLabelText("Hypothesis"), "Mentoring raises attendance");
    await userEvent.type(within(form).getByLabelText("Proposed test"), "Welch t-test");
    await userEvent.click(within(form).getByRole("button", { name: "Add hypothesis" }));
    const hypotheses = await screen.findByRole("list", { name: "Hypotheses" });
    expect(hypotheses).toHaveTextContent("Mentoring raises attendance");
    expect(hypotheses).toHaveTextContent("Unverified");
    expect(hypotheses).toHaveTextContent("Proposed test: Welch t-test");

    await userEvent.selectOptions(within(form).getByLabelText("Kind"), "Variable");
    await userEvent.type(within(form).getByLabelText("Title"), "Attendance rate");
    await userEvent.type(within(form).getByLabelText("Table"), "visits");
    await userEvent.type(within(form).getByLabelText("Column"), "rate");
    await userEvent.click(within(form).getByRole("button", { name: "Add variable" }));
    expect(await screen.findByRole("list", { name: "Variables" })).toHaveTextContent("Outcome · visits.rate");
    expect(api.design.find((d) => d.kind === "variable")!.details.role).toBe("outcome");

    await userEvent.selectOptions(within(form).getByLabelText("Kind"), "Milestone");
    await userEvent.type(within(form).getByLabelText("Title"), "Data collection ends");
    await userEvent.type(within(form).getByLabelText("Due date"), "2027-03-31");
    await userEvent.click(within(form).getByRole("button", { name: "Add milestone" }));
    const milestones = await screen.findByRole("list", { name: "Milestones" });
    expect(milestones).toHaveTextContent("Open · due 2027-03-31");

    // The status of a hypothesis, and a milestone, change in place.
    await userEvent.selectOptions(screen.getByLabelText("Status of Mentoring raises attendance"), "Supported");
    // The badge (not the select's option) shows the new status.
    await vi.waitFor(() =>
      expect(within(hypotheses).getAllByText("Supported").some((el) => el.tagName !== "OPTION")).toBe(true),
    );
    await userEvent.click(screen.getByRole("button", { name: "Mark Data collection ends done" }));
    expect(await within(milestones).findByText("Done")).toBeInTheDocument();
    expect(api.design.find((d) => d.kind === "milestone")!.details.done).toBe(true);

    await userEvent.click(screen.getByRole("button", { name: "Delete Attendance rate" }));
    await vi.waitFor(() => expect(screen.queryByRole("list", { name: "Variables" })).not.toBeInTheDocument());
    expect(api.design).toHaveLength(2);
  });

  it("shows an archived project's design without ways to change it", async () => {
    const api = fakeApi();
    await open(api, true);
    expect(await screen.findByText("No hypotheses, variables, notes or milestones yet.")).toBeInTheDocument();
    expect(screen.queryByRole("form", { name: "Add to the research design" })).not.toBeInTheDocument();
  });
});
