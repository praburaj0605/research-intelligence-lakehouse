import { QueryClient } from "@tanstack/react-query";
import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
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

async function inOrg(api: ReturnType<typeof fakeApi>) {
  open(api, "/organisations/new");
  await userEvent.type(await screen.findByLabelText("Organisation name"), "Lab");
  await userEvent.click(screen.getByRole("button", { name: "Create organisation" }));
  await screen.findByRole("heading", { level: 1, name: "Members of Lab" });
}

describe("Access page", () => {
  it("shows usage with an 80 percent flag and lets an admin set a fair share", async () => {
    const api = fakeApi();
    api.usage = { queries: 8, limit: 10, percent: 80, alert: true, per_user_limit: null, users: [{ id: "u1", name: "alice@uni.example", queries: 8, limit: null, percent: null, alert: false }], projects: [{ id: "p1", name: "Study", queries: 4, limit: 5, percent: 80, alert: true }] };
    await inOrg(api);
    await userEvent.click(screen.getByRole("link", { name: "Access" }));
    const usage = await screen.findByRole("region", { name: "Usage today" });
    expect(usage).toHaveTextContent("8 queries today (UTC) of 10 (80%)");
    expect(within(usage).getByText("Over 80% of the limit")).toBeInTheDocument();
    expect(within(usage).getByText("Near its budget")).toBeInTheDocument();
    await userEvent.type(within(usage).getByLabelText("Queries per person per day"), "3");
    await userEvent.click(within(usage).getByRole("button", { name: "Set limit" }));
    expect(await within(usage).findByText("Now 3.", { exact: false })).toBeInTheDocument();
    expect(api.fairShare).toBe(3);
  });

  it("walks an access review: keep, remove, and no deciding on yourself", async () => {
    const api = fakeApi();
    await inOrg(api);
    const orgId = [...api.orgMembers.keys()].at(-1)!;
    api.orgMembers.get(orgId)!.members.push({ user_id: "99999999-9999-4999-8999-999999999999", email: "gus@x.org", display_name: null, role: "collaborator", source: "invitation", joined_at: "2026-12-01T00:00:00Z", is_guest: true, valid_until: "2027-01-01T00:00:00Z" });
    await userEvent.click(screen.getByRole("link", { name: "Access" }));
    const review = await screen.findByRole("region", { name: "Access review" });
    await userEvent.click(within(review).getByRole("button", { name: "Start a review" }));
    expect(await within(review).findByText("Another owner decides this one.")).toBeInTheDocument();
    await userEvent.click(await within(review).findByRole("button", { name: "Remove gus@x.org" }));
    expect(await within(review).findByText("Removed")).toBeInTheDocument();
    expect(api.orgMembers.get(orgId)!.members.some((m) => m.email === "gus@x.org")).toBe(false);
  });

  it("turns support access on and lets an owner approve then revoke a request", async () => {
    const api = fakeApi();
    await inOrg(api);
    api.supportRequests.push({ id: "r1", requested_by: "s1", requester_email: "sam@platform.example", reason: "Investigating a failed job", minutes: 30, status: "pending", created_at: "2026-12-20T00:00:00Z", expires_at: null });
    await userEvent.click(screen.getByRole("link", { name: "Access" }));
    const card = await screen.findByRole("region", { name: "Support access" });
    const sw = await within(card).findByLabelText("Allow support requests");
    expect(sw).not.toBeChecked();
    await userEvent.click(sw);
    await vi.waitFor(() => expect(api.supportOn).toBe(true));
    await userEvent.click(await within(card).findByRole("button", { name: "Approve request from sam@platform.example" }));
    expect(await within(card).findByRole("button", { name: "Revoke access for sam@platform.example" })).toBeInTheDocument();
    await userEvent.click(within(card).getByRole("button", { name: "Revoke access for sam@platform.example" }));
    expect(await within(card).findByText("revoked")).toBeInTheDocument();
    // Switching it off revokes whatever is open.
    api.supportRequests.push({ id: "r2", requested_by: "s2", requester_email: "ann@platform.example", reason: "Another look at the logs", minutes: 30, status: "pending", created_at: "2026-12-20T00:00:00Z", expires_at: null });
    await userEvent.click(screen.getByLabelText("Allow support requests"));
    await vi.waitFor(() => expect(api.supportRequests.find((r) => r.id === "r2")!.status).toBe("revoked"));
  });

  it("claims a domain, refuses an unproved one, then verifies it", async () => {
    const api = fakeApi();
    await inOrg(api);
    await userEvent.click(screen.getByRole("link", { name: "Access" }));
    const card = await screen.findByRole("region", { name: "Verified domains" });
    await userEvent.type(within(card).getByLabelText("Domain"), "uni.edu");
    await userEvent.click(within(card).getByRole("button", { name: "Claim domain" }));
    expect(await within(card).findByText("_rdl-verify.uni.edu")).toBeInTheDocument();
    await userEvent.click(within(card).getByRole("button", { name: "Verify uni.edu" }));
    expect(await within(card).findByText("no TXT record", { exact: false })).toBeInTheDocument();
    expect(within(card).getByText("Not verified")).toBeInTheDocument();
    api.dnsPublished.add("uni.edu");
    await userEvent.click(within(card).getByRole("button", { name: "Verify uni.edu" }));
    expect(await within(card).findByText("Verified")).toBeInTheDocument();
  });

  it("shows which rules the platform has locked", async () => {
    const api = fakeApi();
    api.platformRules = { mfa: true, export: false };
    await inOrg(api);
    await userEvent.click(screen.getByRole("link", { name: "Access" }));
    const card = await screen.findByRole("region", { name: "Rules that apply" });
    expect(await within(card).findByText("Downloads: off", { exact: false })).toBeInTheDocument();
    expect(within(card).getAllByText("Set by the platform")).toHaveLength(2);
    expect(within(card).getByLabelText("Require multi-factor sign-in for this organisation")).toBeDisabled();
  });
});

