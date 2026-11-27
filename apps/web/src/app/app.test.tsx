import { QueryClient } from "@tanstack/react-query";
import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it } from "vitest";
import { App } from "../App";
import type { ApiClient } from "../api/client";
import { fakeApi } from "../test/fakeApi";

function renderAt(path: string, api: ApiClient = fakeApi()) {
  window.history.replaceState(null, "", path);
  const qc = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return render(<App api={api} queryClient={qc} />);
}

afterEach(() => {
  window.history.replaceState(null, "", "/");
  sessionStorage.clear();
});

describe("routing and shell", () => {
  it("redirects / to projects and marks the active nav item", async () => {
    renderAt("/");
    expect(await screen.findByRole("heading", { name: "Research projects" })).toBeInTheDocument();
    expect(window.location.pathname).toBe("/projects");
    const nav = screen.getByRole("navigation", { name: "Main" });
    expect(within(nav).getByRole("link", { name: "Projects" })).toHaveAttribute("aria-current", "page");
  });

  it("shows a not-found page for unknown routes", async () => {
    renderAt("/nope");
    expect(await screen.findByRole("heading", { name: "Page not found" })).toBeInTheDocument();
  });

  it("switches tenant and keeps the choice for the tab", async () => {
    renderAt("/projects");
    const select = await screen.findByLabelText("Organisation", { selector: "select" });
    await userEvent.selectOptions(select, "Learning Lab");
    expect(sessionStorage.getItem("rdl.tenant")).toBe("33333333-3333-4333-8333-333333333333");
  });
});

describe("projects", () => {
  it("creates a project, lists it, and opens its detail page", async () => {
    renderAt("/projects");
    expect(await screen.findByText(/No projects yet/)).toBeInTheDocument();
    await userEvent.type(screen.getByLabelText("Project title"), "Attendance study");
    await userEvent.type(screen.getByLabelText("Research question"), "Does attendance predict completion?");
    await userEvent.type(screen.getByLabelText("Domain"), "education");
    await userEvent.click(screen.getByRole("button", { name: "Create project" }));
    const link = await screen.findByRole("link", { name: "Attendance study" });
    expect(screen.getByLabelText("Project title")).toHaveValue("");
    await userEvent.click(link);
    expect(await screen.findByRole("heading", { level: 1, name: "Attendance study" })).toBeInTheDocument();
    expect(screen.getByText("Does attendance predict completion?")).toBeInTheDocument();
    expect(screen.getByText("education")).toBeInTheDocument();
  });

  it("explains a missing or inaccessible project", async () => {
    renderAt("/projects/44444444-4444-4444-8444-444444444444");
    expect(await screen.findByRole("alert")).toHaveTextContent("does not exist or you do not have access");
  });

  it("links hints to their inputs for screen readers", async () => {
    renderAt("/projects");
    const q = await screen.findByLabelText("Research question");
    expect(q).toHaveAccessibleDescription("Optional. You can add more later.");
  });
});

describe("audit log", () => {
  it("pages through events with a cursor", async () => {
    renderAt("/audit", fakeApi({ auditEvents: 3 }));
    const table = await screen.findByRole("table", { name: "Audit events" });
    expect(within(table).getAllByRole("row")).toHaveLength(3); // header + 2
    expect(within(table).getByText("denied")).toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Load older events" }));
    expect(await within(table).findAllByRole("row")).toHaveLength(4);
    expect(screen.queryByRole("button", { name: "Load older events" })).not.toBeInTheDocument();
  });

  it("explains when the role cannot read the audit log", async () => {
    renderAt("/audit", fakeApi({ auditForbidden: true }));
    expect(await screen.findByRole("alert")).toHaveTextContent("Only tenant admins and auditors");
  });
});
