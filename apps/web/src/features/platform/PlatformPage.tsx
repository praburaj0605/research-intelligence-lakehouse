import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useState, type FormEvent } from "react";
import { ApiError } from "../../api/client";
import { useApi } from "../../api/context";
import type { PlatformTenant } from "../../api/schemas";
import { Alert, Badge, Button, Card, EmptyState, Loading, PageHeader, SelectField, TextField } from "../../design-system/components";

const message = (e: unknown, fallback: string) => (e instanceof ApiError ? e.message : fallback);
const PLANS = ["standard", "research", "enterprise"];

/** Platform console (AM-1): organisations, provisioning and lifecycle. Platform staff only. */
export function PlatformPage() {
  const api = useApi();
  const me = useQuery({ queryKey: ["platform-me"], queryFn: () => api.platformMe() });
  if (me.isPending) return <Loading label="Checking platform access…" />;
  const role = me.data?.role;
  const canAct = role === "platform_owner" || role === "platform_operator";
  return (
    <div className="stack">
      <PageHeader title="Platform" description="Organisations on this deployment: provision, suspend, schedule deletion." />
      {!role ? (
        <Alert>This area is for platform staff.</Alert>
      ) : (
        <>
          <Organisations canAct={canAct} />
          <UsageCard />
          {(role === "platform_owner" || role === "platform_auditor") && <PlatformAuditCard />}
          <RulesCard canAct={canAct} />
          {role !== "platform_auditor" && <SupportRequestsCard />}
        </>
      )}
    </div>
  );
}

function Organisations({ canAct }: { canAct: boolean }) {
  const api = useApi();
  const qc = useQueryClient();
  const key = ["platform-tenants"];
  const list = useQuery({ queryKey: key, queryFn: () => api.platformTenants() });
  const [name, setName] = useState("");
  const [plan, setPlan] = useState("standard");
  const [email, setEmail] = useState("");
  const create = useMutation({
    mutationFn: () => api.platformCreateTenant(name.trim(), plan, email.trim()),
    onSuccess: async () => {
      setName("");
      setEmail("");
      await qc.invalidateQueries({ queryKey: key });
    },
  });
  function onCreate(e: FormEvent) {
    e.preventDefault();
    if (name.trim() && email.trim()) create.mutate();
  }
  if (list.isPending) return <Loading label="Loading organisations…" />;
  if (list.isError) return <Alert>{message(list.error, "Could not load organisations.")}</Alert>;
  return (
    <>
      {canAct && (
        <Card title="Provision an organisation">
          <form className="form" onSubmit={onCreate} aria-label="Provision an organisation">
            <TextField label="Organisation name" value={name} onChange={(e) => setName(e.target.value)} />
            <TextField label="First admin's email" type="email" value={email} onChange={(e) => setEmail(e.target.value)} />
            <SelectField label="Plan" value={plan} onChange={(e) => setPlan(e.target.value)}>
              {PLANS.map((p) => (
                <option key={p} value={p}>{p}</option>
              ))}
            </SelectField>
            <Button type="submit" disabled={create.isPending}>Provision</Button>
            {create.isError && <Alert>{message(create.error, "Could not provision the organisation.")}</Alert>}
          </form>
        </Card>
      )}
      {list.data.length === 0 ? (
        <EmptyState>No organisations yet.</EmptyState>
      ) : (
        <table>
          <caption>Organisations</caption>
          <thead>
            <tr><th>Name</th><th>Plan</th><th>Status</th><th>Members</th><th>Actions</th></tr>
          </thead>
          <tbody>
            {list.data.map((t) => (
              <Row key={t.id} t={t} canAct={canAct} onChanged={() => qc.invalidateQueries({ queryKey: key })} />
            ))}
          </tbody>
        </table>
      )}
    </>
  );
}

const TRANSITIONS: Record<PlatformTenant["status"], { to: string; label: string; reason: boolean }[]> = {
  active: [
    { to: "suspended", label: "Suspend", reason: true },
    { to: "pending_deletion", label: "Schedule deletion", reason: true },
  ],
  suspended: [
    { to: "active", label: "Reactivate", reason: false },
    { to: "pending_deletion", label: "Schedule deletion", reason: true },
  ],
  pending_deletion: [{ to: "active", label: "Cancel deletion", reason: false }],
  erased: [],
};