describe("Platform rules and support requests", () => {
  it("lets an operator set rules and ask for support access", async () => {
    const api = fakeApi();
    api.platformRole = "platform_operator";
    api.platformOrgs.push({ id: "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa", name: "Brainlab", plan: "standard", status: "active", status_reason: null, created_at: "2026-12-01T00:00:00Z", status_changed_at: "2026-12-01T00:00:00Z", deletion_scheduled_at: null, deletion_requested_at: null, members: 1, workspaces: 0 });
    open(api, "/platform");
    const rules = await screen.findByRole("region", { name: "Platform rules" });
    await userEvent.click(within(rules).getByLabelText("Turn downloads off everywhere"));
    await within(rules).findByLabelText("Turn downloads off everywhere");
    expect(api.platformRules.export).toBe(false);
    await userEvent.type(within(rules).getByLabelText("Longest archive retention (days)"), "90");
    await userEvent.click(within(rules).getByRole("button", { name: "Set cap" }));
    expect(await within(rules).findByText("Now 90 days.")).toBeInTheDocument();

    const support = await screen.findByRole("region", { name: "Support access" });
    await userEvent.selectOptions(await within(support).findByLabelText("Organisation"), "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa");
    await userEvent.type(within(support).getByLabelText("Reason"), "short");
    await userEvent.click(within(support).getByRole("button", { name: "Request access" }));
    expect(await within(support).findByText("invalid reason or duration")).toBeInTheDocument();
    api.supportOn = true;
    await userEvent.clear(within(support).getByLabelText("Reason"));
    await userEvent.type(within(support).getByLabelText("Reason"), "Investigating a failed job");
    await userEvent.click(within(support).getByRole("button", { name: "Request access" }));
    expect(await within(support).findByText("pending")).toBeInTheDocument();
  });

  it("gives an auditor the rules but no way to change them", async () => {
    const api = fakeApi();
    api.platformRole = "platform_auditor";
    open(api, "/platform");
    const rules = await screen.findByRole("region", { name: "Platform rules" });
    expect(within(rules).getByLabelText("Turn downloads off everywhere")).toBeDisabled();
    expect(screen.queryByRole("region", { name: "Support access" })).not.toBeInTheDocument();
  });
});

