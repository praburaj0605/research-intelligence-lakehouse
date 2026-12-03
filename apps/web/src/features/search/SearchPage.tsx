import { useQuery } from "@tanstack/react-query";
import { useEffect, useState } from "react";
import { Link } from "react-router";
import { useApi } from "../../api/context";
import { useTenant } from "../../app/tenant-context";
import { Alert, Badge, EmptyState, Loading, PageHeader, TextField } from "../../design-system/components";

/** Find datasets across the workspace by title, SQL name, description, tags or column (US-5.6). */
export function SearchPage() {
  const api = useApi();
  const { tenantId } = useTenant();
  const [q, setQ] = useState("");
  const [term, setTerm] = useState("");
  // Search as you type, after a short pause.
  useEffect(() => {
    const t = setTimeout(() => setTerm(q.trim()), 250);
    return () => clearTimeout(t);
  }, [q]);
  const hits = useQuery({
    queryKey: ["dataset-search", tenantId, term],
    queryFn: () => api.searchDatasets(tenantId, term),
    enabled: term.length > 0,
  });

  return (
    <div className="stack">
      <PageHeader title="Find datasets" description="Search every project's tables by name, description, tag, column or what a column means." />
      <form role="search" onSubmit={(e) => e.preventDefault()}>
        <TextField label="Search" type="search" value={q} onChange={(e) => setQ(e.target.value)} hint="For example: attendance, a tag or a meaning such as date or kg." maxLength={200} />
      </form>
      {hits.isFetching && <Loading label="Searching…" />}
      {hits.isError && <Alert>Could not search. Try again.</Alert>}
      {term && hits.data?.length === 0 && <EmptyState>No datasets match “{term}”.</EmptyState>}
      {!!hits.data?.length && (
        <ul className="card-list" aria-label="Search results">
          {hits.data.map((h) => (
            <li key={h.table_id} className="card">
              <Link to={`/projects/${h.project_id}/files/${h.dataset_file_id}`}>{h.title}</Link>
              <div className="muted">
                <code>{h.alias}</code> in {h.project_title} · {h.row_count.toLocaleString()} rows · {h.column_count} columns
              </div>
              {h.description && <div className="meta">{h.description}</div>}
              {(h.tags.length > 0 || h.matched_columns.length > 0 || h.similarity !== null) && (
                <div className="meta">
                  {h.similarity !== null && <Badge tone="success">Close in meaning</Badge>}{" "}
                  {h.tags.map((t) => (
                    <Badge key={t}>{t}</Badge>
                  ))}{" "}
                  {h.matched_columns.length > 0 && <>Matching columns: {h.matched_columns.join(", ")}</>}
                </div>
              )}
            </li>
          ))}
        </ul>
      )}
    </div>
  );
}
