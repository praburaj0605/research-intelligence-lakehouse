import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useId, useState, type ChangeEvent } from "react";
import { Link } from "react-router";
import { ApiError } from "../../api/client";
import { useApi } from "../../api/context";
import { useTenant } from "../../app/tenant-context";
import { Alert, Badge, EmptyState, Loading } from "../../design-system/components";
import { STATUS_LABEL, statusTone } from "./status";
import { formatBytes, uploadFile } from "./upload";

const TERMINAL = new Set(["ready", "rejected", "failed"]);
const ACCEPT = ".csv,.tsv,.txt,.json,.ndjson,.jsonl,.parquet,.xlsx,.pdf,.docx,.png,.jpg,.jpeg,.md";



export function FilesSection({ projectId }: { projectId: string }) {
  const api = useApi();
  const qc = useQueryClient();
  const { tenantId } = useTenant();
  const inputId = useId();
  const [progress, setProgress] = useState<{ name: string; fraction: number } | null>(null);
  const [error, setError] = useState<string | null>(null);
  const files = useQuery({
    queryKey: ["files", tenantId, projectId],
    queryFn: () => api.listFiles(tenantId, projectId),
    // Poll while anything is still being scanned or processed.
    refetchInterval: (q) => (q.state.data?.some((f) => !TERMINAL.has(f.status)) ? 2000 : false),
  });

  async function onFile(e: ChangeEvent<HTMLInputElement>) {
    const file = e.target.files?.[0];
    e.target.value = "";
    if (!file) return;
    setError(null);
    setProgress({ name: file.name, fraction: 0 });
    try {
      await uploadFile(api, tenantId, projectId, file, { onProgress: (fraction) => setProgress({ name: file.name, fraction }) });
      await qc.invalidateQueries({ queryKey: ["files", tenantId, projectId] });
    } catch (err) {
      setError(err instanceof ApiError ? err.message : "The upload failed. Check your connection and try again.");
    } finally {
      setProgress(null);
    }
  }

  return (
    <section className="card stack" aria-labelledby={`${inputId}-h`}>
      <h2 id={`${inputId}-h`}>Files</h2>
      <div className="upload-row">
        <label htmlFor={inputId} className="btn btn-primary" aria-disabled={!!progress}>
          Upload a file
        </label>
        <input id={inputId} type="file" accept={ACCEPT} onChange={onFile} disabled={!!progress} className="visually-hidden" />
        <span className="meta">
          Data (CSV, TSV, JSON, NDJSON, Parquet or Excel) becomes a table; documents (PDF, Word, PNG, JPEG or Markdown) are kept as uploaded.
          Files are scanned for malware before use.
        </span>
      </div>
      {progress && (
        <div className="stack-sm">
          <span className="meta">Uploading {progress.name}…</span>
          <progress
            className="progress"
            max={100}
            value={Math.round(progress.fraction * 100)}
            aria-label={`Uploading ${progress.name}`}
          />
        </div>
      )}
      {error && <Alert>{error}</Alert>}
      {files.isPending && <Loading label="Loading files…" />}
      {files.isError && <Alert>Could not load files. Reload to try again.</Alert>}
      {files.data?.length === 0 && <EmptyState>No files yet. Upload one to get started.</EmptyState>}
      {!!files.data?.length && (
        <div className="table-wrap">
          <table className="table">
            <caption className="visually-hidden">Files</caption>
            <thead>
              <tr>
                <th scope="col">File</th>
                <th scope="col">Status</th>
                <th scope="col">Rows</th>
                <th scope="col">Columns</th>
                <th scope="col">Size</th>
              </tr>
            </thead>
            <tbody>
              {files.data.map((f) => (
                <tr key={f.id}>
                  <td>
                    <Link to={`/projects/${projectId}/files/${f.id}`}>{f.original_name}</Link>
                    {f.kind === "document" && <span className="meta"> · Document</span>}
                  </td>
                  <td>
                    <Badge tone={statusTone(f.status)}>{STATUS_LABEL[f.status]}</Badge>
                  </td>
                  <td>{f.row_count?.toLocaleString() ?? "—"}</td>
                  <td>{f.column_count ?? "—"}</td>
                  <td>{formatBytes(f.size)}</td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
    </section>
  );
}
