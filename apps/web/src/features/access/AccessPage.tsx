import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useState, type FormEvent } from "react";
import { ApiError } from "../../api/client";
import { useApi } from "../../api/context";
import { useTenant } from "../../app/tenant-context";
import { Alert, Badge, Button, Card, EmptyState, Loading, PageHeader, TextField } from "../../design-system/components";

const message = (e: unknown, fallback: string) => (e instanceof ApiError ? e.message : fallback);
const when = (iso?: string | null) => (iso ? new Date(iso).toLocaleString() : "");

/** Access (AM-5, AM-4, AM-2): reviews, support access, verified domains, usage and rules. Admins; some actions are for owners. */
export function AccessPage() {
  const { me, tenantId } = useTenant();
  const tenant = me.tenants.find((t) => t.id === tenantId);
  return (
    <div className="stack">
      <PageHeader
        title="Access"
        description="Review who has elevated access, decide who may help from support, prove your domains, and watch usage and rules."
      />
      {tenant?.kind === "personal" ? (
        <EmptyState>These controls belong to organisations. Switch to an organisation to use them.</EmptyState>
      ) : tenant?.role !== "tenant_admin" ? (
        <Alert>Only organisation admins can manage access.</Alert>
      ) : (
        <>
          <UsageCard tenantId={tenantId} />
          <PolicyCard tenantId={tenantId} />
          <ReviewCard tenantId={tenantId} selfId={me.user_id} />
          <OwnerRequestsCard tenantId={tenantId} />
          <WorkspaceOwnersCard tenantId={tenantId} />
          <SupportCard tenantId={tenantId} />
          <DomainsCard tenantId={tenantId} />
        </>
      )}
    </div>
  );
}

function UsageCard({ tenantId }: { tenantId: string }) {
  const api = useApi();
  const qc = useQueryClient();
  const usage = useQuery({ queryKey: ["usage", tenantId], queryFn: () => api.getUsage(tenantId) });
  const share = useQuery({ queryKey: ["fair-share", tenantId], queryFn: () => api.getFairShare(tenantId) });
  const [limit, setLimit] = useState("");
  const save = useMutation({
    mutationFn: (n: number | null) => api.setFairShare(tenantId, n),
    onSuccess: async () => {
      setLimit("");
      await qc.invalidateQueries({ queryKey: ["fair-share", tenantId] });
      await qc.invalidateQueries({ queryKey: ["usage", tenantId] });
    },
  });
  if (usage.isPending || share.isPending) return <Loading label="Loading usage…" />;
  if (usage.isError) return <Alert>{message(usage.error, "Could not load usage.")}</Alert>;
  const u = usage.data;
  const each = share.data?.queries_per_day;
  return (
    <Card title="Usage today">
      <h2>Usage today</h2>
      <p>
        {u.queries} {u.queries === 1 ? "query" : "queries"} today (UTC)
        {u.limit ? ` of ${u.limit} (${u.percent ?? 0}%)` : ", no organisation limit set"}{" "}
        {u.alert && <Badge tone="danger">Over 80% of the limit</Badge>}
      </p>
      {u.projects.length > 0 && (
        <ul aria-label="Projects by queries today">
          {u.projects.map((p) => (
            <li key={p.id}>
              {p.name}: {p.queries}
              {p.limit ? ` of ${p.limit}` : ""} {p.alert && <Badge tone="danger">Near its budget</Badge>}
            </li>
          ))}
        </ul>
      )}
      {u.users.length > 0 && (
        <ul aria-label="People by queries today">
          {u.users.map((p) => (
            <li key={p.id}>
              {p.name}: {p.queries}
              {p.limit ? ` of ${p.limit}` : ""} {p.alert && <Badge tone="danger">Near their share</Badge>}
            </li>
          ))}
        </ul>
      )}
      <form
        className="form"
        aria-label="Fair share"
        onSubmit={(e: FormEvent) => {
          e.preventDefault();
          const n = Number(limit);
          if (Number.isInteger(n) && n >= 1) save.mutate(n);
        }}
      >
        <TextField
          label="Queries per person per day"
          type="number"
          min={1}
          value={limit}
          onChange={(e) => setLimit(e.target.value)}
        />
        <p className="field-hint">{each ? `Now ${each}. ` : "Not set. "}A person's limit cannot be above the organisation's.</p>
        <Button type="submit" disabled={save.isPending || !limit}>Set limit</Button>{" "}
        {each ? <Button type="button" onClick={() => save.mutate(null)}>Remove limit</Button> : null}
        {save.isError && <Alert>{message(save.error, "Could not set the limit.")}</Alert>}
      </form>
    </Card>
  );
}