describe("Member access controls", () => {
  it("invites a guest only with an end date, and sets an owner and end date", async () => {
    const api = fakeApi();
    await inOrg(api);
    await userEvent.type(screen.getByLabelText("Email address"), "gus@x.org");
    await userEvent.click(screen.getByLabelText("Guest (an outside collaborator whose access ends)", { exact: false }));
    await userEvent.click(screen.getByRole("button", { name: "Send invitation" }));
    expect(screen.queryByText("Invitation recorded", { exact: false })).not.toBeInTheDocument();
    await userEvent.type(screen.getByLabelText("Guest access ends on"), "2027-01-15");
    await userEvent.click(screen.getByRole("button", { name: "Send invitation" }));
    expect(await screen.findByText("Invitation recorded", { exact: false })).toBeInTheDocument();
    const orgId = [...api.orgMembers.keys()].at(-1)!;
    expect(api.orgMembers.get(orgId)!.invitations.some((i) => i.email === "gus@x.org")).toBe(true);

    await userEvent.click(screen.getByRole("button", { name: /^Make .* an owner$/ }));
    expect(await screen.findByText("Owner")).toBeInTheDocument();
    await userEvent.type(screen.getByLabelText(/^Access ends for /), "2027-02-01");
    await userEvent.click(screen.getByRole("button", { name: "Set end date" }));
    await vi.waitFor(() => expect(api.orgMembers.get(orgId)!.members.find((m) => m.role === "tenant_admin")!.valid_until).toBeTruthy());
    expect(await screen.findByText(/Access ends .*2027/)).toBeInTheDocument();
    const orgMember = api.orgMembers.get(orgId)!.members.find((m) => m.role === "tenant_admin")!;
    expect(orgMember.valid_until).toContain("2027-02-01");
  });
});

describe("Platform usage and audit", () => {
  const org = { id: "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa", name: "Brainlab", plan: "standard", status: "active" as const, status_reason: null, created_at: "2026-12-01T00:00:00Z", status_changed_at: "2026-12-01T00:00:00Z", deletion_scheduled_at: null, deletion_requested_at: null, members: 1, workspaces: 0 };

  it("shows per-organisation usage, busiest first", async () => {
    const api = fakeApi();
    api.platformRole = "support";
    api.platformOrgs.push(org, { ...org, id: "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb", name: "Quietlab" });
    api.platformUsageRows.push(
      { tenant_id: "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb", queries_today: 0, queries_7d: 2, last_query_at: null, active_users_7d: 1 },
      { tenant_id: org.id, queries_today: 5, queries_7d: 40, last_query_at: "2026-12-20T09:00:00Z", active_users_7d: 3 },
    );
    open(api, "/platform");
    const table = await screen.findByRole("table", { name: "Usage by organisation" });
    const rows = within(table).getAllByRole("row").slice(1);
    expect(rows[0]).toHaveTextContent("Brainlab");
    expect(rows[0]).toHaveTextContent("40");
    expect(rows[1]).toHaveTextContent("Quietlab");
    expect(rows[1]).toHaveTextContent("Never");
    // Support staff see usage but not the audit log.
    expect(screen.queryByRole("heading", { name: "Platform audit log" })).not.toBeInTheDocument();
  });

  it("shows the audit log to an auditor with organisation names", async () => {
    const api = fakeApi();
    api.platformRole = "platform_auditor";
    api.platformOrgs.push(org);
    api.platformAuditRows.push(
      { id: "1", actor_id: "u1", action: "tenant.provision", tenant_id: org.id, outcome: "success", occurred_at: "2026-12-20T09:00:00Z" },
      { id: "2", actor_id: "u1", action: "platform_member.set", tenant_id: null, outcome: "success", occurred_at: "2026-12-19T09:00:00Z" },
    );
    open(api, "/platform");
    const table = await screen.findByRole("table", { name: "Platform audit log" });
    const rows = within(table).getAllByRole("row").slice(1);
    expect(rows[0]).toHaveTextContent("tenant.provision");
    expect(rows[0]).toHaveTextContent("Brainlab");
    expect(rows[1]).toHaveTextContent("Platform");
  });
});

