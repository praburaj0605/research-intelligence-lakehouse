import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { useNavigate } from "react-router";
import { ApiError } from "../../api/client";
import { useApi } from "../../api/context";
import { useTenant } from "../../app/tenant-context";
import type { Project, ProjectExport } from "../../api/schemas";
import { Alert, Badge, Button, Card, TextField } from "../../design-system/components";
import { formatBytes } from "../files/upload";

const EXPORT_STATUS: Record<ProjectExport["status"], string> = {
  queued: "Queued",
  running: "Running",
  succeeded: "Finished",
  failed: "Failed",
  cancelled: "Cancelled",
};
const building = (e: ProjectExport) => e.status === "queued" || e.status === "running";

function save(blob: Blob, name: string) {
  const url = URL.createObjectURL(blob);
  const a = document.createElement("a");
  a.href = url;
  a.download = name;
  a.click();
  URL.revokeObjectURL(url);
}

/** Export, archive, restore and erase a project (US-10.3). Shown to people who manage access. */
export function LifecycleCard({ project }: { project: Project }) {
  const api = useApi();
  const { tenantId } = useTenant();
  const qc = useQueryClient();
  const navigate = useNavigate();
  const [confirm, setConfirm] = useState("");
  const [reason, setReason] = useState("");
  const [deleting, setDeleting] = useState(false);
  const refresh = () => qc.invalidateQueries({ queryKey: ["project", tenantId, project.id] });
  const exportsKey = ["project-exports", tenantId, project.id];
  const exports = useQuery({
    queryKey: exportsKey,
    queryFn: () => api.listExports(tenantId, project.id),
    refetchInterval: (q) => (q.state.data?.some(building) ? 2000 : false),
  });
  const startExport = useMutation({
    mutationFn: () => api.createExport(tenantId, project.id),
    onSuccess: () => qc.invalidateQueries({ queryKey: exportsKey }),
  });
  const download = useMutation({
    mutationFn: async (id: string) => save(await api.downloadExport(tenantId, project.id, id), `project-${project.id}-export.zip`),
  });
  const archive = useMutation({ mutationFn: () => api.archiveProject(tenantId, project.id), onSuccess: refresh });
  const restore = useMutation({ mutationFn: () => api.restoreProject(tenantId, project.id), onSuccess: refresh });
  const erase = useMutation({
    mutationFn: () => api.deleteProject(tenantId, project.id, confirm.trim(), reason.trim()),
    onSuccess: () => void navigate("/projects"),
  });
  const error = [startExport.error, download.error, archive.error, restore.error, erase.error].find(Boolean);
  const archived = !!project.archived_at;
  return (
    <Card title="Export, archive and delete">
      <div className="stack">
        <p>
          Exporting builds one zip with the project's tables, original files, query and analysis history, copilot answers and reports, each
          with its checksum. Tables whose label does not allow downloads are left out.
        </p>
        <div>
          <Button onClick={() => startExport.mutate()} disabled={startExport.isPending || !!exports.data?.some(building)}>
            Export project
          </Button>
        </div>
        {exports.data && exports.data.length > 0 && (
          <ul className="card-list" aria-label="Exports">
            {exports.data.slice(0, 5).map((e) => (
              <li key={e.id}>
                <Badge tone={e.status === "succeeded" ? "success" : e.status === "failed" ? "danger" : "neutral"}>{EXPORT_STATUS[e.status]}</Badge>{" "}
                {new Date(e.created_at).toLocaleString()}
                {e.bytes !== null && <span className="meta"> · {formatBytes(e.bytes)}</span>}{" "}
                {e.status === "succeeded" && (
                  <Button onClick={() => download.mutate(e.id)} disabled={download.isPending}>
                    Download
                  </Button>
                )}
                {e.notes.length > 0 && <div className="meta">{e.notes.join(" ")}</div>}
                {e.error && <div className="meta">{e.error}</div>}
              </li>
            ))}
          </ul>
        )}
        {!archived ? (
          <>
            <p>Archiving makes the project read-only: everything stays viewable, nothing can be added or changed. You can restore it later.</p>
            <div>
              <Button onClick={() => archive.mutate()} disabled={archive.isPending}>
                Archive project
              </Button>
            </div>
          </>
        ) : (
          <>
            <p>
              Archived {new Date(project.archived_at!).toLocaleString()}. Restore it to work on it again, or delete it permanently.
            </p>
            <div>
              <Button onClick={() => restore.mutate()} disabled={restore.isPending}>
                Restore project
              </Button>{" "}
              {!deleting && <Button onClick={() => setDeleting(true)}>Delete permanently…</Button>}
            </div>
            {deleting && (
              <Alert>
                <div className="stack">
                  <p>
                    Deleting “{project.title}” erases its files, tables, analyses, queries and reports. This cannot be undone. The audit trail is
                    kept.
                  </p>
                  <TextField label={`Type “${project.title}” to confirm`} value={confirm} onChange={(e) => setConfirm(e.target.value)} />
                  <TextField label="Reason (kept in the audit trail)" value={reason} onChange={(e) => setReason(e.target.value)} maxLength={500} />
                  <div>
                    <Button variant="primary" onClick={() => erase.mutate()} disabled={erase.isPending || confirm.trim() !== project.title}>
                      Delete “{project.title}”
                    </Button>{" "}
                    <Button onClick={() => setDeleting(false)}>Keep it</Button>
                  </div>
                </div>
              </Alert>
            )}
          </>
        )}
        {error && (
          <Alert>
            {error instanceof ApiError
              ? error.message
              : error === download.error
                ? "Could not download the export. Try again."
                : error === startExport.error
                  ? "Could not start the export. Try again."
                  : "Could not change the project. Try again."}
          </Alert>
        )}
      </div>
    </Card>
  );
}
