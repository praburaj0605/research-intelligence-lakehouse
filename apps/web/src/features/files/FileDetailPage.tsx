import { useMutation, useQuery } from "@tanstack/react-query";
import { Link, useParams } from "react-router";
import { ApiError } from "../../api/client";
import { useApi } from "../../api/context";
import type { ColumnProfile } from "../../api/schemas";
import { useTenant } from "../../app/tenant-context";
import { Alert, Badge, Button, Card, EmptyState, Loading, PageHeader } from "../../design-system/components";
import { STATUS_LABEL, statusTone } from "./status";
import { formatBytes } from "./upload";
import { ClassificationCard } from "./ClassificationCard";
import { meaningLabel, percent } from "./meaning";

const num = (v: number) => (Number.isInteger(v) ? v.toLocaleString() : v.toLocaleString(undefined, { maximumFractionDigits: 3 }));

function summary(c: ColumnProfile): string {
  if (c.numeric) return `${num(c.numeric.min)} – ${num(c.numeric.max)} · mean ${num(c.numeric.mean)} · median ${num(c.numeric.median)}`;
  if (c.temporal) return `${c.temporal.min.slice(0, 10)} – ${c.temporal.max.slice(0, 10)}`;
  if (c.boolean) return `true ${c.boolean.true_count.toLocaleString()} · false ${c.boolean.false_count.toLocaleString()}`;
  if (c.top_values?.length) return c.top_values.slice(0, 3).map((t) => `${t.value} (${t.count})`).join(", ");
  if (c.text) return `length ${c.text.min_length}–${c.text.max_length}`;
  return "—";
}

function save(blob: Blob, name: string) {
  const url = URL.createObjectURL(blob);
  const a = document.createElement("a");
  a.href = url;
  a.download = name;
  a.click();
  URL.revokeObjectURL(url);
}

