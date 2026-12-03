import { QueryClient } from "@tanstack/react-query";
import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it } from "vitest";
import { App } from "../../App";
import { fakeApi, T2 } from "../../test/fakeApi";

afterEach(() => {
  window.history.replaceState(null, "", "/");
  sessionStorage.clear();
});

function open(api: ReturnType<typeof fakeApi>, path: string) {
  window.history.replaceState(null, "", path);
  render(
    <App
      api={api}
      queryClient={
        new QueryClient({ defaultOptions: { queries: { retry: false } } })
      }
    />,
  );
}

async function createOrganisation(name: string) {
  await userEvent.click(
    await screen.findByRole("link", { name: "New organisation" }),
  );
  await userEvent.type(await screen.findByLabelText("Organisation name"), name);
  await userEvent.click(
    screen.getByRole("button", { name: "Create organisation" }),
  );
  return screen.findByRole("heading", { level: 1, name: `Members of ${name}` });
}

describe("Organisations and members", () => {
  it("says the invitation was emailed when the deployment sends email (US-2.2)", async () => {
    const api = fakeApi();
    api.features.invitation_emails = true;
    open(api, "/projects");
    await createOrganisation("Mail University");
    const form = await screen.findByRole("form", { name: "Invite someone" });
    await userEvent.type(
      within(form).getByLabelText("Email address"),
      "dana@uni.example",
    );
    await userEvent.click(
      within(form).getByRole("button", { name: "Send invitation" }),
    );
    expect(await screen.findByRole("status")).toHaveTextContent(
      "They will get an email asking them to sign in.",
    );
  });

  it("explains that a personal workspace has no members", async () => {
    open(fakeApi(), "/members");
    expect(
      await screen.findByText(/Your personal workspace is just for you/),
    ).toBeInTheDocument();
    expect(
      screen.getByRole("link", { name: "create an organisation" }),
    ).toHaveAttribute("href", "/organisations/new");
  });

  it("tells a non-admin why they cannot manage members", async () => {
    sessionStorage.setItem("rdl.tenant", T2);
    open(fakeApi(), "/members");
    expect(
      await screen.findByText(
        "Only organisation admins can manage members. Your role: Researcher.",
      ),
    ).toBeInTheDocument();
    expect(screen.queryByRole("form", { name: "Invite someone" })).toBeNull();
  });

  it("creates an organisation, switches to it and makes the creator its admin", async () => {
    open(fakeApi(), "/projects");
    await createOrganisation("Demo University");
    expect(
      screen.getByLabelText("Organisation", { selector: "select" }),
    ).toHaveDisplayValue("Demo University");
    const row = await screen.findByRole("row", { name: /Alice \(you\)/ });
    expect(within(row).getByLabelText("Role for Alice")).toHaveValue(
      "tenant_admin",
    );
  });

  it("invites and withdraws, keeps the last admin, changes roles and removes with confirmation", async () => {
    const api = fakeApi();
    open(api, "/projects");
    await createOrganisation("Demo University");
    const tid = [...api.orgMembers.keys()].pop()!;

    // Invite, then withdraw.
    const form = screen.getByRole("form", { name: "Invite someone" });
    await userEvent.type(
      within(form).getByLabelText("Email address"),
      "Bob@Uni.Example",
    );
    await userEvent.selectOptions(
      within(form).getByLabelText("Role"),
      "data_steward",
    );
    await userEvent.click(
      within(form).getByRole("button", { name: "Send invitation" }),
    );
    const invite = await screen.findByRole("row", { name: /bob@uni\.example/ });
    expect(within(invite).getByText("Data steward")).toBeInTheDocument();
    expect(within(form).getByLabelText("Email address")).toHaveValue("");
    expect(screen.getByRole("status")).toHaveTextContent(
      "Let them know to sign in with that email address.",
    );
    await userEvent.click(
      within(invite).getByRole("button", {
        name: "Withdraw invitation for bob@uni.example",
      }),
    );
    expect(
      await screen.findByText("No pending invitations."),
    ).toBeInTheDocument();

    // The only admin cannot step down.
    await userEvent.selectOptions(
      screen.getByLabelText("Role for Alice"),
      "researcher",
    );
    expect(
      await screen.findByText(/needs at least one admin/),
    ).toBeInTheDocument();
    await waitFor(() =>
      expect(screen.getByLabelText("Role for Alice")).toHaveValue(
        "tenant_admin",
      ),
    );

    // Bob joins (as if he accepted at sign-in); his role changes and he can be removed.
    const m = api.orgMembers.get(tid)!;
    m.members.push({
      user_id: "00000000-0000-4000-8000-0000000000b0",
      email: "bob@uni.example",
      display_name: "Bob",
      role: "researcher",
      source: "invitation",
      joined_at: "2026-11-28T10:00:00Z",
    });
    // Leave and come back: the list is fetched again.
    const nav = screen.getByRole("navigation", { name: "Main" });
    await userEvent.click(within(nav).getByRole("link", { name: "Projects" }));
    await userEvent.click(within(nav).getByRole("link", { name: "Members" }));
    await userEvent.selectOptions(
      await screen.findByLabelText("Role for Bob"),
      "auditor",
    );
    await waitFor(() =>
      expect(m.members.find((x) => x.display_name === "Bob")?.role).toBe(
        "auditor",
      ),
    );
    await userEvent.click(screen.getByRole("button", { name: "Remove Bob" }));
    expect(m.members).toHaveLength(2); // nothing removed before confirming
    await userEvent.click(screen.getByRole("button", { name: "Keep" }));
    await userEvent.click(screen.getByRole("button", { name: "Remove Bob" }));
    await userEvent.click(
      screen.getByRole("button", { name: "Confirm: remove Bob" }),
    );
    await waitFor(() =>
      expect(screen.queryByRole("row", { name: /Bob/ })).toBeNull(),
    );
    expect(m.members.map((x) => x.display_name)).toEqual(["Alice"]);
  });
});
