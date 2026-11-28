import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useState, type FormEvent } from "react";
import { ApiError } from "../../api/client";
import { useApi } from "../../api/context";
import type {
  ConnectionInput,
  ConnectionKind,
  DataConnection,
  TlsMode,
} from "../../api/schemas";
import { useTenant } from "../../app/tenant-context";
import {
  Alert,
  Badge,
  Button,
  Card,
  Loading,
  SelectField,
  TextField,
} from "../../design-system/components";
import {
  AGENT_KINDS,
  DEFAULT_PORT,
  FIELDS,
  KIND_LABEL,
  TLS_LABEL,
  isCatalog,
  isFiles,
} from "./labels";

const message = (e: unknown, fallback: string) =>
  e instanceof ApiError ? e.message : fallback;
const EMPTY: ConnectionInput = {
  name: "",
  kind: "postgres",
  host: "",
  port: 5432,
  database_name: "",
  username: "",
  path: "",
  oauth_scope: "",
  warehouse: "",
  role_name: "",
  password: "",
  tls: "verify_full",
  agent_id: null,
};
const when = (iso: string | null) =>
  iso
    ? new Date(iso).toLocaleString(undefined, {
        dateStyle: "medium",
        timeStyle: "short",
      })
    : "not yet";

/** Organisation admins: read-only routes to databases that projects can import from (EN-1.1, TD-051). */
export function ConnectionsCard() {
  const api = useApi();
  const qc = useQueryClient();
  const { tenantId } = useTenant();
  const key = ["connections", tenantId];
  const list = useQuery({
    queryKey: key,
    queryFn: () => api.listConnections(tenantId),
  });
  // EN-1.4: databases behind the firewall are read by an on-premises agent.
  const agents = useQuery({
    queryKey: ["agents", tenantId],
    queryFn: () => api.listAgents(tenantId),
  });
  const agentName = (id: string) =>
    agents.data?.find((a) => a.id === id)?.name ?? "an agent";
  const [form, setForm] = useState<ConnectionInput>(EMPTY);
  const [editing, setEditing] = useState<string | null>(null);
  const [confirming, setConfirming] = useState<string | null>(null);
  const [tests, setTests] = useState<Record<string, string>>({});
  const reload = () => qc.invalidateQueries({ queryKey: key });
  const save = useMutation({
    mutationFn: (c: ConnectionInput) =>
      editing
        ? api.updateConnection(tenantId, editing, c)
        : api.createConnection(tenantId, c),
    onSuccess: async () => {
      setForm(EMPTY);
      setEditing(null);
      await reload();
    },
  });
  const test = useMutation({
    mutationFn: (id: string) => api.testConnection(tenantId, id),
    onSuccess: async (r, id) => {
      setTests((t) => ({
        ...t,
        [id]: r.ok
          ? `Connected. ${r.tables} tables or views can be read.`
          : `Could not connect: ${r.error}`,
      }));
      await reload();
    },
  });
  const remove = useMutation({
    mutationFn: (id: string) => api.deleteConnection(tenantId, id),
    onSuccess: async () => {
      setConfirming(null);
      await reload();
    },
  });
  const set = (patch: Partial<ConnectionInput>) =>
    setForm((f) => ({ ...f, ...patch }));
  function edit(c: DataConnection) {
    setEditing(c.id);
    setForm({
      name: c.name,
      kind: c.kind,
      host: c.host,
      port: c.port,
      database_name: c.database_name,
      username: c.username,
      path: c.path,
      oauth_scope: c.oauth_scope,
      warehouse: c.warehouse,
      role_name: c.role_name,
      password: "",
      tls: c.tls,
      agent_id: c.agent_id,
    });
  }
  const catalog = isCatalog(form.kind);
  const f = FIELDS[form.kind];
  const viaAgent = Boolean(form.agent_id);
  const needsAgent = form.kind === "oracle" && !viaAgent;
  function onSubmit(e: FormEvent) {
    e.preventDefault();
    if (viaAgent) {
      // Everything but the name and type is in the agent's configuration.
      const blank = {
        host: "",
        database_name: "",
        username: "",
        path: "",
        oauth_scope: "",
        warehouse: "",
        role_name: "",
        tls: "verify_full" as const,
      };
      save.mutate({ ...form, ...blank, password: undefined });
      return;
    }
    const fixed = f.fixedHost
      ? {
          host: f.fixedHost(form.username),
          port: 443,
          tls: "verify_full" as const,
        }
      : f.tlsOnly
        ? { tls: "verify_full" as const }
        : {};
    const extra = f.warehouse
      ? f.role
        ? {}
        : { role_name: "" }
      : { warehouse: "", role_name: "" };
    save.mutate({
      ...form,
      ...fixed,
      ...extra,
      password: form.password || undefined,
    });
  }

  return (
    <Card title="Database connections">
      <h2>Database connections</h2>
      <p className="field-hint">
        Projects can import tables from these databases and Iceberg catalogs.
        Use an account that can only read. Passwords and secrets are encrypted
        and never shown again. Databases behind your firewall are read through
        an on-premises agent, which keeps their passwords.
      </p>
      {list.isPending ? (
        <Loading label="Loading connections…" />
      ) : list.isError ? (
        <Alert>{message(list.error, "Could not load connections.")}</Alert>
      ) : list.data.length === 0 ? (
        <p className="meta">No connections yet.</p>
      ) : (
        <ul className="card-list">
          {list.data.map((c) => (
            <li key={c.id} className="stack">
              <div>
                <strong>{c.name}</strong> <Badge>{KIND_LABEL[c.kind]}</Badge>{" "}
                {c.last_tested_at &&
                  (c.last_test_error ? (
                    <Badge tone="danger">Last test failed</Badge>
                  ) : (
                    <Badge tone="success">Last test passed</Badge>
                  ))}
              </div>
              <div className="meta">
                {c.agent_id
                  ? `Through ${agentName(c.agent_id)} · tables reported ${when(c.agent_tables_at)}`
                  : isCatalog(c.kind)
                    ? `${c.host}:${c.port}${c.path} · warehouse ${c.database_name}`
                    : isFiles(c.kind)
                      ? `${c.host} · ${c.database_name}${c.path}`
                      : FIELDS[c.kind].warehouse || c.kind === "bigquery"
                        ? `${c.host} · ${c.database_name}`
                        : `${c.username}@${c.host}:${c.port}/${c.database_name} · ${TLS_LABEL[c.tls]}`}
              </div>
              {tests[c.id] && <p role="status">{tests[c.id]}</p>}
              <div className="brand-row">
                <Button
                  onClick={() => test.mutate(c.id)}
                  disabled={test.isPending}
                >
                  Test {c.name}
                </Button>
                <Button onClick={() => edit(c)}>Edit {c.name}</Button>
                {confirming === c.id ? (
                  <>
                    <Button
                      variant="primary"
                      onClick={() => remove.mutate(c.id)}
                      disabled={remove.isPending}
                    >
                      Confirm: remove {c.name} and stop its imports
                    </Button>
                    <Button onClick={() => setConfirming(null)}>Keep</Button>
                  </>
                ) : (
                  <Button onClick={() => setConfirming(c.id)}>
                    Remove {c.name}
                  </Button>
                )}
              </div>
            </li>
          ))}
        </ul>
      )}
      {(test.isError || remove.isError) && (
        <Alert>
          {message(test.error ?? remove.error, "That did not work. Try again.")}
        </Alert>
      )}

      <form
        className="form"
        onSubmit={onSubmit}
        aria-label={editing ? "Edit connection" : "Add a connection"}
      >
        <h3>{editing ? "Edit connection" : "Add a connection"}</h3>
        <TextField
          label="Name"
          value={form.name}
          onChange={(e) => set({ name: e.target.value })}
          required
          maxLength={120}
        />
        <SelectField
          label="Source type"
          value={form.kind}
          onChange={(e) => {
            const kind = e.target.value as ConnectionKind;
            const agent_id = !AGENT_KINDS.includes(kind)
              ? null
              : kind === "oracle" && !form.agent_id
                ? (agents.data?.[0]?.id ?? null)
                : form.agent_id;
            set({
              kind,
              agent_id,
              port: DEFAULT_PORT[kind],
              ...(FIELDS[kind].path ? {} : { path: "" }),
              ...(isCatalog(kind) ? {} : { oauth_scope: "" }),
            });
          }}
        >
          {(Object.keys(KIND_LABEL) as ConnectionKind[]).map((k) => (
            <option key={k} value={k}>
              {KIND_LABEL[k]}
            </option>
          ))}
        </SelectField>
        {AGENT_KINDS.includes(form.kind) && (agents.data?.length ?? 0) > 0 && (
          <SelectField
            label="Where the database is"
            value={form.agent_id ?? ""}
            onChange={(e) => set({ agent_id: e.target.value || null })}
          >
            {form.kind !== "oracle" && (
              <option value="">Reachable from this platform</option>
            )}
            {agents.data?.map((a) => (
              <option key={a.id} value={a.id}>
                Inside our network, through {a.name}
              </option>
            ))}
          </SelectField>
        )}
        {needsAgent && (
          <Alert kind="info">
            Oracle Database is read through an on-premises agent. Create one
            under On-premises agents, then choose it here.
          </Alert>
        )}
        {viaAgent && (
          <p className="field-hint">
            The host, database, user and password go in the agent's
            configuration, in a source named exactly like this connection
            {form.name ? `: “${form.name}”` : ""}.
          </p>
        )}
        {!viaAgent && (
          <>
            {f.host && (
              <>
                <TextField
                  label={f.host}
                  value={form.host}
                  onChange={(e) => set({ host: e.target.value.trim() })}
                  required
                  hint="A host name or address, e.g. db.your-university.edu"
                />
                <TextField
                  label="Port"
                  type="number"
                  min={1}
                  max={65535}
                  value={String(form.port)}
                  onChange={(e) => set({ port: Number(e.target.value) })}
                  required
                />
              </>
            )}
            {f.path && (
              <TextField
                label={f.path}
                value={form.path}
                onChange={(e) => set({ path: e.target.value.trim() })}
                hint={
                  catalog
                    ? "The catalog's path after the host, e.g. /api/catalog (Polaris, Snowflake Open Catalog) or /api/2.1/unity-catalog/iceberg-rest (Unity Catalog)."
                    : "Optional, e.g. /datasets. Each folder below it with Parquet files or a Delta log is a table."
                }
              />
            )}
            <TextField
              label={f.database}
              value={form.database_name}
              onChange={(e) => set({ database_name: e.target.value })}
              required
            />
            {f.username && (
              <TextField
                label={f.username}
                value={form.username}
                onChange={(e) => set({ username: e.target.value })}
                required={!f.usernameOptional}
                autoComplete="off"
                hint={
                  catalog || form.kind === "databricks"
                    ? "For OAuth2 client credentials. Leave blank if the secret below is an access token."
                    : undefined
                }
              />
            )}
            {f.warehouse && (
              <>
                <TextField
                  label={f.warehouse.label}
                  value={form.warehouse ?? ""}
                  onChange={(e) => set({ warehouse: e.target.value })}
                  required
                  hint={f.warehouse.hint}
                />
                {f.role && (
                  <TextField
                    label="Role"
                    value={form.role_name ?? ""}
                    onChange={(e) => set({ role_name: e.target.value })}
                    hint="Optional: a role that can only read. Blank uses the user's default role."
                  />
                )}
              </>
            )}
            {catalog && (
              <TextField
                label="OAuth scope"
                value={form.oauth_scope}
                onChange={(e) => set({ oauth_scope: e.target.value })}
                maxLength={200}
                hint="Only if the catalog needs one, e.g. PRINCIPAL_ROLE:ALL for Polaris."
              />
            )}
            <TextField
              label={f.password}
              type="password"
              value={form.password ?? ""}
              onChange={(e) => set({ password: e.target.value })}
              required={!editing}
              autoComplete="new-password"
              hint={
                editing ? "Leave blank to keep the current one." : undefined
              }
            />
            {!f.fixedHost && !f.tlsOnly && (
              <SelectField
                label="Encryption"
                value={form.tls}
                onChange={(e) => set({ tls: e.target.value as TlsMode })}
              >
                {(Object.keys(TLS_LABEL) as TlsMode[]).map((t) => (
                  <option key={t} value={t}>
                    {TLS_LABEL[t]}
                  </option>
                ))}
              </SelectField>
            )}
          </>
        )}
        <div className="brand-row">
          <Button
            type="submit"
            variant="primary"
            disabled={save.isPending || needsAgent}
          >
            {editing ? "Save connection" : "Add connection"}
          </Button>
          {editing && (
            <Button
              onClick={() => {
                setEditing(null);
                setForm(EMPTY);
              }}
            >
              Cancel editing
            </Button>
          )}
        </div>
        {save.isError && (
          <Alert>{message(save.error, "Could not save the connection.")}</Alert>
        )}
      </form>
    </Card>
  );
}
