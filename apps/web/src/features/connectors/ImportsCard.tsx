import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useState, type FormEvent } from "react";
import { ApiError } from "../../api/client";
import { useApi } from "../../api/context";
import type { DataImport } from "../../api/schemas";
import { useTenant } from "../../app/tenant-context";
import { Alert, Badge, Button, Card, EmptyState, Loading, SelectField } from "../../design-system/components";
import { SCHEDULES, scheduleLabel } from "./labels";
import { ManyTables, ReconcileButton } from "./MigrationTools";

const message = (e: unknown, fallback: string) => (e instanceof ApiError ? e.message : fallback);
const when = (iso: string | null) => (iso ? new Date(iso).toLocaleString(undefined, { dateStyle: "medium", timeStyle: "short" }) : "—");
const STATUS: Record<DataImport["last_status"], { label: string; tone: "neutral" | "success" | "danger" }> = {
  pending: { label: "Queued", tone: "neutral" },
  running: { label: "Running", tone: "neutral" },
  succeeded: { label: "Imported", tone: "success" },
  failed: { label: "Failed", tone: "danger" },
};

/** Import tables from the organisation's database connections into this project (EN-1.1, EN-1.2). */
export function ImportsCard({ projectId, readOnly }: { projectId: string; readOnly: boolean }) {
  const api = useApi();
  const qc = useQueryClient();
  const { tenantId } = useTenant();
  const key = ["imports", tenantId, projectId];
  const imports = useQuery({ queryKey: key, queryFn: () => api.listImports(tenantId, projectId), refetchInterval: 10_000 });
  const conns = useQuery({ queryKey: ["connections", tenantId], queryFn: () => api.listConnections(tenantId) });
  const [connectionId, setConnectionId] = useState("");
  const tables = useQuery({
    queryKey: ["connection-tables", tenantId, connectionId],
    queryFn: () => api.connectionTables(tenantId, connectionId),
    enabled: connectionId !== "",
    retry: false,
  });
  const [table, setTable] = useState("");
  const [mode, setMode] = useState<"full" | "incremental">("full");
  const [cursor, setCursor] = useState("");
  const [hours, setHours] = useState<string>("");
  const [confirming, setConfirming] = useState<string | null>(null);
  const reload = () => qc.invalidateQueries({ queryKey: key });
  const chosen = tables.data?.find((t) => `${t.schema}.${t.name}` === table);
  const cursorColumns = chosen?.columns.filter((c) => c.cursor) ?? [];

  const create = useMutation({
    mutationFn: () => {
      const t = tables.data?.find((x) => `${x.schema}.${x.name}` === table);
      return api.createImport(tenantId, projectId, {
        connection_id: connectionId,
        schema: t?.schema ?? "",
        table: t?.name ?? "",
        mode,
        cursor_column: mode === "incremental" ? cursor : undefined,
        refresh_hours: hours ? Number(hours) : null,
      });
    },
    onSuccess: async () => {
      setTable("");
      setCursor("");
      await reload();
    },
  });
  const run = useMutation({ mutationFn: (id: string) => api.runImport(tenantId, id), onSettled: () => reload() });
  const schedule = useMutation({ mutationFn: (v: { id: string; h: number | null }) => api.scheduleImport(tenantId, v.id, v.h), onSettled: () => reload() });
  const stop = useMutation({
    mutationFn: (id: string) => api.deleteImport(tenantId, id),
    onSuccess: () => {
      setConfirming(null);
      return reload();
    },
  });
  const connName = (id: string) => conns.data?.find((c) => c.id === id)?.name ?? "A removed connection";

  function onSubmit(e: FormEvent) {
    e.preventDefault();
    if (connectionId && table && (mode === "full" || cursor)) create.mutate();
  }

  return (
    <Card title="Import from a database">
      <h2>Import from a database</h2>
      {imports.isPending ? (
        <Loading label="Loading imports…" />
      ) : imports.isError ? (
        <Alert>{message(imports.error, "Could not load imports.")}</Alert>
      ) : imports.data.length > 0 ? (
        <ul className="card-list">
          {imports.data.map((i) => {
            const name = `${i.source_schema}.${i.source_table}`;
            const s = STATUS[i.last_status];
            return (
              <li key={i.id} className="stack" aria-label={`Import of ${name}`}>
                <div>
                  <strong>{name}</strong> <span className="meta">from {connName(i.connection_id)}</span> <Badge tone={s.tone}>{s.label}</Badge>
                </div>
                <div className="meta">
                  {i.mode === "full" ? "Each import replaces the data" : `New rows only, by ${i.cursor_column}${i.cursor_value ? ` (after ${i.cursor_value})` : ""}`} ·{" "}
                  {scheduleLabel(i.refresh_hours)} · Last run {when(i.last_run_at)}
                  {i.last_row_count !== null && ` · ${i.last_row_count.toLocaleString()} rows`}
                  {i.next_run_at && ` · Next ${when(i.next_run_at)}`}
                </div>
                {i.last_error && <Alert>{i.last_error}</Alert>}
                {!readOnly && (
                  <div className="brand-row">
                    <Button onClick={() => run.mutate(i.id)} disabled={run.isPending || i.last_status === "running"}>
                      Re-import {name} now
                    </Button>
                    <SelectField
                      label={`Schedule for ${name}`}
                      value={i.refresh_hours === null ? "" : String(i.refresh_hours)}
                      onChange={(e) => schedule.mutate({ id: i.id, h: e.target.value ? Number(e.target.value) : null })}
                    >
                      {SCHEDULES.map((o) => (
                        <option key={o.label} value={o.hours ?? ""}>
                          {o.label}
                        </option>
                      ))}
                    </SelectField>
                    {confirming === i.id ? (
                      <>
                        <Button variant="primary" onClick={() => stop.mutate(i.id)} disabled={stop.isPending}>
                          Confirm: stop importing {name}
                        </Button>
                        <Button onClick={() => setConfirming(null)}>Keep</Button>
                      </>
                    ) : (
                      <Button onClick={() => setConfirming(i.id)}>Stop importing {name}</Button>
                    )}
                    {i.table_id && <ReconcileButton importId={i.id} name={name} />}
                  </div>
                )}
              </li>
            );
          })}
        </ul>
      ) : (
        <p className="meta">Nothing imported from a database yet.</p>
      )}
      {(run.isError || schedule.isError || stop.isError) && <Alert>{message(run.error ?? schedule.error ?? stop.error, "That did not work. Try again.")}</Alert>}

      {!readOnly &&
        (conns.data && conns.data.length === 0 ? (
          <EmptyState>No database connections yet. An organisation admin can add one in Workspace settings.</EmptyState>
        ) : (
          <form className="form" onSubmit={onSubmit} aria-label="Import a table">
            <h3>Import a table</h3>
            <SelectField
              label="Connection"
              value={connectionId}
              onChange={(e) => {
                setConnectionId(e.target.value);
                setTable("");
              }}
              required
            >
              <option value="">Choose a connection</option>
              {conns.data?.map((c) => (
                <option key={c.id} value={c.id}>
                  {c.name}
                </option>
              ))}
            </SelectField>
            {connectionId && tables.isPending && <Loading label="Reading the database's tables…" />}
            {tables.isError && <Alert>{message(tables.error, "Could not read the database's tables.")}</Alert>}
            {tables.data && (
              <SelectField label="Table" value={table} onChange={(e) => setTable(e.target.value)} required>
                <option value="">Choose a table</option>
                {tables.data.map((t) => (
                  <option key={`${t.schema}.${t.name}`} value={`${t.schema}.${t.name}`}>
                    {t.schema}.{t.name} ({t.columns.length} columns)
                  </option>
                ))}
              </SelectField>
            )}
            <SelectField label="Each time it runs" value={mode} onChange={(e) => setMode(e.target.value as "full" | "incremental")}>
              <option value="full">Replace the data with a full copy</option>
              <option value="incremental" disabled={chosen !== undefined && cursorColumns.length === 0}>
                Add only new rows
              </option>
            </SelectField>
            {mode === "incremental" && (
              <SelectField
                label="Column that tells new rows apart"
                value={cursor}
                onChange={(e) => setCursor(e.target.value)}
                required
              >
                <option value="">Choose a column</option>
                {cursorColumns.map((c) => (
                  <option key={c.name} value={c.name}>
                    {c.name} ({c.source_type})
                  </option>
                ))}
              </SelectField>
            )}
            {mode === "incremental" && <p className="field-hint">A number, date or timestamp that only grows, such as an id or an updated-at time.</p>}
            <SelectField label="Refresh" value={hours} onChange={(e) => setHours(e.target.value)}>
              {SCHEDULES.map((o) => (
                <option key={o.label} value={o.hours ?? ""}>
                  {o.label}
                </option>
              ))}
            </SelectField>
            <p className="field-hint">Each import is checked like an upload and becomes a versioned table: earlier analyses keep the version they used.</p>
            <div>
              <Button type="submit" variant="primary" disabled={create.isPending || !table || (mode === "incremental" && !cursor)}>
                Import table
              </Button>
            </div>
            {create.isError && <Alert>{message(create.error, "Could not start the import.")}</Alert>}
          </form>
        ))}
      {!readOnly && connectionId && tables.data && tables.data.length > 1 && (
        <ManyTables projectId={projectId} connectionId={connectionId} tables={tables.data} />
      )}
    </Card>
  );
}
