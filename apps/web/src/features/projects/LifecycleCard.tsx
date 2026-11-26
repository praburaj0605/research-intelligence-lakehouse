import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { useNavigate } from "react-router";
import { ApiError } from "../../api/client";
import { useApi } from "../../api/context";
import { useTenant } from "../../app/tenant-context";
import type { Project } from "../../api/schemas";
import { Alert, Button, Card, TextField } from "../../design-system/components";

/** Archive, restore and erase a project (US-10.3). Shown to people who manage access. */
export function LifecycleCard({ project }: { project: Project }) {
  const api = useApi();
  const { tenantId } = useTenant();
  const qc = useQueryClient();
  const navigate = useNavigate();
  const [confirm, setConfirm] = useState("");
  const [reason, setReason] = useState("");
  const [deleting, setDeleting] = useState(false);
  const refresh = () => qc.invalidateQueries({ queryKey: ["project", tenantId, project.id] });
  const archive = useMutation({ mutationFn: () => api.archiveProject(tenantId, project.id), onSuccess: refresh });
  const restore = useMutation({ mutationFn: () => api.restoreProject(tenantId, project.id), onSuccess: refresh });
  const erase = useMutation({
    mutationFn: () => api.deleteProject(tenantId, project.id, confirm.trim(), reason.trim()),
    onSuccess: () => void navigate("/projects"),
  });
  const error = [archive.error, restore.error, erase.error].find(Boolean);
  const archived = !!project.archived_at;
  return (
    <Card title="Archive and delete">
      <div className="stack">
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
        {error && <Alert>{error instanceof ApiError ? error.message : "Could not change the project. Try again."}</Alert>}
      </div>
    </Card>
  );
}
