import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useId, useState, type FormEvent } from "react";
import { Link, useParams } from "react-router";
import { ApiError } from "../../api/client";
import { useApi } from "../../api/context";
import { useTenant } from "../../app/tenant-context";
import type { QueryRun } from "../../api/schemas";
import { Alert, Badge, Button, Card, EmptyState, Loading, PageHeader } from "../../design-system/components";
import { ResultChart } from "./ResultChart";

const cell = (v: string | number | boolean | null) => (v === null ? "NULL" : typeof v === "number" ? v.toLocaleString() : String(v));
const PAGE = 500;
const RUN_LABEL: Record<QueryRun["status"], string> = {
  queued: "Queued",
  running: "Running",
  succeeded: "Finished",
  failed: "Failed",
  cancelled: "Cancelled",
};
const runTone = (s: QueryRun["status"]) => (s === "succeeded" ? "success" : s === "failed" ? "danger" : "neutral");
const finished = (s: QueryRun["status"]) => s === "succeeded" || s === "failed" || s === "cancelled";

type Cells = (string | number | boolean | null)[][];

function ResultTable({ columns, rows, caption }: { columns: { name: string; data_type: string }[]; rows: Cells; caption: string }) {
  return (
    <div className="table-wrap">
      <table className="table">
        <caption className="visually-hidden">{caption}</caption>
        <thead>
          <tr>
            {columns.map((c, i) => (
              <th key={i} scope="col" title={c.data_type}>
                {c.name}
              </th>
            ))}
          </tr>
        </thead>
        <tbody>
          {rows.map((r, i) => (
            <tr key={i}>
              {r.map((v, j) => (
                <td key={j}>{cell(v)}</td>
              ))}
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}

/** A background run: status, cancel, paged results and CSV download. */
function BackgroundRun({ runId }: { runId: string }) {
  const api = useApi();
  const { tenantId } = useTenant();
  const qc = useQueryClient();
  const [offset, setOffset] = useState(0);
  const run = useQuery({
    queryKey: ["query-run", tenantId, runId],
    queryFn: () => api.getQueryRun(tenantId, runId),
    refetchInterval: (q) => (q.state.data && finished(q.state.data.status) ? false : 1500),
  });
  const done = run.data?.status === "succeeded";
  const page = useQuery({
    queryKey: ["query-run-page", tenantId, runId, offset],
    queryFn: () => api.getRunResults(tenantId, runId, offset, PAGE),
    enabled: done,
  });
  const cancel = useMutation({
    mutationFn: () => api.cancelQueryRun(tenantId, runId),
    onSuccess: () => qc.invalidateQueries({ queryKey: ["query-run", tenantId, runId] }),
  });
  const download = useMutation({
    mutationFn: async () => {
      const blob = await api.downloadRunCsv(tenantId, runId);
      const url = URL.createObjectURL(blob);
      const a = document.createElement("a");
      a.href = url;
      a.download = `query-${runId}.csv`;
      a.click();
      URL.revokeObjectURL(url);
    },
  });
  if (run.isPending) return <Loading label="Loading the run…" />;
  if (run.isError) return <Alert>Could not load the run.</Alert>;
  const r = run.data;
  const total = r.row_count ?? 0;
  return (
    <section className="stack" aria-labelledby="run-h">
      <h2 id="run-h" className="section-title">
        Background run
      </h2>
      <p className="meta">
        <Badge tone={runTone(r.status)}>{RUN_LABEL[r.status]}</Badge>{" "}
        {done && `${total.toLocaleString()} rows${r.truncated ? " (row limit reached)" : ""} · ${(r.elapsed_ms ?? 0).toLocaleString()} ms.`}
      </p>
      {!finished(r.status) && (
        <div>
          <Button onClick={() => cancel.mutate()} disabled={cancel.isPending}>
            Cancel run
          </Button>
        </div>
      )}
      {r.status === "failed" && <Alert>{r.error_message ?? "The query failed."}</Alert>}
      {done && (
        <>
          <div>
            <Button onClick={() => download.mutate()} disabled={download.isPending}>
              Download CSV
            </Button>
          </div>
          {download.isError && <Alert>Could not download the result. Try again.</Alert>}
          {page.isPending && <Loading label="Loading rows…" />}
          {page.data && (total === 0 ? <EmptyState>No rows.</EmptyState> : <ResultTable columns={page.data.columns} rows={page.data.rows} caption="Run results" />)}
          {total > PAGE && (
            <div>
              <Button onClick={() => setOffset(Math.max(0, offset - PAGE))} disabled={offset === 0}>
                Previous rows
              </Button>{" "}
              <Button onClick={() => setOffset(offset + PAGE)} disabled={offset + PAGE >= total}>
                Next rows
              </Button>{" "}
              <span className="meta">
                Rows {(offset + 1).toLocaleString()}–{Math.min(offset + PAGE, total).toLocaleString()} of {total.toLocaleString()}
              </span>
            </div>
          )}
        </>
      )}
    </section>
  );
}

export function QueryPage() {
  const api = useApi();
  const { tenantId } = useTenant();
  const { projectId = "" } = useParams();
  const sqlId = useId();
  const tables = useQuery({ queryKey: ["tables", tenantId, projectId], queryFn: () => api.listTables(tenantId, projectId) });
  const [sql, setSql] = useState("");
  const qc = useQueryClient();
  const refreshHistory = () => qc.invalidateQueries({ queryKey: ["query-runs", tenantId, projectId] });
  const run = useMutation({ mutationFn: (text: string) => api.runQuery(tenantId, projectId, text), onSettled: refreshHistory });
  const background = useMutation({ mutationFn: (text: string) => api.createQueryRun(tenantId, projectId, text), onSettled: refreshHistory });
  const explain = useMutation({ mutationFn: (text: string) => api.explainQuery(tenantId, projectId, text) });
  const history = useQuery({ queryKey: ["query-runs", tenantId, projectId], queryFn: () => api.listQueryRuns(tenantId, projectId) });
  const first = tables.data?.[0]?.alias;
  const placeholder = first ? `SELECT * FROM ${first} LIMIT 100` : "SELECT 1";

  const text = () => sql.trim() || placeholder;
  function onSubmit(e: FormEvent) {
    e.preventDefault();
    background.reset();
    explain.reset();
    run.mutate(text());
  }

  return (
    <div className="stack">
      <Link to={`/projects/${projectId}`}>← Project</Link>
      <PageHeader title="Query" description="Read-only SQL over this project's tables. Results are limited in size and time." />
      {tables.isPending && <Loading label="Loading tables…" />}
      {tables.isError && (
        <Alert>
          {tables.error instanceof ApiError && tables.error.status === 404
            ? "This project does not exist or you do not have access to it."
            : "Could not load the project's tables."}
        </Alert>
      )}
      {tables.data?.length === 0 && <EmptyState>No tables yet. Upload a file to the project to create one.</EmptyState>}
      {!!tables.data?.length && (
        <p className="meta">
          Tables:{" "}
          {tables.data.map((t, i) => (
            <span key={t.id}>
              {i > 0 && ", "}
              <code>{t.alias}</code> ({t.row_count.toLocaleString()} rows)
            </span>
          ))}
        </p>
      )}
      <Card title="Write a query">
        <form className="form" onSubmit={onSubmit} aria-label="Query">
          <div className="field">
            <label htmlFor={sqlId}>SQL</label>
            <textarea
              id={sqlId}
              className="input"
              rows={6}
              value={sql}
              placeholder={placeholder}
              onChange={(e) => setSql(e.target.value)}
              aria-describedby={`${sqlId}-hint`}
              spellCheck={false}
            />
            <span id={`${sqlId}-hint`} className="field-hint">
              One SELECT or WITH statement. Refer to tables by the names above.
            </span>
          </div>
          <div>
            <Button type="submit" variant="primary" disabled={run.isPending}>
              Run query
            </Button>{" "}
            <Button
              onClick={() => {
                run.reset();
                explain.reset();
                background.mutate(text());
              }}
              disabled={background.isPending}
            >
              Run in background
            </Button>{" "}
            <Button onClick={() => explain.mutate(text())} disabled={explain.isPending}>
              Explain
            </Button>
          </div>
          <span className="field-hint">Run in background for large results: they are kept, paged and can be downloaded as CSV.</span>
          {run.isError && <Alert>{run.error instanceof ApiError ? run.error.message : "Could not run the query. Try again."}</Alert>}
          {background.isError && (
            <Alert>{background.error instanceof ApiError ? background.error.message : "Could not start the run. Try again."}</Alert>
          )}
          {explain.isError && <Alert>{explain.error instanceof ApiError ? explain.error.message : "Could not explain the query."}</Alert>}
        </form>
      </Card>
      {explain.data && (
        <section className="stack" aria-labelledby="plan-h">
          <h2 id="plan-h" className="section-title">
            Plan
          </h2>
          <pre className="table-wrap">{explain.data.plan}</pre>
        </section>
      )}
      {background.data && <BackgroundRun runId={background.data.id} />}
      {run.isPending && <Loading label="Running the query…" />}
      {run.data && (
        <section className="stack" aria-labelledby="results-h">
          <h2 id="results-h" className="section-title">
            Results
          </h2>
          <p className="meta">
            {run.data.truncated ? `Showing the first ${run.data.row_count.toLocaleString()} rows.` : `${run.data.row_count.toLocaleString()} rows.`}{" "}
            {run.data.elapsed_ms.toLocaleString()} ms.
          </p>
          {run.data.row_count === 0 ? (
            <EmptyState>No rows.</EmptyState>
          ) : (
            <>
              <ResultChart columns={run.data.columns} rows={run.data.rows} />
              <ResultTable columns={run.data.columns} rows={run.data.rows} caption="Query results" />
            </>
          )}
        </section>
      )}
      <section className="stack" aria-labelledby="history-h">
        <h2 id="history-h" className="section-title">
          Recent queries
        </h2>
        {history.isPending && <Loading label="Loading history…" />}
        {history.data?.length === 0 && <EmptyState>No queries yet.</EmptyState>}
        {!!history.data?.length && (
          <div className="table-wrap">
            <table className="table">
              <caption className="visually-hidden">Recent queries</caption>
              <thead>
                <tr>
                  <th scope="col">When</th>
                  <th scope="col">Mode</th>
                  <th scope="col">Status</th>
                  <th scope="col">Rows</th>
                  <th scope="col">SQL</th>
                </tr>
              </thead>
              <tbody>
                {history.data.map((h) => (
                  <tr key={h.id}>
                    <td>{new Date(h.created_at).toLocaleString()}</td>
                    <td>{h.mode === "job" ? "Background" : "Interactive"}</td>
                    <td>
                      <Badge tone={runTone(h.status)}>{RUN_LABEL[h.status]}</Badge>
                    </td>
                    <td>{h.row_count === null ? "—" : h.row_count.toLocaleString()}</td>
                    <td>
                      <Button onClick={() => setSql(h.sql_text)} title="Load into the editor">
                        <code>{h.sql_text.length > 60 ? `${h.sql_text.slice(0, 60)}…` : h.sql_text}</code>
                      </Button>
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        )}
      </section>
    </div>
  );
}