function PolicyCard({ tenantId }: { tenantId: string }) {
  const api = useApi();
  const qc = useQueryClient();
  const policy = useQuery({ queryKey: ["policy", tenantId], queryFn: () => api.getPolicy(tenantId) });
  const mfa = useMutation({
    mutationFn: (required: boolean) => api.setOrgMfa(tenantId, required),
    onSuccess: () => qc.invalidateQueries({ queryKey: ["policy", tenantId] }),
  });
  if (policy.isPending) return <Loading label="Loading rules…" />;
  if (policy.isError) return <Alert>{message(policy.error, "Could not load rules.")}</Alert>;
  const p = policy.data;
  const row = (label: string, item: { effective: boolean; locked_by_platform: boolean }, on: string, off: string) => (
    <li>
      {label}: {item.effective ? on : off}{" "}
      {item.locked_by_platform && <Badge>Set by the platform</Badge>}
    </li>
  );
  return (
    <Card title="Rules that apply">
      <h2>Rules that apply</h2>
      <ul>
        {row("Downloads", p.export_allowed, "allowed", "off")}
        {row("AI copilot", p.ai_allowed, "allowed", "off")}
        {row("Multi-factor sign-in", p.mfa_required, "required", "not required")}
        <li>
          Archive retention: {p.retention_days ? `${p.retention_days} days` : "kept"}
          {p.retention_max_days ? ` (the platform allows at most ${p.retention_max_days})` : ""}
        </li>
      </ul>
      <label>
        <input
          type="checkbox"
          checked={p.mfa_required.effective}
          disabled={p.mfa_required.locked_by_platform || mfa.isPending}
          onChange={(e) => mfa.mutate(e.target.checked)}
        />{" "}
        Require multi-factor sign-in for this organisation
      </label>
      {mfa.isError && <Alert>{message(mfa.error, "Only an owner can change this.")}</Alert>}
    </Card>
  );
}

function ReviewCard({ tenantId, selfId }: { tenantId: string; selfId: string }) {
  const api = useApi();
  const qc = useQueryClient();
  const key = ["access-review", tenantId];
  const review = useQuery({ queryKey: key, queryFn: () => api.latestAccessReview(tenantId) });
  const refresh = () => qc.invalidateQueries({ queryKey: key });
  const start = useMutation({ mutationFn: () => api.startAccessReview(tenantId), onSuccess: refresh });
  const decide = useMutation({
    mutationFn: (v: { id: string; user: string; d: "keep" | "remove" }) => api.decideReviewItem(tenantId, v.id, v.user, v.d),
    onSettled: async () => {
      await refresh();
      await qc.invalidateQueries({ queryKey: ["tenant-members", tenantId] });
    },
  });
  if (review.isPending) return <Loading label="Loading review…" />;
  const r = review.data;
  const open = r && !r.closed_at;
  return (
    <Card title="Access review">
      <h2>Access review</h2>
      <p>Owners, admins, workspace owners, data stewards and guests. Keep each person or remove their access. You cannot decide your own.</p>
      {!open && (
        <Button type="button" variant="primary" onClick={() => start.mutate()} disabled={start.isPending}>
          Start a review
        </Button>
      )}
      {r && (
        <>
          <p className="meta">
            {open ? "Open" : `Finished ${when(r.closed_at)}`} · started {when(r.created_at)}
          </p>
          <ul aria-label="Review items">
            {r.items.map((i) => {
              const who = i.email ?? i.user_id;
              return (
                <li key={i.user_id}>
                  {who} · {i.role.replace("_", " ")} {i.is_owner && <Badge>Owner</Badge>} {i.is_guest && <Badge>Guest</Badge>}{" "}
                  {i.decision ? (
                    <Badge tone={i.decision === "keep" ? "success" : "danger"}>{i.decision === "keep" ? "Kept" : "Removed"}</Badge>
                  ) : open && i.user_id !== selfId ? (
                    <>
                      <Button type="button" onClick={() => decide.mutate({ id: r.id, user: i.user_id, d: "keep" })} aria-label={`Keep ${who}`}>
                        Keep
                      </Button>{" "}
                      <Button type="button" onClick={() => decide.mutate({ id: r.id, user: i.user_id, d: "remove" })} aria-label={`Remove ${who}`}>
                        Remove
                      </Button>
                    </>
                  ) : open ? (
                    <span className="meta">Another owner decides this one.</span>
                  ) : null}
                </li>
              );
            })}
          </ul>
        </>
      )}
      {(start.isError || decide.isError) && <Alert>{message(start.error ?? decide.error, "Could not update the review.")}</Alert>}
    </Card>
  );
}

