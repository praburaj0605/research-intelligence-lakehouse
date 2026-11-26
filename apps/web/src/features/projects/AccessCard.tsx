import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useState, type FormEvent } from "react";
import { ApiError } from "../../api/client";
import { useApi } from "../../api/context";
import { useTenant } from "../../app/tenant-context";
import type { ProjectAccessView, ProjectRole } from "../../api/schemas";
import { Alert, Badge, Button, Card, Loading, SelectField, TextField } from "../../design-system/components";

const ROLE_LABEL: Record<ProjectRole, string> = {
  project_owner: "Owner",
  researcher: "Researcher",
  collaborator: "Collaborator",
  read_only: "Read only",
};
const ROLES = Object.keys(ROLE_LABEL) as ProjectRole[];

/** Who can see and change this project (ID-005, US-3.5). */
export function AccessCard({ projectId }: { projectId: string }) {
  const api = useApi();
  const { tenantId } = useTenant();
  const qc = useQueryClient();
  const key = ["project-access", tenantId, projectId];
  const access = useQuery({ queryKey: key, queryFn: () => api.getProjectAccess(tenantId, projectId) });
  const [email, setEmail] = useState("");
  const [role, setRole] = useState<ProjectRole>("researcher");
  const done = (v: ProjectAccessView) => qc.setQueryData(key, v);
  const visibility = useMutation({ mutationFn: (v: ProjectAccessView["visibility"]) => api.setProjectVisibility(tenantId, projectId, v), onSuccess: done });
  const add = useMutation({
    mutationFn: (m: { email: string; role: ProjectRole }) => api.setProjectMember(tenantId, projectId, m.email, m.role),
    onSuccess: (v) => {
      done(v);
      setEmail("");
    },
  });
  const remove = useMutation({ mutationFn: (u: string) => api.removeProjectMember(tenantId, projectId, u), onSuccess: done });
  const error = [visibility.error, add.error, remove.error].find(Boolean);

  function onAdd(e: FormEvent) {
    e.preventDefault();
    if (email.trim()) add.mutate({ email: email.trim(), role });
  }

  if (access.isPending) return <Loading label="Loading access…" />;
  if (access.isError) return <Alert>Could not load who has access.</Alert>;
  const a = access.data;
  const restricted = a.visibility === "members";
  return (
    <Card title="Access">
      <div className="stack">
        <p>
          <Badge tone={restricted ? "neutral" : "success"}>{restricted ? "Members only" : "Whole workspace"}</Badge>{" "}
          {restricted
            ? "Only the members below, workspace admins and data stewards can see this project and its data."
            : "Everyone in the workspace can see this project, according to their workspace role."}
          {a.my_role && <span className="meta"> Your project role: {ROLE_LABEL[a.my_role]}.</span>}
        </p>
        {a.can_manage && (
          <div>
            <Button onClick={() => visibility.mutate(restricted ? "tenant" : "members")} disabled={visibility.isPending}>
              {restricted ? "Open to the whole workspace" : "Restrict to members"}
            </Button>
          </div>
        )}
        {a.members.length > 0 && (
          <div className="table-wrap">
            <table className="table">
              <caption className="visually-hidden">Project members</caption>
              <thead>
                <tr>
                  <th scope="col">Member</th>
                  <th scope="col">Role</th>
                  {a.can_manage && <th scope="col">Change</th>}
                </tr>
              </thead>
              <tbody>
                {a.members.map((m) => {
                  const who = m.display_name ?? m.email ?? m.user_id;
                  return (
                    <tr key={m.user_id}>
                      <td>{who}</td>
                      <td>{ROLE_LABEL[m.role]}</td>
                      {a.can_manage && (
                        <td>
                          <SelectField
                            label={`Role for ${who}`}
                            value={m.role}
                            onChange={(e) => m.email && add.mutate({ email: m.email, role: e.target.value as ProjectRole })}
                          >
                            {ROLES.map((r) => (
                              <option key={r} value={r}>
                                {ROLE_LABEL[r]}
                              </option>
                            ))}
                          </SelectField>{" "}
                          <Button onClick={() => remove.mutate(m.user_id)} disabled={remove.isPending}>
                            Remove {who}
                          </Button>
                        </td>
                      )}
                    </tr>
                  );
                })}
              </tbody>
            </table>
          </div>
        )}
        {a.can_manage && (
          <form className="form" onSubmit={onAdd} aria-label="Add a project member">
            <TextField label="Member email" type="email" value={email} onChange={(e) => setEmail(e.target.value)} required />
            <SelectField label="Project role" value={role} onChange={(e) => setRole(e.target.value as ProjectRole)}>
              {ROLES.map((r) => (
                <option key={r} value={r}>
                  {ROLE_LABEL[r]}
                </option>
              ))}
            </SelectField>
            <p className="field-hint">The person must already belong to the workspace. A project role can narrow, never widen, their workspace role.</p>
            <div>
              <Button type="submit" variant="primary" disabled={add.isPending || !email.trim()}>
                Add member
              </Button>
            </div>
          </form>
        )}
        {error && <Alert>{error instanceof ApiError ? error.message : "Could not change access. Try again."}</Alert>}
      </div>
    </Card>
  );
}
