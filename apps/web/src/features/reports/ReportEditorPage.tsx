import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useId, useState } from "react";
import { Link, useParams } from "react-router";
import { ApiError } from "../../api/client";
import { useApi } from "../../api/context";
import { useTenant } from "../../app/tenant-context";
import type { Report, ReportBlock, ReportExport } from "../../api/schemas";
import { Alert, Badge, Button, Card, Loading, PageHeader, SelectField, TextField } from "../../design-system/components";
import { ShareCard } from "./ShareCard";

const KIND_LABEL = { stats_run: "Analysis", query_run: "Query", copilot: "Copilot answer" } as const;
const EXPORTS: { format: ReportExport; label: string; file: string }[] = [
  { format: "report.pdf", label: "Download PDF", file: "pdf" },
  { format: "report.html", label: "Download HTML", file: "html" },
  { format: "report.md", label: "Download Markdown", file: "md" },
  { format: "bundle.zip", label: "Download reproducibility bundle", file: "zip" },
];
const message = (e: unknown, fallback: string) => (e instanceof ApiError ? e.message : fallback);

function save(blob: Blob, name: string) {
  const url = URL.createObjectURL(blob);
  const a = document.createElement("a");
  a.href = url;
  a.download = name;
  a.click();
  URL.revokeObjectURL(url);
}

function TextArea({ label, value, onChange, rows = 4 }: { label: string; value: string; onChange: (v: string) => void; rows?: number }) {
  const id = useId();
  return (
    <div className="field">
      <label htmlFor={id}>{label}</label>
      <textarea id={id} className="input" rows={rows} value={value} onChange={(e) => onChange(e.target.value)} />
    </div>
  );
}

/** The server-rendered HTML in a sandbox that runs nothing (same document as the export). */
function Preview({ reportId, version }: { reportId: string; version: string }) {
  const api = useApi();
  const { tenantId } = useTenant();
  const html = useQuery({
    queryKey: ["report-html", tenantId, reportId, version],
    queryFn: async () => (await api.exportReport(tenantId, reportId, "report.html")).text(),
  });
  if (html.isPending) return <Loading label="Rendering the report…" />;
  if (html.isError) return <Alert>Could not render the report.</Alert>;
  return <iframe title="Report preview" sandbox="" srcDoc={html.data} style={{ width: "100%", minHeight: "40rem", border: "1px solid var(--color-border)" }} />;
}

export function ReportEditorPage() {
  const api = useApi();
  const { tenantId } = useTenant();
  const { reportId = "" } = useParams();
  const report = useQuery({ queryKey: ["report", tenantId, reportId], queryFn: () => api.getReport(tenantId, reportId) });
  if (report.isPending) return <Loading label="Loading the report…" />;
  if (report.isError)
    return (
      <Alert>
        {report.error instanceof ApiError && report.error.status === 404 ? "This report does not exist or you do not have access to it." : "Could not load the report."}
      </Alert>
    );
  // Remounts when the report becomes final; edits survive saves.
  return <Editor key={`${report.data.id}:${report.data.status}`} r={report.data} />;
}

