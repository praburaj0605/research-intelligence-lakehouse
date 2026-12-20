import { QueryClient } from "@tanstack/react-query";
import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it } from "vitest";
import { App } from "../../App";
import { fakeApi } from "../../test/fakeApi";

afterEach(() => {
  window.history.replaceState(null, "", "/");
  sessionStorage.clear();
});

function open(api: ReturnType<typeof fakeApi>, path: string) {
  window.history.replaceState(null, "", path);
  render(<App api={api} queryClient={new QueryClient({ defaultOptions: { queries: { retry: false } } })} />);
}

describe("Teams and the platform console", () => {
  it("lets an organisation admin create a team and add a member", async () => {
    const api = fakeApi();
    open(api, "/organisations/new");
    await userEvent.type(await screen.findByLabelText("Organisation name"), "Lab");
    await userEvent.click(screen.getByRole("button", { name: "Create organisation" }));
    await screen.findByRole("heading", { level: 1, name: "Members of Lab" });
    await userEvent.click(screen.getByRole("link", { name: "Teams" }));
    await userEvent.type(await screen.findByLabelText("Team name"), "Genomics");
    await userEvent.click(screen.getByRole("button", { name: "Create team" }));
    const team = await screen.findByRole("region", { name: "Team Genomics" });
    expect(team).toHaveTextContent("0 members");
    const select = await screen.findByLabelText("Add a member to Genomics");
    await userEvent.selectOptions(select, within(select).getAllByRole("option")[1]!);
    await userEvent.click(screen.getByRole("button", { name: "Add member" }));
    expect(await screen.findByText("1 member", { exact: false })).toBeInTheDocument();
  });

  it("shows the platform console only to platform staff", async () => {
    const plain = fakeApi();
    open(plain, "/platform");
    expect(await screen.findByText("This area is for platform staff.")).toBeInTheDocument();
    expect(screen.queryByRole("link", { name: "Platform" })).not.toBeInTheDocument();
  });

  it("lets an operator provision, suspend and reactivate an organisation", async () => {
    const api = fakeApi();
    api.platformRole = "platform_operator";
    open(api, "/platform");
    await userEvent.type(await screen.findByLabelText("Organisation name"), "Brainlab");
    await userEvent.type(screen.getByLabelText("First admin's email"), "boss@example.org");
    await userEvent.click(screen.getByRole("button", { name: "Provision" }));
    expect(await screen.findByRole("cell", { name: "Brainlab" })).toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Suspend Brainlab" }));
    expect(await screen.findByText("a reason is required")).toBeInTheDocument();
    await userEvent.type(screen.getByLabelText("Reason for Brainlab"), "unpaid invoice");
    await userEvent.click(screen.getByRole("button", { name: "Suspend Brainlab" }));
    expect(await screen.findByText("suspended")).toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Reactivate Brainlab" }));
    expect(await screen.findByText("active")).toBeInTheDocument();
  });
});
