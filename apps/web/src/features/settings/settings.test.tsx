import { QueryClient } from "@tanstack/react-query";
import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import { App } from "../../App";
import { fakeApi } from "../../test/fakeApi";

afterEach(() => window.history.replaceState(null, "", "/"));

function open(api: ReturnType<typeof fakeApi>) {
  window.history.replaceState(null, "", "/settings");
  render(<App api={api} queryClient={new QueryClient({ defaultOptions: { queries: { retry: false } } })} />);
}

describe("Automatic provisioning (EN-5.4)", () => {
  it("shows the SCIM address, a new token once, and revokes after confirming", async () => {
    const api = fakeApi();
    open(api);
    expect(await screen.findByText(`${window.location.origin}/api/scim/v2`)).toBeInTheDocument();
    expect(await screen.findByText("No provisioning tokens.")).toBeInTheDocument();
    const form = screen.getByRole("form", { name: "New provisioning token" });
    await userEvent.type(within(form).getByLabelText("Token name"), "Entra ID");
    await userEvent.click(within(form).getByRole("button", { name: "Create token" }));
    expect(await screen.findByText("rdl_scim_SECRET-shown-once")).toBeInTheDocument();
    const list = await screen.findByRole("list", { name: "Provisioning tokens" });
    expect(within(list).getByText("Entra ID")).toBeInTheDocument();
    await userEvent.click(within(list).getByRole("button", { name: "Revoke Entra ID" }));
    expect(api.scimTokens).toHaveLength(1);
    await userEvent.click(within(list).getByRole("button", { name: "Confirm: revoke Entra ID" }));
    expect(await screen.findByText("No provisioning tokens.")).toBeInTheDocument();
  });
});

describe("AI providers (EN-4.4)", () => {
  it("tests the chosen provider and shows use per provider and model", async () => {
    const api = fakeApi();
    api.aiProviders.push({ name: "inhouse", label: "openai-compatible:llama-4" });
    api.aiProvidersDown.push("inhouse");
    api.aiUsageRows.push({ provider: null, model: "claude-sonnet-5-5", runs: 1200, failed_runs: 3, calls: 2410, input_tokens: 1534000, output_tokens: 210500, avg_latency_ms: 2300 });
    open(api);
    await userEvent.click(await screen.findByRole("button", { name: "Test anthropic:claude-sonnet-5-5" }));
    expect(await screen.findByText("It answered in 0.4 s (claude-sonnet-5-5).")).toBeInTheDocument();

    // Switching provider changes what is tested; a failure says why.
    await userEvent.selectOptions(screen.getByLabelText("Model provider"), "inhouse");
    await userEvent.click(screen.getByRole("button", { name: "Test openai-compatible:llama-4" }));
    expect(await screen.findByText("It did not answer: the AI provider failed: 503: overloaded")).toBeInTheDocument();

    const use = screen.getByRole("region", { name: "AI use in the last 30 days" });
    const cells = within(use).getAllByRole("cell").map((c) => c.textContent);
    expect(cells).toEqual(["Deployment default", "claude-sonnet-5-5", "1,200", "3", "2,410", "1,534,000 / 210,500", "2.3 s"]);
  });

  it("says when nothing has been asked yet", async () => {
    open(fakeApi());
    expect(await screen.findByText("No questions asked yet.")).toBeInTheDocument();
  });
});

