import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useState, type FormEvent } from "react";
import { ApiError } from "../../api/client";
import { useApi } from "../../api/context";
import { useTenant } from "../../app/tenant-context";
import { Alert, Button, Card, Loading, TextField } from "../../design-system/components";

const message = (e: unknown, fallback: string) => (e instanceof ApiError ? e.message : fallback);
const when = (iso: string | null) => (iso ? new Date(iso).toLocaleString(undefined, { dateStyle: "medium", timeStyle: "short" }) : "never");

/** EN-1.4: agents that read databases behind the organisation's firewall. */
export function AgentsCard() {
  const api = useApi();
  const qc = useQueryClient();
  const { tenantId } = useTenant();
  const key = ["agents", tenantId];
  const agents = useQuery({ queryKey: key, queryFn: () => api.listAgents(tenantId) });
  const [name, setName] = useState("");
  const [token, setToken] = useState<string | null>(null);
  const [confirming, setConfirming] = useState<string | null>(null);
  const create = useMutation({
    mutationFn: () => api.createAgent(tenantId, name),
    onSuccess: async (a) => {
      setToken(a.token);
      setName("");
      await qc.invalidateQueries({ queryKey: key });
    },
  });
  const remove = useMutation({
    mutationFn: (id: string) => api.deleteAgent(tenantId, id),
    onSuccess: async () => {
      setConfirming(null);
      await qc.invalidateQueries({ queryKey: key });
    },
  });
  return (
    <Card title="On-premises agents">
      <p className="field-hint">
        For databases behind your firewall. An agent runs inside your network, keeps the database passwords, and only connects out to this platform; nothing
        connects in. Name each source in its configuration exactly like its connection above.
      </p>
      <p>
        Platform address for the agent: <code>{`${window.location.origin}/api`}</code>
      </p>
      {agents.isPending ? (
        <Loading label="Loading agents…" />
      ) : agents.isError ? (
        <Alert>{message(agents.error, "Could not load agents.")}</Alert>
      ) : agents.data.length === 0 ? (
        <p className="meta">No agents.</p>
      ) : (
        <ul className="card-list" aria-label="On-premises agents">
          {agents.data.map((a) => (
            <li key={a.id} className="brand-row">
              <span>
                <strong>{a.name}</strong>{" "}
                <span className="meta">
                  last called in {when(a.last_seen_at)}
                  {a.version ? ` · version ${a.version}` : ""}
                </span>
              </span>
              {confirming === a.id ? (
                <>
                  <Button variant="primary" onClick={() => remove.mutate(a.id)} disabled={remove.isPending}>
                    Confirm: delete {a.name}
                  </Button>
                  <Button onClick={() => setConfirming(null)}>Keep</Button>
                </>
              ) : (
                <Button onClick={() => setConfirming(a.id)}>Delete {a.name}</Button>
              )}
            </li>
          ))}
        </ul>
      )}
      {remove.isError && <Alert>{message(remove.error, "Could not delete the agent.")}</Alert>}
      {token && (
        <Alert kind="info">
          Put this token in the agent's configuration now; it is not shown again: <code>{token}</code>
        </Alert>
      )}
      <form className="form" aria-label="New agent" onSubmit={(e: FormEvent) => (e.preventDefault(), create.mutate())}>
        <TextField label="Agent name" value={name} onChange={(e) => setName(e.target.value)} required maxLength={80} hint="For example where it runs: Hospital data centre." />
        <div>
          <Button type="submit" variant="primary" disabled={create.isPending}>
            Create agent
          </Button>
        </div>
        {create.isError && <Alert>{message(create.error, "Could not create the agent.")}</Alert>}
      </form>
    </Card>
  );
}