describe("Workspace owners", () => {
  it("names an owner, keeps guests and read-only members out of the list, and removes them", async () => {
    const api = fakeApi();
    await inOrg(api);
    const orgId = [...api.orgMembers.keys()].at(-1)!;
    const base = { display_name: null, source: "invitation" as const, joined_at: "2026-12-01T00:00:00Z" };
    api.orgMembers.get(orgId)!.members.push(
      { ...base, user_id: "aaaa1111-1111-4111-8111-111111111111", email: "bea@x.org", role: "researcher" },
      { ...base, user_id: "aaaa2222-2222-4222-8222-222222222222", email: "viewer@x.org", role: "read_only" },
      { ...base, user_id: "aaaa3333-3333-4333-8333-333333333333", email: "gus@x.org", role: "collaborator", is_guest: true },
    );
    await userEvent.click(screen.getByRole("link", { name: "Access" }));
    const card = await screen.findByRole("region", { name: "Workspace owners" });
    expect(await within(card).findByText("No owners named. Organisation admins manage this workspace.")).toBeInTheDocument();
    const person = within(card).getByLabelText("Person");
    const options = within(person).getAllByRole("option").map((o) => o.textContent);
    expect(options).toContain("bea@x.org");
    expect(options).not.toContain("viewer@x.org");
    expect(options).not.toContain("gus@x.org");
    await userEvent.selectOptions(person, "aaaa1111-1111-4111-8111-111111111111");
    await userEvent.click(within(card).getByRole("button", { name: "Make owner" }));
    const list = await within(card).findByRole("list", { name: "Workspace owners" });
    expect(within(list).getAllByRole("listitem")).toHaveLength(1);
    expect(within(list).getByRole("listitem")).toHaveTextContent("bea@x.org");
    await userEvent.click(within(list).getByRole("button", { name: "Remove owner bea@x.org" }));
    expect(await within(card).findByText("No owners named. Organisation admins manage this workspace.")).toBeInTheDocument();
  });
});

describe("Owner requests", () => {
  it("lists a request from another owner, confirms it, and refuses your own", async () => {
    const api = fakeApi();
    await inOrg(api);
    const orgId = [...api.orgMembers.keys()].at(-1)!;
    const base = { display_name: null, source: "invitation" as const, joined_at: "2026-12-01T00:00:00Z", role: "tenant_admin" as const };
    api.orgMembers.get(orgId)!.members.push(
      { ...base, user_id: "bbbb1111-1111-4111-8111-111111111111", email: "second@x.org", is_owner: true },
      { ...base, user_id: "bbbb2222-2222-4222-8222-222222222222", email: "third@x.org" },
      { ...base, user_id: "bbbb3333-3333-4333-8333-333333333333", email: "fourth@x.org" },
    );
    const mk = (user_id: string, email: string, proposed_by: string) => ({ user_id, email, proposed_by, proposed_by_email: proposed_by === "other" ? "second@x.org" : "you@example.org", created_at: "2026-12-20T00:00:00Z", expires_at: "2026-12-27T00:00:00Z" });
    api.ownerRequests.set(orgId, [mk("bbbb2222-2222-4222-8222-222222222222", "third@x.org", "other"), mk("bbbb3333-3333-4333-8333-333333333333", "fourth@x.org", "11111111-1111-4111-8111-111111111111")]);
    await userEvent.click(screen.getByRole("link", { name: "Access" }));
    const list = await screen.findByRole("list", { name: "Owner requests" });
    expect(within(list).getAllByRole("listitem")).toHaveLength(2);
    // Your own proposal is refused by the server.
    await userEvent.click(within(list).getByRole("button", { name: "Confirm fourth@x.org as owner" }));
    expect(await screen.findByText("Another owner has to confirm this request.")).toBeInTheDocument();
    // Someone else's is confirmed and becomes an owner.
    await userEvent.click(within(list).getByRole("button", { name: "Confirm third@x.org as owner" }));
    await vi.waitFor(() => expect(api.orgMembers.get(orgId)!.members.find((m) => m.email === "third@x.org")!.is_owner).toBe(true));
    // Cancelling removes the request.
    await userEvent.click(await within(list).findByRole("button", { name: "Cancel request for fourth@x.org" }));
    await vi.waitFor(() => expect(screen.queryByRole("list", { name: "Owner requests" })).not.toBeInTheDocument());
  });
});
