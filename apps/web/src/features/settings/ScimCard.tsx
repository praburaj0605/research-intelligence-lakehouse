import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useState, type FormEvent } from "react";
import { ApiError } from "../../api/client";
import { useApi } from "../../api/context";
import { useTenant } from "../../app/tenant-context";
import { Alert, Button, Card, Loading, TextField } from "../../design-system/components";

const message = (e: unknown, fallback: string) => (e instanceof ApiError ? e.message : fallback);
const when = (iso: string | null) => (iso ? new Date(iso).toLocaleString(undefined, { dateStyle: "medium", timeStyle: "short" }) : "never");

/** EN-5.4: tokens an identity provider uses to add and remove people automatically. */
export function ScimCard() {
  const api = useApi();
  const qc = useQueryClient();
  const { tenantId } = useTenant();
  const key = ["scim-tokens", tenantId];
  const tokens = useQuery({ queryKey: key, queryFn: () => api.listScimTokens(tenantId) });
  const [name, setName] = useState("");
  const [secret, setSecret] = useState<string | null>(null);
  const [confirming, setConfirming] = useState<string | null>(null);
  const create = useMutation({
    mutationFn: () => api.createScimToken(tenantId, name),
    onSuccess: async (t) => {
      setSecret(t.secret);
      setName("");
      await qc.invalidateQueries({ queryKey: key });
    },
  });
  const revoke = useMutation({
    mutationFn: (id: string) => api.deleteScimToken(tenantId, id),
    onSuccess: async () => {
      setConfirming(null);
      await qc.invalidateQueries({ queryKey: key });
    },
  });
  const base = `${window.location.origin}/api/scim/v2`;
  return (
    <Card title="Automatic provisioning (SCIM)">
      <p className="field-hint">
        Let your identity provider (Entra ID, Okta, …) add people and remove them when they leave: removal ends their access at once. Roles still come from
        the sign-on group mapping below.
      </p>
      <p>
        SCIM address: <code>{base}</code>
      </p>
      {tokens.isPending ? (
        <Loading label="Loading tokens…" />
      ) : tokens.isError ? (
        <Alert>{message(tokens.error, "Could not load provisioning tokens.")}</Alert>
      ) : tokens.data.length === 0 ? (
        <p className="meta">No provisioning tokens.</p>
      ) : (
        <ul className="card-list" aria-label="Provisioning tokens">
          {tokens.data.map((t) => (
            <li key={t.id} className="brand-row">
              <span>
                <strong>{t.name}</strong> <span className="meta">last used {when(t.last_used_at)}</span>
              </span>
              {confirming === t.id ? (
                <>
                  <Button variant="primary" onClick={() => revoke.mutate(t.id)} disabled={revoke.isPending}>
                    Confirm: revoke {t.name}
                  </Button>
                  <Button onClick={() => setConfirming(null)}>Keep</Button>
                </>
              ) : (
                <Button onClick={() => setConfirming(t.id)}>Revoke {t.name}</Button>
              )}
            </li>
          ))}
        </ul>
      )}
      {secret && (
        <Alert kind="info">
          Copy this token into your identity provider now; it is not shown again: <code>{secret}</code>
        </Alert>
      )}
      <form className="form" aria-label="New provisioning token" onSubmit={(e: FormEvent) => (e.preventDefault(), create.mutate())}>
        <TextField label="Token name" value={name} onChange={(e) => setName(e.target.value)} required maxLength={80} hint="For example the identity provider's name." />
        <div>
          <Button type="submit" variant="primary" disabled={create.isPending}>
            Create token
          </Button>
        </div>
        {create.isError && <Alert>{message(create.error, "Could not create the token.")}</Alert>}
      </form>
    </Card>
  );
}
