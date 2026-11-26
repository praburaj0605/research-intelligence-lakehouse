import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useState, type FormEvent } from "react";
import { Link, useNavigate, useParams } from "react-router";
import { ApiError } from "../../api/client";
import { useApi } from "../../api/context";
import { useTenant } from "../../app/tenant-context";
import type { Report } from "../../api/schemas";
import { Alert, Badge, Button, Card, EmptyState, Loading, PageHeader, SelectField, TextField } from "../../design-system/components";

export function ReportsPage() {
  const api = useApi();
  const { tenantId } = useTenant();
  const { projectId = "" } = useParams();
  const navigate = useNavigate();
  const qc = useQueryClient();
  const [title, setTitle] = useState("");
  const [template, setTemplate] = useState<Report["template"]>("research_report");
  const reports = useQuery({ queryKey: ["reports", tenantId, projectId], queryFn: () => api.listReports(tenantId, projectId) });
  const create = useMutation({
    mutationFn: () => api.createReport(tenantId, projectId, { title: title.trim(), template }),
    onSuccess: (r) => {
      void qc.invalidateQueries({ queryKey: ["reports", tenantId, projectId] });
      void navigate(`/projects/${projectId}/reports/${r.id}`);
    },
  });

  function onSubmit(e: FormEvent) {
    e.preventDefault();
    if (title.trim()) create.mutate();
  }

  return (
    <div className="stack">
      <Link to={`/projects/${projectId}`}>← Project</Link>
      <PageHeader
        title="Reports"
        description="Write up your findings with the analyses, queries and copilot answers behind them. A final report is frozen with its evidence and data versions."
      />
      <Card title="New report">
        <form className="form" onSubmit={onSubmit} aria-label="New report">
          <TextField label="Title" value={title} onChange={(e) => setTitle(e.target.value)} maxLength={300} required />
          <SelectField label="Template" value={template} onChange={(e) => setTemplate(e.target.value as Report["template"])}>
            <option value="research_report">Research report (question, data, results, discussion, conclusion)</option>
            <option value="blank">Blank</option>
          </SelectField>
          <div>
            <Button type="submit" variant="primary" disabled={create.isPending || !title.trim()}>
              Create report
            </Button>
          </div>
          {create.isError && <Alert>{create.error instanceof ApiError ? create.error.message : "Could not create the report. Try again."}</Alert>}
        </form>
      </Card>
      <section className="stack" aria-labelledby="reports-h">
        <h2 id="reports-h" className="section-title">
          Project reports
        </h2>
        {reports.isPending && <Loading label="Loading reports…" />}
        {reports.isError && (
          <Alert>
            {reports.error instanceof ApiError && reports.error.status === 404
              ? "This project does not exist or you do not have access to it."
              : "Could not load the reports."}
          </Alert>
        )}
        {reports.data?.length === 0 && <EmptyState>No reports yet.</EmptyState>}
        {!!reports.data?.length && (
          <ul className="card-list" aria-label="Reports">
            {reports.data.map((r) => (
              <li key={r.id}>
                <Link to={`/projects/${projectId}/reports/${r.id}`}>{r.title}</Link>{" "}
                <Badge tone={r.status === "final" ? "success" : "neutral"}>{r.status === "final" ? "Final" : "Draft"}</Badge>
                <div className="meta">Updated {new Date(r.updated_at).toLocaleString()}</div>
              </li>
            ))}
          </ul>
        )}
      </section>
    </div>
  );
}