function SupportCard({ tenantId }: { tenantId: string }) {
  const api = useApi();
  const qc = useQueryClient();
  const on = useQuery({ queryKey: ["support-switch", tenantId], queryFn: () => api.getSupportSwitch(tenantId) });
  const list = useQuery({ queryKey: ["support-requests", tenantId], queryFn: () => api.listSupportRequests(tenantId) });
  const refresh = async () => {
    await qc.invalidateQueries({ queryKey: ["support-switch", tenantId] });
    await qc.invalidateQueries({ queryKey: ["support-requests", tenantId] });
  };
  const toggle = useMutation({ mutationFn: (v: boolean) => api.setSupportSwitch(tenantId, v), onSuccess: refresh });
  const decide = useMutation({
    mutationFn: (v: { id: string; d: "approve" | "deny" | "revoke" }) => api.decideSupportRequest(tenantId, v.id, v.d),
    onSettled: refresh,
  });
  if (on.isPending || list.isPending) return <Loading label="Loading support access…" />;
  if (on.isError) return <Alert>{message(on.error, "Could not load support access.")}</Alert>;
  const enabled = on.data.enabled;
  return (
    <Card title="Support access">
      <h2>Support access</h2>
      <p>
        Off by default. When on, platform support staff may ask to look at this organisation. Each request needs an
        owner's approval, lasts a short time, is read-only, and can be revoked at once.
      </p>
      <label>
        <input type="checkbox" checked={enabled} disabled={toggle.isPending} onChange={(e) => toggle.mutate(e.target.checked)} /> Allow
        support requests
      </label>
      {toggle.isError && <Alert>{message(toggle.error, "Only an owner can change this.")}</Alert>}
      {list.data && list.data.length > 0 && (
        <ul aria-label="Support requests">
          {list.data.map((r) => (
            <li key={r.id}>
              {r.requester_email ?? r.requested_by}: “{r.reason}” · {r.minutes} min · <Badge>{r.status}</Badge>
              {r.expires_at && r.status === "approved" ? ` until ${when(r.expires_at)}` : ""}{" "}
              {r.status === "pending" && (
                <>
                  <Button type="button" onClick={() => decide.mutate({ id: r.id, d: "approve" })} aria-label={`Approve request from ${r.requester_email ?? r.requested_by}`}>
                    Approve
                  </Button>{" "}
                  <Button type="button" onClick={() => decide.mutate({ id: r.id, d: "deny" })} aria-label={`Deny request from ${r.requester_email ?? r.requested_by}`}>
                    Deny
                  </Button>
                </>
              )}
              {r.status === "approved" && (
                <Button type="button" onClick={() => decide.mutate({ id: r.id, d: "revoke" })} aria-label={`Revoke access for ${r.requester_email ?? r.requested_by}`}>
                  Revoke now
                </Button>
              )}
            </li>
          ))}
        </ul>
      )}
      {decide.isError && <Alert>{message(decide.error, "Only an owner can decide requests.")}</Alert>}
    </Card>
  );
}