export function FileDetailPage() {
  const api = useApi();
  const { tenantId } = useTenant();
  const { projectId = "", fileId = "" } = useParams();
  const file = useQuery({
    queryKey: ["file", tenantId, fileId],
    queryFn: () => api.getFile(tenantId, fileId),
    retry: false,
    refetchInterval: (q) => (q.state.data && !["ready", "rejected", "failed"].includes(q.state.data.status) ? 2000 : false),
  });
  const ready = file.data?.status === "ready";
  // Documents are kept as uploaded: no table, no profile (US-3.3).
  const dataset = ready && file.data?.kind === "dataset";
  const download = useMutation({
    mutationFn: async () => save(await api.downloadFile(tenantId, fileId), file.data?.original_name ?? "file"),
  });
  const profile = useQuery({
    queryKey: ["profile", tenantId, fileId],
    queryFn: () => api.getProfile(tenantId, fileId),
    enabled: dataset,
    retry: false,
    // Profiling runs right after ingestion; poll briefly until it appears.
    refetchInterval: (q) => (q.state.status === "error" ? 2000 : false),
  });
  const table = useQuery({
    queryKey: ["file-table", tenantId, fileId],
    queryFn: () => api.getFileTable(tenantId, fileId),
    enabled: dataset,
    retry: false,
    // The table job follows ingestion; poll until it is recorded.
    refetchInterval: (q) => (q.state.status === "error" ? 3000 : false),
  });

  if (file.isPending) return <Loading label="Loading file…" />;
  if (file.isError) {
    const nf = file.error instanceof ApiError && file.error.status === 404;
    return (
      <div className="stack">
        <Alert>{nf ? "This file does not exist or you do not have access to it." : "Could not load the file."}</Alert>
        <Link to={`/projects/${projectId}`}>Back to project</Link>
      </div>
    );
  }
  const f = file.data;
  return (
    <div className="stack">
      <Link to={`/projects/${projectId}`}>← Project</Link>
      <PageHeader title={f.original_name} description={`${formatBytes(f.size)}${f.format ? ` · ${f.format.toUpperCase()}` : ""}`} />
      <Card title="Status">
        <dl className="details">
          <dt>Status</dt>
          <dd>
            <Badge tone={statusTone(f.status)}>{STATUS_LABEL[f.status]}</Badge>
          </dd>
          {f.row_count !== null && (
            <>
              <dt>Rows</dt>
              <dd>{f.row_count.toLocaleString()}</dd>
              <dt>Columns</dt>
              <dd>{f.column_count}</dd>
            </>
          )}
          <dt>SHA-256</dt>
          <dd>
            <code className="hash">{f.sha256}</code>
          </dd>
        </dl>
        {ready && (
          <div>
            <Button onClick={() => download.mutate()} disabled={download.isPending}>
              Download the original
            </Button>
          </div>
        )}
        {download.isError && (
          <Alert>{download.error instanceof ApiError ? download.error.message : "Could not download the file. Try again."}</Alert>
        )}
        {f.status === "rejected" && <Alert>{f.rejection_reason ?? "The file was rejected."}</Alert>}
        {f.status === "failed" && <Alert>Processing failed. Upload the file again or contact support.</Alert>}
      </Card>
      {dataset && (
        <Card title="Lakehouse table">
          {table.isPending && <Loading label="Loading the table…" />}
          {table.isError && <Loading label="Creating the table…" />}
          {table.data && (
            <dl className="details">
              <dt>Table</dt>
              <dd>
                <code className="hash">
                  {table.data.catalog_namespace}.{table.data.table_name}
                </code>
              </dd>
              <dt>Snapshot</dt>
              <dd>
                <code className="hash">{table.data.snapshot_id}</code>
              </dd>
              <dt>Rows</dt>
              <dd>{table.data.row_count.toLocaleString()}</dd>
              <dt>Columns</dt>
              <dd>{table.data.column_count}</dd>
            </dl>
          )}
        </Card>
      )}
      {dataset && table.data && <ClassificationCard tableId={table.data.id} />}
      {dataset && (
        <section className="stack" aria-labelledby="profile-h">
          <h2 id="profile-h" className="section-title">
            Column profile
          </h2>
          {profile.isPending && <Loading label="Profiling…" />}
          {profile.isError && <Loading label="Profiling is still running…" />}
          {profile.data && (
            <>
              <p className="meta">
                {profile.data.row_count.toLocaleString()} rows · {profile.data.duplicate_rows.toLocaleString()} duplicate rows · version{" "}
                {profile.data.version}
              </p>
              {profile.data.columns.length === 0 ? (
                <EmptyState>No columns.</EmptyState>
              ) : (
                <div className="table-wrap">
                  <table className="table">
                    <caption className="visually-hidden">Column profile</caption>
                    <thead>
                      <tr>
                        <th scope="col">Column</th>
                        <th scope="col">Type</th>
                        <th scope="col">Missing</th>
                        <th scope="col">Distinct</th>
                        <th scope="col">Meaning</th>
                        <th scope="col">Summary</th>
                      </tr>
                    </thead>
                    <tbody>
                      {profile.data.columns.map((c) => (
                        <tr key={c.name}>
                          <th scope="row">
                            {c.name}
                            {c.likely_identifier && (
                              <>
                                {" "}
                                <Badge>identifier</Badge>
                              </>
                            )}
                          </th>
                          <td>{c.data_type}</td>
                          <td>{(c.null_fraction * 100).toFixed(1)}%</td>
                          <td>
                            {c.distinct_is_lower_bound ? "≥ " : ""}
                            {c.distinct.toLocaleString()}
                          </td>
                          <td>
                            {c.semantic ? (
                              <>
                                {meaningLabel(c.semantic.role)}
                                {c.semantic.unit && ` (${c.semantic.unit})`}
                                <div className="meta">{percent(c.semantic.confidence)} confidence</div>
                              </>
                            ) : (
                              "—"
                            )}
                          </td>
                          <td>{summary(c)}</td>
                        </tr>
                      ))}
                    </tbody>
                  </table>
                </div>
              )}
            </>
          )}
        </section>
      )}
    </div>
  );
}
