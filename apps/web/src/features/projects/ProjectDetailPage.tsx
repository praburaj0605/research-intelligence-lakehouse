import { useQuery } from "@tanstack/react-query";
import { useState } from "react";
import { Link, useParams } from "react-router";
import { useApi } from "../../api/context";
import { ApiError } from "../../api/client";
import { useTenant } from "../../app/tenant-context";
import {
  Alert,
  Badge,
  Button,
  Card,
  Loading,
  PageHeader,
} from "../../design-system/components";
import { ImportsCard } from "../connectors/ImportsCard";
import { FilesSection } from "../files/FilesSection";
import { AccessCard } from "./AccessCard";
import { ActivityCard } from "./ActivityCard";
import { DesignCard } from "./DesignCard";
import { DetailsEditor } from "./DetailsEditor";
import { LifecycleCard } from "./LifecycleCard";
import { SuggestionsCard } from "./SuggestionsCard";

export function ProjectDetailPage() {
  const api = useApi();
  const { tenantId } = useTenant();
  const { projectId = "" } = useParams();
  const project = useQuery({
    queryKey: ["project", tenantId, projectId],
    queryFn: () => api.getProject(tenantId, projectId),
    retry: false,
  });
  const features = useQuery({
    queryKey: ["features"],
    queryFn: () => api.getFeatures(),
    staleTime: 5 * 60_000,
  });
  const access = useQuery({
    queryKey: ["project-access", tenantId, projectId],
    queryFn: () => api.getProjectAccess(tenantId, projectId),
  });
  const [editing, setEditing] = useState(false);
  if (project.isPending) return <Loading label="Loading project…" />;
  if (project.isError) {
    const notFound =
      project.error instanceof ApiError && project.error.status === 404;
    return (
      <div className="stack">
        <Alert>
          {notFound
            ? "This project does not exist or you do not have access to it."
            : "Could not load the project. Try again."}
        </Alert>
        <Link to="/projects">Back to projects</Link>
      </div>
    );
  }
  const p = project.data;
  const canManage = access.data?.can_manage ?? false;
  // Until known, offer everything; the pages themselves explain what is off.
  const f = features.data ?? {
    lakehouse: true,
    copilot: true,
    statistics: true,
  };
  return (
    <div className="stack">
      <Link to="/projects">← Projects</Link>
      {p.archived_at && (
        <Alert kind="info">This project is archived and read-only.</Alert>
      )}
      <PageHeader
        title={p.title}
        description={p.description || undefined}
        actions={
          <>
            {[
              f.lakehouse && (
                <Link key="q" to={`/projects/${p.id}/query`}>
                  Query data
                </Link>
              ),
              f.statistics && (
                <Link key="a" to={`/projects/${p.id}/analyze`}>
                  Analyze
                </Link>
              ),
              <Link key="r" to={`/projects/${p.id}/reports`}>
                Reports
              </Link>,
              f.copilot && (
                <Link key="c" to={`/projects/${p.id}/copilot`}>
                  Ask the copilot
                </Link>
              ),
            ]
              .filter(Boolean)
              .flatMap((l, i) => (i === 0 ? [l] : [" · ", l]))}
          </>
        }
      />
      {editing ? (
        <Card title="Details">
          <DetailsEditor project={p} onDone={() => setEditing(false)} />
        </Card>
      ) : (
        <Card title="Details">
          <dl className="details">
            <dt>Domain</dt>
            <dd>{p.domain || "—"}</dd>
            <dt>Created</dt>
            <dd>{new Date(p.created_at).toLocaleString()}</dd>
            {p.tags.length > 0 && (
              <>
                <dt>Tags</dt>
                <dd>
                  {p.tags.map((t) => (
                    <Badge key={t}>{t}</Badge>
                  ))}
                </dd>
              </>
            )}
          </dl>
          {!p.archived_at && (
            <div>
              <Button onClick={() => setEditing(true)}>Edit details</Button>
            </div>
          )}
        </Card>
      )}
      <Card title="Research questions">
        <h2>Research questions</h2>
        {p.questions.length === 0 ? (
          <p className="muted">No research questions yet.</p>
        ) : (
          <ol>
            {p.questions.map((q) => (
              <li key={q}>{q}</li>
            ))}
          </ol>
        )}
      </Card>
      <DesignCard projectId={p.id} readOnly={p.archived_at !== null} />
      <FilesSection projectId={p.id} />
      <ImportsCard projectId={p.id} readOnly={p.archived_at !== null} />
      <SuggestionsCard projectId={p.id} readOnly={p.archived_at !== null} />
      <ActivityCard projectId={p.id} />
      <AccessCard projectId={p.id} />
      {canManage && <LifecycleCard project={p} />}
    </div>
  );
}