function DomainsCard({ tenantId }: { tenantId: string }) {
  const api = useApi();
  const qc = useQueryClient();
  const key = ["domains", tenantId];
  const list = useQuery({ queryKey: key, queryFn: () => api.listDomains(tenantId) });
  const [domain, setDomain] = useState("");
  const refresh = () => qc.invalidateQueries({ queryKey: key });
  const add = useMutation({
    mutationFn: (d: string) => api.addDomain(tenantId, d),
    onSuccess: async () => {
      setDomain("");
      await refresh();
    },
  });
  const verify = useMutation({ mutationFn: (d: string) => api.verifyDomain(tenantId, d), onSettled: refresh });
  const remove = useMutation({ mutationFn: (d: string) => api.removeDomain(tenantId, d), onSettled: refresh });
  if (list.isPending) return <Loading label="Loading domains…" />;
  if (list.isError) return <Alert>{message(list.error, "Only an owner can manage domains.")}</Alert>;
  return (
    <Card title="Verified domains">
      <h2>Verified domains</h2>
      <p>Single sign-on can add people by email domain only for domains you have proved you control.</p>
      <form
        className="form"
        aria-label="Claim a domain"
        onSubmit={(e: FormEvent) => {
          e.preventDefault();
          if (domain.trim()) add.mutate(domain.trim());
        }}
      >
        <TextField label="Domain" value={domain} onChange={(e) => setDomain(e.target.value)} />
        <Button type="submit" disabled={add.isPending || !domain.trim()}>Claim domain</Button>
        {add.isError && <Alert>{message(add.error, "Could not claim the domain.")}</Alert>}
      </form>
      <ul aria-label="Domains">
        {list.data.map((d) => (
          <li key={d.domain}>
            <strong>{d.domain}</strong> {d.verified_at ? <Badge tone="success">Verified</Badge> : <Badge>Not verified</Badge>}
            {!d.verified_at && (
              <>
                <p className="meta">
                  Add a TXT record named <code>{d.txt_name}</code> with the value <code>{d.txt_value}</code>, then verify.
                </p>
                <Button type="button" onClick={() => verify.mutate(d.domain)} aria-label={`Verify ${d.domain}`}>
                  Verify
                </Button>{" "}
              </>
            )}
            <Button type="button" onClick={() => remove.mutate(d.domain)} aria-label={`Remove ${d.domain}`}>
              Remove
            </Button>
          </li>
        ))}
      </ul>
      {verify.isError && <Alert>{message(verify.error, "Could not verify the domain.")}</Alert>}
    </Card>
  );
}

