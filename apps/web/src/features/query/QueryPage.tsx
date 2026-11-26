import { useMutation, useQuery } from "@tanstack/react-query";
import { useId, useState, type FormEvent } from "react";
import { Link, useParams } from "react-router";
import { ApiError } from "../../api/client";
import { useApi } from "../../api/context";
import { useTenant } from "../../app/tenant-context";
import { Alert, Button, Card, EmptyState, Loading, PageHeader } from "../../design-system/components";

const cell = (v: string | number | boolean | null) => (v === null ? "NULL" : typeof v === "number" ? v.toLocaleString() : String(v));

export function QueryPage() {
  const api = useApi();
  const { tenantId } = useTenant();
  const { projectId = "" } = useParams();
  const sqlId = useId();
  const tables = useQuery({ queryKey: ["tables", tenantId, projectId], queryFn: () => api.listTables(tenantId, projectId) });
  const [sql, setSql] = useState("");
  const run = useMutation({ mutationFn: (text: string) => api.runQuery(tenantId, projectId, text) });
  const first = tables.data?.[0]?.alias;
  const placeholder = first ? `SELECT * FROM ${first} LIMIT 100` : "SELECT 1";

  function onSubmit(e: FormEvent) {
    e.preventDefault();
    const text = sql.trim() || placeholder;
    run.mutate(text);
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
            </Button>
          </div>
          {run.isError && <Alert>{run.error instanceof ApiError ? run.error.message : "Could not run the query. Try again."}</Alert>}
        </form>
      </Card>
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
            <div className="table-wrap">
              <table className="table">
                <caption className="visually-hidden">Query results</caption>
                <thead>
                  <tr>
                    {run.data.columns.map((c, i) => (
                      <th key={i} scope="col" title={c.data_type}>
                        {c.name}
                      </th>
                    ))}
                  </tr>
                </thead>
                <tbody>
                  {run.data.rows.map((r, i) => (
                    <tr key={i}>
                      {r.map((v, j) => (
                        <td key={j}>{cell(v)}</td>
                      ))}
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          )}
        </section>
      )}
    </div>
  );
}
