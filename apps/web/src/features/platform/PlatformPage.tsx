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
      {!role ? <Alert>This area is for platform staff.</Alert> : <Organisations canAct={canAct} />}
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