/** Workspace owners (AM-3.4): people who manage the member lists and team grants of one workspace's projects, and nothing else. */
function WorkspaceOwnersCard({ tenantId }: { tenantId: string }) {
  const api = useApi();
  const qc = useQueryClient();
  const spaces = useQuery({ queryKey: ["workspaces", tenantId], queryFn: () => api.listWorkspaces(tenantId) });
  const people = useQuery({ queryKey: ["members", tenantId], queryFn: () => api.listTenantMembers(tenantId) });
  const [ws, setWs] = useState("");
  const [user, setUser] = useState("");
  const current = ws || spaces.data?.[0]?.id || "";
  const key = ["workspace-owners", tenantId, current];
  const owners = useQuery({ queryKey: key, queryFn: () => api.listWorkspaceOwners(tenantId, current), enabled: !!current });
  const refresh = () => qc.invalidateQueries({ queryKey: key });
  const add = useMutation({
    mutationFn: () => api.addWorkspaceOwner(tenantId, current, user),
    onSuccess: async () => {
      setUser("");
      await refresh();
    },
  });
  const remove = useMutation({ mutationFn: (u: string) => api.removeWorkspaceOwner(tenantId, current, u), onSettled: refresh });
  const eligible = (people.data?.members ?? []).filter((m) => !m.is_guest && m.role !== "read_only" && m.role !== "auditor");
  return (
    <Card title="Workspace owners">
      <h2>Workspace owners</h2>
      <p>
        A workspace owner manages who can use the projects in one workspace, including restricted ones, and can see them.
        They get no other power: no organisation changes, no other workspaces.
      </p>
      {spaces.isPending ? (
        <Loading label="Loading workspaces…" />
      ) : (spaces.data ?? []).length === 0 ? (
        <EmptyState>No workspaces yet.</EmptyState>
      ) : (
        <>
          <label>
            Workspace
            <select value={current} onChange={(e) => setWs(e.target.value)}>
              {(spaces.data ?? []).map((w) => (
                <option key={w.id} value={w.id}>{w.name}</option>
              ))}
            </select>
          </label>
          {(owners.data ?? []).length === 0 ? (
            <p>No owners named. Organisation admins manage this workspace.</p>
          ) : (
            <ul aria-label="Workspace owners">
              {(owners.data ?? []).map((o) => (
                <li key={o.user_id}>
                  {o.email ?? o.display_name ?? o.user_id}{" "}
                  <Button type="button" onClick={() => remove.mutate(o.user_id)} disabled={remove.isPending}>
                    Remove owner {o.email ?? o.user_id}
                  </Button>
                </li>
              ))}
            </ul>
          )}
          <form
            className="form"
            aria-label="Name a workspace owner"
            onSubmit={(e: FormEvent) => {
              e.preventDefault();
              if (user) add.mutate();
            }}
          >
            <label>
              Person
              <select value={user} onChange={(e) => setUser(e.target.value)}>
                <option value="">Choose…</option>
                {eligible.map((m) => (
                  <option key={m.user_id} value={m.user_id}>{m.email ?? m.display_name ?? m.user_id}</option>
                ))}
              </select>
            </label>
            <Button type="submit" disabled={!user || add.isPending}>Make owner</Button>
            {add.isError && <Alert>{message(add.error, "Could not name the owner.")}</Alert>}
          </form>
        </>
      )}
    </Card>
  );
}

/** With two or more owners, making another owner needs a second owner to confirm (S2). Owners only. */
function OwnerRequestsCard({ tenantId }: { tenantId: string }) {
  const api = useApi();
  const qc = useQueryClient();
  const key = ["owner-requests", tenantId];
  const list = useQuery({ queryKey: key, queryFn: () => api.listOwnerRequests(tenantId), retry: false });
  const refresh = async () => {
    await qc.invalidateQueries({ queryKey: key });
    await qc.invalidateQueries({ queryKey: ["members", tenantId] });
  };
  const confirm = useMutation({ mutationFn: (u: string) => api.confirmOwnerRequest(tenantId, u), onSettled: refresh });
  const cancel = useMutation({ mutationFn: (u: string) => api.cancelOwnerRequest(tenantId, u), onSettled: refresh });
  if (list.isError || list.isPending || (list.data ?? []).length === 0) return null;
  return (
    <Card title="Owner requests">
      <h2>Owner requests</h2>
      <p>These people were proposed as owners. A different owner from the one who proposed them has to confirm. Requests lapse after 7 days.</p>
      <ul aria-label="Owner requests">
        {(list.data ?? []).map((r) => (
          <li key={r.user_id}>
            {r.email ?? r.user_id}, proposed by {r.proposed_by_email ?? "an owner"}{" "}
            <Button type="button" onClick={() => confirm.mutate(r.user_id)} disabled={confirm.isPending}>
              Confirm {r.email ?? r.user_id} as owner
            </Button>{" "}
            <Button type="button" onClick={() => cancel.mutate(r.user_id)} disabled={cancel.isPending}>
              Cancel request for {r.email ?? r.user_id}
            </Button>
          </li>
        ))}
      </ul>
      {confirm.isError && <Alert>{message(confirm.error, "Could not confirm.")}</Alert>}
    </Card>
  );
}