function Row({ t, canAct, onChanged }: { t: PlatformTenant; canAct: boolean; onChanged: () => void }) {
  const api = useApi();
  const [reason, setReason] = useState("");
  const [err, setErr] = useState<string | null>(null);
  const change = useMutation({
    mutationFn: (v: { to: string; reason: string | null }) => api.platformSetStatus(t.id, v.to, v.reason),
    onSuccess: () => {
      setReason("");
      setErr(null);
      onChanged();
    },
    onError: (e) => setErr(message(e, "Could not change the status.")),
  });
  return (
    <tr>
      <td>{t.name}</td>
      <td>{t.plan}</td>
      <td>
        <Badge tone={t.status === "active" ? "success" : "danger"}>{t.status.replace("_", " ")}</Badge>
        {t.deletion_scheduled_at && <> erased {new Date(t.deletion_scheduled_at).toLocaleDateString()}</>}
        {t.deletion_requested_at && t.status !== "pending_deletion" && <> (owner requested deletion)</>}
      </td>
      <td>{t.members}</td>
      <td>
        {canAct && TRANSITIONS[t.status].length > 0 && (
          <>
            <TextField label={`Reason for ${t.name}`} value={reason} onChange={(e) => setReason(e.target.value)} />
            {TRANSITIONS[t.status].map((x) => (
              <Button
                key={x.to}
                type="button"
                aria-label={`${x.label} ${t.name}`}
                onClick={() => change.mutate({ to: x.to, reason: x.reason ? reason.trim() || null : null })}
              >
                {x.label}
              </Button>
            ))}
            {err && <Alert>{err}</Alert>}
          </>
        )}
      </td>
    </tr>
  );
}

/** Platform-wide rules (AM-4.4): they apply to every organisation and cannot be loosened by one. */
function RulesCard({ canAct }: { canAct: boolean }) {
  const api = useApi();
  const qc = useQueryClient();
  const rules = useQuery({ queryKey: ["platform-policy"], queryFn: () => api.platformPolicy() });
  const [days, setDays] = useState("");
  const set = useMutation({
    mutationFn: (v: { key: "export" | "ai" | "mfa" | "retention"; value: boolean | null; days: number | null }) =>
      api.setPlatformPolicy(v.key, v.value, v.days),
    onSuccess: () => qc.invalidateQueries({ queryKey: ["platform-policy"] }),
  });
  if (rules.isPending) return <Loading label="Loading rules…" />;
  if (rules.isError) return <Alert>{message(rules.error, "Could not load rules.")}</Alert>;
  const r = rules.data;
  const toggle = (key: "export" | "ai" | "mfa", label: string, ruleOn: boolean) => (
    <li key={key}>
      <label>
        <input
          type="checkbox"
          checked={r[key] === ruleOn}
          disabled={!canAct || set.isPending}
          onChange={(e) => set.mutate({ key, value: e.target.checked ? ruleOn : null, days: null })}
        />{" "}
        {label}
      </label>
    </li>
  );
  return (
    <Card title="Platform rules">
      <h2>Platform rules</h2>
      <p>These apply to every organisation. An organisation can be stricter but never looser.</p>
      <ul>
        {toggle("export", "Turn downloads off everywhere", false)}
        {toggle("ai", "Turn the AI copilot off everywhere", false)}
        {toggle("mfa", "Require multi-factor sign-in everywhere", true)}
      </ul>
      <form
        className="form"
        aria-label="Retention cap"
        onSubmit={(e: FormEvent) => {
          e.preventDefault();
          const n = Number(days);
          if (Number.isInteger(n) && n >= 1) set.mutate({ key: "retention", value: null, days: n });
        }}
      >
        <TextField label="Longest archive retention (days)" type="number" min={1} value={days} onChange={(e) => setDays(e.target.value)} disabled={!canAct} />
        <p className="field-hint">{r.retention_max_days ? `Now ${r.retention_max_days} days.` : "No cap."}</p>
        {canAct && (
          <>
            <Button type="submit" disabled={!days || set.isPending}>Set cap</Button>{" "}
            {r.retention_max_days ? (
              <Button type="button" onClick={() => set.mutate({ key: "retention", value: null, days: null })}>Remove cap</Button>
            ) : null}
          </>
        )}
      </form>
      {set.isError && <Alert>{message(set.error, "Could not change the rule.")}</Alert>}
    </Card>
  );
}

