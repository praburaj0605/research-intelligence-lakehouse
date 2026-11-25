import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useState, type FormEvent } from "react";
import { useApi } from "../../api/context";
import { ApiError } from "../../api/client";

export function ProjectsPage() {
  const api = useApi();
  const qc = useQueryClient();
  const me = useQuery({ queryKey: ["me"], queryFn: () => api.me() });
  const tenantId = me.data?.personal_tenant_id;
  const workspaces = useQuery({
    queryKey: ["workspaces", tenantId],
    queryFn: () => api.listWorkspaces(tenantId!),
    enabled: !!tenantId,
  });
  const workspaceId = workspaces.data?.[0]?.id;
  const projects = useQuery({
    queryKey: ["projects", tenantId, workspaceId],
    queryFn: () => api.listProjects(tenantId!, workspaceId!),
    enabled: !!tenantId && !!workspaceId,
  });

  const [title, setTitle] = useState("");
  const [question, setQuestion] = useState("");
  const create = useMutation({
    mutationFn: () =>
      api.createProject(tenantId!, workspaceId!, {
        title,
        questions: question.trim() ? [question.trim()] : [],
      }),
    onSuccess: () => {
      setTitle("");
      setQuestion("");
      return qc.invalidateQueries({ queryKey: ["projects", tenantId, workspaceId] });
    },
  });

  if (me.isPending) return <p role="status">Loading your workspace…</p>;
  if (me.isError) {
    const msg = me.error instanceof ApiError ? me.error.message : "Could not reach the API.";
    return <p role="alert">{msg}</p>;
  }

  function onSubmit(e: FormEvent) {
    e.preventDefault();
    if (title.trim()) create.mutate();
  }

  return (
    <section aria-labelledby="projects-heading">
      <h1 id="projects-heading">Research projects</h1>
      <form onSubmit={onSubmit} aria-label="New project">
        <label htmlFor="project-title">Project title</label>
        <input id="project-title" value={title} onChange={(e) => setTitle(e.target.value)} required maxLength={300} />
        <label htmlFor="project-question">Research question (optional)</label>
        <input id="project-question" value={question} onChange={(e) => setQuestion(e.target.value)} />
        <button type="submit" disabled={create.isPending || !workspaceId}>
          Create project
        </button>
        {create.isError && (
          <p role="alert">{create.error instanceof ApiError ? create.error.message : "Could not create project."}</p>
        )}
      </form>
      {projects.data?.length === 0 && <p>No projects yet. Create your first one above.</p>}
      <ul>
        {projects.data?.map((p) => (
          <li key={p.id}>
            <strong>{p.title}</strong>
            {p.questions[0] && <span> — {p.questions[0]}</span>}
          </li>
        ))}
      </ul>
    </section>
  );
}