function Editor({ r }: { r: Report }) {
  const api = useApi();
  const { tenantId } = useTenant();
  const { projectId = "" } = useParams();
  const reportId = r.id;
  const qc = useQueryClient();
  const stats = useQuery({ queryKey: ["stats-runs", tenantId, projectId], queryFn: () => api.listStatsRuns(tenantId, projectId) });
  const queries = useQuery({ queryKey: ["query-runs", tenantId, projectId], queryFn: () => api.listQueryRuns(tenantId, projectId) });
  const answers = useQuery({ queryKey: ["copilot-runs", tenantId, projectId], queryFn: () => api.listCopilotRuns(tenantId, projectId) });
  const [title, setTitle] = useState(r.title);
  const [blocks, setBlocks] = useState<ReportBlock[]>(r.blocks);
  const [dirty, setDirty] = useState(false);
  const [confirming, setConfirming] = useState(false);
  const [pick, setPick] = useState("");

  const refresh = () => qc.invalidateQueries({ queryKey: ["report", tenantId, reportId] });
  const saveReport = useMutation({
    mutationFn: () => api.updateReport(tenantId, reportId, { title: title.trim(), blocks }),
    onSuccess: () => {
      setDirty(false);
      void refresh();
    },
  });
  const finalize = useMutation({
    mutationFn: async () => {
      if (dirty) await api.updateReport(tenantId, reportId, { title: title.trim(), blocks });
      return api.finalizeReport(tenantId, reportId);
    },
    onSuccess: () => {
      setDirty(false);
      setConfirming(false);
      void refresh();
    },
  });
  const download = useMutation({
    mutationFn: async (e: (typeof EXPORTS)[number]) =>
      save(await api.exportReport(tenantId, reportId, e.format), `report-${reportId}.${e.file}`),
  });

  const final = r.status === "final";
  const edit = (next: ReportBlock[]) => {
    setBlocks(next);
    setDirty(true);
  };
  const update = (i: number, patch: Partial<ReportBlock>) => edit(blocks.map((b, j) => (j === i ? ({ ...b, ...patch } as ReportBlock) : b)));
  const move = (i: number, d: -1 | 1) => {
    const next = [...blocks];
    const [b] = next.splice(i, 1);
    next.splice(i + d, 0, b!);
    edit(next);
  };
  const options = [
    ...(stats.data ?? []).filter((s) => s.status === "succeeded").map((s) => ({
      key: `stats_run:${s.id}`, label: `Analysis: ${s.result?.method ?? s.analysis} on ${s.table_alias} (${new Date(s.created_at).toLocaleString()})`,
    })),
    ...(queries.data ?? []).filter((q) => q.status === "succeeded").map((q) => ({
      key: `query_run:${q.id}`, label: `Query: ${q.sql_text.slice(0, 60)}${q.sql_text.length > 60 ? "…" : ""}`,
    })),
    ...(answers.data ?? []).filter((a) => a.status === "succeeded").map((a) => ({ key: `copilot:${a.id}`, label: `Copilot: ${a.question.slice(0, 60)}` })),
  ];
  const labelFor = (b: ReportBlock) => options.find((o) => o.key === `${b.type}:${"id" in b ? b.id : ""}`)?.label ?? `${b.type === "text" ? "" : KIND_LABEL[b.type]} ${"id" in b ? b.id : ""}`;

  return (
    <div className="stack">
      <Link to={`/projects/${projectId}/reports`}>← Reports</Link>
      <PageHeader title={r.title} description={final ? "This report is final: its content, evidence and data versions are frozen." : "Draft: edit the sections, add evidence, then finalize."} />
      <p className="meta">
        <Badge tone={final ? "success" : "neutral"}>{final ? "Final" : "Draft"}</Badge>
        {final && r.document_sha256 && (
          <>
            {" "}
            Document SHA-256 <code title={r.document_sha256}>{r.document_sha256.slice(0, 16)}</code>
          </>
        )}
      </p>
      <div>
        {EXPORTS.map((e) => (
          <span key={e.format}>
            <Button onClick={() => download.mutate(e)} disabled={download.isPending}>
              {e.label}
            </Button>{" "}
          </span>
        ))}
      </div>
      {download.isError && <Alert>{message(download.error, "Could not export the report. Try again.")}</Alert>}
      {!final && (
        <Card title="Edit">
          <div className="stack">
            <TextField label="Report title" value={title} onChange={(e) => { setTitle(e.target.value); setDirty(true); }} maxLength={300} required />
            <ol className="card-list" aria-label="Report sections">
              {blocks.map((b, i) => (
                <li key={i} className="stack">
                  {b.type === "text" ? (
                    <>
                      <TextField label={`Section ${i + 1} heading`} value={b.heading} onChange={(e) => update(i, { heading: e.target.value })} maxLength={200} />
                      <TextArea label={`Section ${i + 1} text`} value={b.body} onChange={(v) => update(i, { body: v })} rows={5} />
                    </>
                  ) : (
                    <>
                      <p>
                        <Badge>{KIND_LABEL[b.type]}</Badge> {labelFor(b)}
                      </p>
                      <TextArea label={`Section ${i + 1} note`} value={b.note} onChange={(v) => update(i, { note: v })} rows={2} />
                    </>
                  )}
                  <div>
                    <Button onClick={() => move(i, -1)} disabled={i === 0} aria-label={`Move section ${i + 1} up`}>
                      Move up
                    </Button>{" "}
                    <Button onClick={() => move(i, 1)} disabled={i === blocks.length - 1} aria-label={`Move section ${i + 1} down`}>
                      Move down
                    </Button>{" "}
                    <Button onClick={() => edit(blocks.filter((_, j) => j !== i))} aria-label={`Remove section ${i + 1}`}>
                      Remove
                    </Button>
                  </div>
                </li>
              ))}
            </ol>
            <div>
              <Button onClick={() => edit([...blocks, { type: "text", heading: "", body: "" }])}>Add a text section</Button>
            </div>
            <div className="form">
              <SelectField label="Add evidence" value={pick} onChange={(e) => setPick(e.target.value)}>
                <option value="">Choose an analysis, query or copilot answer</option>
                {options.map((o) => (
                  <option key={o.key} value={o.key}>
                    {o.label}
                  </option>
                ))}
              </SelectField>
              <div>
                <Button
                  disabled={!pick}
                  onClick={() => {
                    const [type, id] = pick.split(":") as [Exclude<ReportBlock["type"], "text">, string];
                    edit([...blocks, { type, id, note: "" }]);
                    setPick("");
                  }}
                >
                  Add to report
                </Button>
              </div>
            </div>
            <div>
              <Button variant="primary" onClick={() => saveReport.mutate()} disabled={saveReport.isPending || !dirty || !title.trim()}>
                Save
              </Button>{" "}
              {!confirming && (
                <Button onClick={() => setConfirming(true)} disabled={finalize.isPending}>
                  Finalize report…
                </Button>
              )}
            </div>
            {saveReport.isError && <Alert>{message(saveReport.error, "Could not save the report. Try again.")}</Alert>}
            {confirming && (
              <Alert kind="info">
                Finalizing “{title}” freezes its text, evidence and data versions. It cannot be edited afterwards.{" "}
                <Button variant="primary" onClick={() => finalize.mutate()} disabled={finalize.isPending}>
                  Finalize “{title}”
                </Button>{" "}
                <Button onClick={() => setConfirming(false)}>Keep editing</Button>
              </Alert>
            )}
            {finalize.isError && <Alert>{message(finalize.error, "Could not finalize the report. Try again.")}</Alert>}
          </div>
        </Card>
      )}
      {final && <ShareCard reportId={reportId} />}
      <section className="stack" aria-labelledby="preview-h">
        <h2 id="preview-h" className="section-title">
          Preview{dirty && " (save to update)"}
        </h2>
        <Preview reportId={reportId} version={r.updated_at} />
      </section>
    </div>
  );
}
