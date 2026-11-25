import { QueryClient } from "@tanstack/react-query";
import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import { App } from "../../App";
import type { ApiClient } from "../../api/client";
import type { Project } from "../../api/schemas";

const T = "11111111-1111-4111-8111-111111111111";
const W = "22222222-2222-4222-8222-222222222222";

function fakeApi(): ApiClient {
  const projects: Project[] = [];
  return {
    me: async () => ({ user_id: T, subject: "alice", personal_tenant_id: T, tenants: [] }),
    listWorkspaces: async () => [{ id: W, tenant_id: T, name: "Personal" }],
    listProjects: async () => [...projects],
    createProject: async (_t, _w, body) => {
      const p: Project = {
        id: crypto.randomUUID(),
        tenant_id: T,
        workspace_id: W,
        title: body.title,
        description: "",
        domain: body.domain ?? "",
        questions: body.questions ?? [],
        tags: [],
        created_at: new Date().toISOString(),
      };
      projects.push(p);
      return p;
    },
  };
}

function renderApp(api: ApiClient) {
  const qc = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return render(<App api={api} queryClient={qc} />);
}

describe("ProjectsPage", () => {
  it("shows an empty state, then lists a newly created project", async () => {
    renderApp(fakeApi());
    expect(await screen.findByText(/No projects yet/)).toBeInTheDocument();
    await userEvent.type(screen.getByLabelText("Project title"), "Attendance study");
    await userEvent.type(screen.getByLabelText(/Research question/), "Does attendance predict completion?");
    await userEvent.click(screen.getByRole("button", { name: "Create project" }));
    expect(await screen.findByText("Attendance study")).toBeInTheDocument();
    expect(screen.getByText(/Does attendance predict completion\?/)).toBeInTheDocument();
    expect(screen.getByLabelText("Project title")).toHaveValue("");
  });

  it("shows the server's error message when the API refuses", async () => {
    const api = fakeApi();
    api.me = async () => {
      const { ApiError } = await import("../../api/client");
      throw new ApiError(401, "unauthorized", "Sign in to continue.");
    };
    renderApp(api);
    expect(await screen.findByRole("alert")).toHaveTextContent("Sign in to continue.");
  });
});