describe("Workspace settings", () => {
  it("sets retention, downloads and an SSO group mapping", async () => {
    const api = fakeApi();
    open(api);
    await userEvent.type(await screen.findByLabelText("Delete archived projects after (days; blank = keep)"), "365");
    await userEvent.click(screen.getByLabelText(/Allow downloading data/));
    await userEvent.click(screen.getByRole("button", { name: "Save data settings" }));
    expect(await within(screen.getByRole("form", { name: "Downloads and retention" })).findByText("Saved.")).toBeInTheDocument();
    expect([api.quotas.archive_retention_days, api.quotas.allow_export]).toEqual([365, false]);

    const sso = screen.getByRole("form", { name: "Single sign-on role mapping" });
    await userEvent.click(within(sso).getByLabelText("Use this mapping"));
    await userEvent.clear(within(sso).getByLabelText("Group claim"));
    await userEvent.type(within(sso).getByLabelText("Group claim"), "realm_access.roles");
    await userEvent.click(within(sso).getByRole("button", { name: "Add a group" }));
    await userEvent.type(within(sso).getByLabelText("Group 1"), "lab-stewards");
    await userEvent.selectOptions(within(sso).getByLabelText("Role for group 1"), "data_steward");
    await userEvent.type(within(sso).getByLabelText("Email domains (comma-separated)"), "uni.edu");
    // Domains need a role: the server's message is shown.
    await userEvent.click(within(sso).getByRole("button", { name: "Save sign-on mapping" }));
    expect(await within(sso).findByText("set domain_role for the email domains")).toBeInTheDocument();
    expect(within(sso).getByLabelText("Role for these domains")).not.toHaveTextContent("Workspace admin");
    await userEvent.selectOptions(within(sso).getByLabelText("Role for these domains"), "read_only");
    await userEvent.click(within(sso).getByRole("button", { name: "Save sign-on mapping" }));
    expect(await within(sso).findByText("Saved.")).toBeInTheDocument();
    expect(api.sso).toEqual({
      enabled: true, group_claim: "realm_access.roles", group_roles: [{ group: "lab-stewards", role: "data_steward" }],
      email_domains: ["uni.edu"], domain_role: "read_only", deprovision: true,
    });
  });

  it("chooses a named model provider only when the deployment offers one", async () => {
    const api = fakeApi();
    open(api);
    const form = await screen.findByRole("form", { name: "AI copilot settings" });
    // One provider: nothing to choose.
    expect(within(form).queryByLabelText("Model provider")).not.toBeInTheDocument();
  });

  it("saves the workspace's model provider", async () => {
    const api = fakeApi();
    api.aiProviders.push({ name: "inhouse", label: "openai-compatible:llama-4-70b" });
    open(api);
    const form = await screen.findByRole("form", { name: "AI copilot settings" });
    const select = await within(form).findByLabelText("Model provider");
    expect(select).toHaveTextContent("Deployment default (anthropic:claude-sonnet-5-5)");
    await userEvent.selectOptions(select, "inhouse (openai-compatible:llama-4-70b)");
    await userEvent.click(within(form).getByRole("button", { name: "Save AI settings" }));
    expect(await within(form).findByText("Saved.")).toBeInTheDocument();
    expect(api.aiPolicy.provider).toBe("inhouse");
    await userEvent.selectOptions(select, "Deployment default (anthropic:claude-sonnet-5-5)");
    await userEvent.click(within(form).getByRole("button", { name: "Save AI settings" }));
    await vi.waitFor(() => expect(api.aiPolicy.provider).toBeNull());
  });

  it("tells non-admins the settings are for admins", async () => {
    const api = fakeApi();
    api.settingsForbidden = true;
    open(api);
    expect(await screen.findByText("Only workspace admins can view and change these settings.")).toBeInTheDocument();
    expect(screen.queryByRole("form", { name: "Downloads and retention" })).toBeNull();
  });
});

describe("Your data (C2)", () => {
  it("downloads the person's own data as a JSON file", async () => {
    const api = fakeApi();
    const made: Blob[] = [];
    const urls = vi.spyOn(URL, "createObjectURL").mockImplementation((b) => (made.push(b as Blob), "blob:mine"));
    Object.defineProperty(URL, "revokeObjectURL", { value: vi.fn(), configurable: true });
    const names: string[] = [];
    const click = vi.spyOn(HTMLAnchorElement.prototype, "click").mockImplementation(function (this: HTMLAnchorElement) {
      names.push(this.download);
    });
    open(api);
    await userEvent.click(await screen.findByRole("button", { name: "Download my data" }));
    expect(await screen.findByText("Your data was downloaded as my-data.json.")).toBeInTheDocument();
    expect(names).toEqual(["my-data.json"]);
    expect(JSON.parse(await made[0]!.text()).profile.subject).toBe("alice");
    urls.mockRestore();
    click.mockRestore();
  });
});
