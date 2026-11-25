import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useState, type FormEvent } from "react";
import { Link } from "react-router";
import { useApi } from "../../api/context";
import { ApiError } from "../../api/client";
import { useTenant } from "../../app/tenant-context";
import { Alert, Button, Card, EmptyState, Loading, PageHeader, SelectField, TextField } from "../../design-system/components";

export function ProjectsPage() {
  const api = useApi();
  const qc = useQueryClient();
  const { tenantId } = useTenant();
  const workspaces = useQuery({ queryKey: ["workspaces", tenantId], queryFn: () => api.listWorkspaces(tenantId) });
  const [chosen, setChosen] = useState<string | null>(null);
  const workspaceId = chosen && workspaces.data?.some((w) => w.id === chosen) ? chosen : workspaces.data?.[0]?.id;
  const projects = useQuery({
    queryKey: ["projects", tenantId, workspaceId],
    queryFn: () => api.listProjects(tenantId, workspaceId!),
    enabled: !!workspaceId,
  });

  const [title, setTitle] = useState("");
  const [question, setQuestion] = useState("");
  const [domain, setDomain] = useState("");
  const create = useMutation({
    mutationFn: () =>
      api.createProject(tenantId, workspaceId!, {
        title: title.trim(),
        domain: domain.trim(),
        questions: question.trim() ? [question.trim()] : [],
      }),
    onSuccess: () => {
      setTitle("");
      setQuestion("");
      setDomain("");
      return qc.invalidateQueries({ queryKey: ["projects", tenantId, workspaceId] });
    },
  });

  function onSubmit(e: FormEvent) {
    e.preventDefault();
    if (title.trim()) create.mutate();
  }

  return (
    <div className="stack">
      <PageHeader title="Research projects" description="Organise datasets, questions and analyses by project." />
      {workspaces.isError && <Alert>Could not load workspaces. Reload to try again.</Alert>}
      {workspaces.data && workspaces.data.length > 1 && (
        <SelectField label="Workspace" value={workspaceId} onChange={(e) => setChosen(e.target.value)}>
          {workspaces.data.map((w) => (
            <option key={w.id} value={w.id}>
              {w.name}
            </option>
          ))}
        </SelectField>
      )}
      <Card title="New project">
        <form className="form" onSubmit={onSubmit} aria-label="New project">
          <TextField label="Project title" value={title} onChange={(e) => setTitle(e.target.value)} required maxLength={300} />
          <TextField
            label="Research question"
            hint="Optional. You can add more later."
            value={question}
            onChange={(e) => setQuestion(e.target.value)}
          />
          <TextField label="Domain" hint="Optional, e.g. education." value={domain} onChange={(e) => setDomain(e.target.value)} maxLength={200} />
          <div>
            <Button type="submit" variant="primary" disabled={create.isPending || !workspaceId}>
              Create project
            </Button>
          </div>
          {create.isError && (
            <Alert>{create.error instanceof ApiError ? create.error.message : "Could not create the project. Try again."}</Alert>
          )}
        </form>
      </Card>
      {projects.isPending && workspaceId && <Loading label="Loading projects…" />}
      {projects.data?.length === 0 && <EmptyState>No projects yet. Create your first one above.</EmptyState>}
      <h2 className="section-title">Your projects</h2>
      {!!projects.data?.length && (
        <ul className="card-list" aria-label="Projects">
          {projects.data.map((p) => (
            <li key={p.id} className="card">
              <Link to={`/projects/${p.id}`}>{p.title}</Link>
              {p.questions[0] && <div className="muted">{p.questions[0]}</div>}
              {p.domain && <div className="meta">{p.domain}</div>}
            </li>
          ))}
        </ul>
      )}
    </div>
  );
}