/** Ask an organisation for time-boxed, read-only support access (AM-5.1). They must have switched it on and approve it. */
function SupportRequestsCard() {
  const api = useApi();
  const qc = useQueryClient();
  const orgs = useQuery({ queryKey: ["platform-tenants"], queryFn: () => api.platformTenants() });
  const mine = useQuery({ queryKey: ["platform-support"], queryFn: () => api.platformSupportRequests() });
  const [org, setOrg] = useState("");
  const [reason, setReason] = useState("");
  const [minutes, setMinutes] = useState("30");
  const ask = useMutation({
    mutationFn: () => api.platformRequestSupport(org, reason.trim(), Number(minutes)),
    onSuccess: async () => {
      setReason("");
      await qc.invalidateQueries({ queryKey: ["platform-support"] });
    },
  });
  return (
    <Card title="Support access">
      <h2>Support access</h2>
      <p>Ask an organisation for read-only access. It works only if they allow support access, and an owner approves each request.</p>
      <form
        className="form"
        aria-label="Request support access"
        onSubmit={(e: FormEvent) => {
          e.preventDefault();
          if (org && reason.trim()) ask.mutate();
        }}
      >
        <SelectField label="Organisation" value={org} onChange={(e) => setOrg(e.target.value)}>
          <option value="">Choose…</option>
          {(orgs.data ?? []).map((o) => (
            <option key={o.id} value={o.id}>{o.name}</option>
          ))}
        </SelectField>
        <TextField label="Reason" value={reason} onChange={(e) => setReason(e.target.value)} />
        <TextField label="Minutes (15 to 240)" type="number" min={15} max={240} value={minutes} onChange={(e) => setMinutes(e.target.value)} />
        <Button type="submit" disabled={ask.isPending || !org || !reason.trim()}>Request access</Button>
        {ask.isError && <Alert>{message(ask.error, "Could not send the request.")}</Alert>}
      </form>
      {(mine.data ?? []).length > 0 && (
        <ul aria-label="My requests">
          {(mine.data ?? []).map((r) => (
            <li key={r.id}>
              {r.tenant_name}: {r.reason} · {r.minutes} min · <Badge>{r.status}</Badge>
            </li>
          ))}
        </ul>
      )}
    </Card>
  );
}

const when = (iso: string) => new Date(iso).toLocaleString();

/** How much each organisation has used the platform (counts only; no research data). */
function UsageCard() {
  const api = useApi();
  const orgs = useQuery({ queryKey: ["platform-tenants"], queryFn: () => api.platformTenants() });
  const usage = useQuery({ queryKey: ["platform-usage"], queryFn: () => api.platformUsage() });
  const name = new Map((orgs.data ?? []).map((o) => [o.id, o.name]));
  const rows = [...(usage.data ?? [])].sort((a, b) => b.queries_7d - a.queries_7d);
  return (
    <Card title="Usage">
      <h2>Usage</h2>
      <p>Query counts per organisation. Day boundaries are UTC.</p>
      {usage.isPending ? (
        <Loading label="Loading usage…" />
      ) : usage.isError ? (
        <Alert>{message(usage.error, "Could not load usage.")}</Alert>
      ) : rows.length === 0 ? (
        <EmptyState>No organisations yet.</EmptyState>
      ) : (
        <table aria-label="Usage by organisation">
          <thead>
            <tr><th>Organisation</th><th>Queries today</th><th>Queries, 7 days</th><th>Active people, 7 days</th><th>Last query</th></tr>
          </thead>
          <tbody>
            {rows.map((r) => (
              <tr key={r.tenant_id}>
                <td>{name.get(r.tenant_id) ?? r.tenant_id}</td>
                <td>{r.queries_today}</td>
                <td>{r.queries_7d}</td>
                <td>{r.active_users_7d}</td>
                <td>{r.last_query_at ? when(r.last_query_at) : "Never"}</td>
              </tr>
            ))}
          </tbody>
        </table>
      )}
    </Card>
  );
}

/** Platform staff actions (provisioning, status, role and rule changes). Owners and auditors only. */
function PlatformAuditCard() {
  const api = useApi();
  const orgs = useQuery({ queryKey: ["platform-tenants"], queryFn: () => api.platformTenants() });
  const [pages, setPages] = useState<string[]>([]);
  const before = pages.at(-1);
  const audit = useQuery({ queryKey: ["platform-audit", before ?? null], queryFn: () => api.platformAudit(before) });
  const name = new Map((orgs.data ?? []).map((o) => [o.id, o.name]));
  const rows = audit.data ?? [];
  return (
    <Card title="Platform audit log">
      <h2>Platform audit log</h2>
      {audit.isPending ? (
        <Loading label="Loading audit log…" />
      ) : audit.isError ? (
        <Alert>{message(audit.error, "Could not load the audit log.")}</Alert>
      ) : rows.length === 0 ? (
        <EmptyState>Nothing recorded yet.</EmptyState>
      ) : (
        <table aria-label="Platform audit log">
          <thead>
            <tr><th>When</th><th>Action</th><th>Organisation</th><th>Outcome</th></tr>
          </thead>
          <tbody>
            {rows.map((r) => (
              <tr key={r.id}>
                <td>{when(r.occurred_at)}</td>
                <td>{r.action}</td>
                <td>{r.tenant_id ? (name.get(r.tenant_id) ?? r.tenant_id) : "Platform"}</td>
                <td>{r.outcome}</td>
              </tr>
            ))}
          </tbody>
        </table>
      )}
      <p>
        {pages.length > 0 && <Button type="button" onClick={() => setPages((p) => p.slice(0, -1))}>Newer</Button>}
        {rows.length >= 50 && (
          <Button type="button" onClick={() => setPages((p) => [...p, rows[rows.length - 1]!.occurred_at])}>Older</Button>
        )}
      </p>
    </Card>
  );
}
