import { QueryClient } from "@tanstack/react-query";
import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it } from "vitest";
import { App } from "../../App";
import { fakeApi, T1, W1 } from "../../test/fakeApi";

afterEach(() => window.history.replaceState(null, "", "/"));

describe("Project access", () => {
  it("restricts a project, adds and changes members, and shows refusals", async () => {
    const api = fakeApi();
    const p = await api.createProject(T1, W1, { title: "Sensitive cohort" });
    window.history.replaceState(null, "", `/projects/${p.id}`);
    render(<App api={api} queryClient={new QueryClient({ defaultOptions: { queries: { retry: false } } })} />);

    expect(await screen.findByText("Whole workspace")).toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Restrict to members" }));
    expect(await screen.findByText("Members only")).toBeInTheDocument();
    expect(api.access.visibility).toBe("members");

    await userEvent.type(screen.getByLabelText("Member email"), "outsider@else.org");
    await userEvent.click(screen.getByRole("button", { name: "Add member" }));
    expect(await screen.findByText(/Invite them to the workspace first/)).toBeInTheDocument();

    await userEvent.clear(screen.getByLabelText("Member email"));
    await userEvent.type(screen.getByLabelText("Member email"), "bob@example.org");
    await userEvent.selectOptions(screen.getByLabelText("Project role"), "read_only");
    await userEvent.click(screen.getByRole("button", { name: "Add member" }));
    const table = await screen.findByRole("table", { name: "Project members" });
    expect(within(table).getByRole("row", { name: /bob@example.org/ })).toHaveTextContent("Read only");

    await userEvent.selectOptions(screen.getByLabelText("Role for bob@example.org"), "researcher");
    expect(api.access.members.find((m) => m.email === "bob@example.org")?.role).toBe("researcher");
    await userEvent.click(screen.getByRole("button", { name: "Remove bob@example.org" }));
    expect(api.access.members.some((m) => m.email === "bob@example.org")).toBe(false);
  });

  it("hides the controls from people who cannot manage access", async () => {
    const api = fakeApi();
    api.access = { visibility: "members", my_role: "read_only", can_manage: false, members: [] };
    const p = await api.createProject(T1, W1, { title: "Study" });
    window.history.replaceState(null, "", `/projects/${p.id}`);
    render(<App api={api} queryClient={new QueryClient({ defaultOptions: { queries: { retry: false } } })} />);
    expect(await screen.findByText(/Your project role: Read only/)).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Open to the whole workspace" })).toBeNull();
    expect(screen.queryByRole("form", { name: "Add a project member" })).toBeNull();
  });
});
