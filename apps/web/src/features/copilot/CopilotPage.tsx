import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useId, useState, type FormEvent } from "react";
import { Link, useParams } from "react-router";
import { ApiError } from "../../api/client";
import { useApi } from "../../api/context";
import { useTenant } from "../../app/tenant-context";
import type { AiAnswer, AiPlan, AiRun } from "../../api/schemas";
import { Alert, Badge, Button, Card, EmptyState, Loading, PageHeader } from "../../design-system/components";
import { analysisLabel } from "../analyze/labels";

const STATUS_LABEL: Record<AiRun["status"], string> = {
  planning: "Planning",
  awaiting_approval: "Needs your review",
  executing: "Running",
  succeeded: "Answered",
  failed: "Failed",
  rejected: "Rejected",
  cancelled: "Cancelled",
};
const statusTone = (s: AiRun["status"]) => (s === "succeeded" ? "success" : s === "failed" ? "danger" : "neutral");
const settled = (s: AiRun["status"]) => s === "succeeded" || s === "failed" || s === "rejected" || s === "cancelled";
const KIND_LABEL = { result: "Result", inference: "Inference", hypothesis: "Hypothesis" } as const;
const message = (e: unknown, fallback: string) => (e instanceof ApiError ? e.message : fallback);

function List({ label, items }: { label: string; items: string[] }) {
  if (items.length === 0) return null;
  return (
    <div>
      <strong>{label}</strong>
      <ul aria-label={label}>
        {items.map((x, i) => (
          <li key={i}>{x}</li>
        ))}
      </ul>
    </div>
  );
}

function PlanView({ plan }: { plan: AiPlan }) {
  return (
    <div className="stack">
      {plan.understanding && <p>{plan.understanding}</p>}
      <List label="Datasets" items={plan.datasets} />
      <List label="Steps" items={plan.steps} />
      <List label="Assumptions" items={plan.assumptions} />
      <List label="Known limitations" items={plan.limitations} />
      {plan.analysis && (
        <List
          label="Statistical analysis"
          items={[
            `${analysisLabel(plan.analysis.type)} on table ${plan.analysis.table}` +
              (Object.keys(plan.analysis.params).length > 0
                ? `: ${Object.entries(plan.analysis.params)
                    .map(([k, v]) => `${k} = ${typeof v === "string" ? v : JSON.stringify(v)}`)
                    .join(", ")}`
                : ""),
          ]}
        />
      )}
    </div>
  );
}

function AnswerView({ answer }: { answer: AiAnswer }) {
  const ev = answer.evidence[0];
  const stats = answer.evidence.find((e) => e.id === "E2");
  return (
    <section className="stack" aria-labelledby="answer-h">
      <h2 id="answer-h" className="section-title">
        Answer
      </h2>
      <p className="meta">
        {answer.verified ? (
          <Badge tone="success">All result claims checked against the data</Badge>
        ) : (
          <Badge tone="danger">
            {answer.unverified_claims === 1 ? "1 claim could not be checked" : `${answer.unverified_claims} claims could not be checked`}
          </Badge>
        )}
      </p>
      {answer.summary && <p>{answer.summary}</p>}
      <ul className="card-list" aria-label="Claims">
        {answer.claims.map((c, i) => (
          <li key={i}>
            <Badge tone={c.verified ? "success" : "danger"}>{c.verified ? "Checked" : "Not checked"}</Badge> <Badge>{KIND_LABEL[c.kind]}</Badge>{" "}
            {c.text}
            {c.evidence.length > 0 && <span className="meta"> [{c.evidence.join(", ")}]</span>}
            {c.problems.length > 0 && <div className="meta">{c.problems.join("; ")}</div>}
          </li>
        ))}
      </ul>
      <List label="Limitations" items={answer.limitations} />
      <List label="Next steps" items={answer.next_steps} />
      {ev && (
        <p className="meta">
          Evidence {ev.id}: {ev.rows.toLocaleString()} rows{ev.truncated ? " (row limit reached)" : ""} · result{" "}
          <code title={ev.output_sha256}>{ev.output_sha256.slice(0, 12)}</code> · query <code title={ev.sql_sha256}>{ev.sql_sha256.slice(0, 12)}</code>
        </p>
      )}
      {stats && (
        <p className="meta">
          Evidence {stats.id}: {analysisLabel(stats.analysis)} on {stats.table}
          {stats.n !== null ? `, ${stats.n.toLocaleString()} observations` : ""} · result{" "}
          <code title={stats.output_sha256}>{stats.output_sha256.slice(0, 12)}</code>
        </p>
      )}
    </section>
  );
}

function Trace({ runId }: { runId: string }) {
  const api = useApi();
  const { tenantId } = useTenant();
  const [open, setOpen] = useState(false);
  const steps = useQuery({ queryKey: ["copilot-steps", tenantId, runId], queryFn: () => api.listCopilotSteps(tenantId, runId), enabled: open });
  return (
    <details onToggle={(e) => setOpen((e.target as HTMLDetailsElement).open)}>
      <summary>How this was produced</summary>
      {steps.isPending && open && <Loading label="Loading the trace…" />}
      {steps.isError && <Alert>Could not load the trace.</Alert>}
      {steps.data && (
        <div className="table-wrap">
          <table className="table">
            <caption className="visually-hidden">Execution trace</caption>
            <thead>
              <tr>
                <th scope="col">#</th>
                <th scope="col">Step</th>
                <th scope="col">Kind</th>
                <th scope="col">Outcome</th>
                <th scope="col">Model</th>
                <th scope="col">Tokens in / out</th>
                <th scope="col">Time</th>
              </tr>
            </thead>
            <tbody>
              {steps.data.map((s) => (
                <tr key={s.seq}>
                  <td>{s.seq}</td>
                  <td>{s.name}</td>
                  <td>{s.kind}</td>
                  <td>
                    <Badge tone={s.ok ? "success" : "danger"}>{s.ok ? "OK" : "Failed"}</Badge>
                  </td>
                  <td>{s.model ?? "—"}</td>
                  <td>{s.input_tokens === null ? "—" : `${s.input_tokens.toLocaleString()} / ${(s.output_tokens ?? 0).toLocaleString()}`}</td>
                  <td>{s.latency_ms === null ? "—" : `${s.latency_ms.toLocaleString()} ms`}</td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
    </details>
  );
}

/** One question: plan review, approval, answer and trace. */
function RunView({ runId }: { runId: string }) {
  const api = useApi();
  const { tenantId } = useTenant();
  const qc = useQueryClient();
  const sqlId = useId();
  const [sql, setSql] = useState<string | null>(null);
  const [withAnalysis, setWithAnalysis] = useState(true);
  const run = useQuery({
    queryKey: ["copilot-run", tenantId, runId],
    queryFn: () => api.getCopilotRun(tenantId, runId),
    refetchInterval: (q) => (q.state.data && (settled(q.state.data.status) || q.state.data.status === "awaiting_approval") ? false : 1500),
  });
  const refresh = () => {
    void qc.invalidateQueries({ queryKey: ["copilot-run", tenantId, runId] });
    void qc.invalidateQueries({ queryKey: ["copilot-runs"] });
  };
  const approve = useMutation({
    mutationFn: (edited?: string) => api.approveCopilotRun(tenantId, runId, edited, !!run.data?.plan?.analysis && !withAnalysis),
    onSuccess: refresh,
  });
  const reject = useMutation({ mutationFn: () => api.rejectCopilotRun(tenantId, runId), onSuccess: refresh });
  if (run.isPending) return <Loading label="Loading the question…" />;
  if (run.isError) return <Alert>Could not load the question.</Alert>;
  const r = run.data;
  const proposed = r.sql_text ?? "";
  const current = sql ?? proposed;

  function onApprove(e: FormEvent) {
    e.preventDefault();
    approve.mutate(current.trim() !== proposed.trim() ? current : undefined);
  }

  return (
    <section className="stack" aria-labelledby="run-h">
      <h2 id="run-h" className="section-title">
        {r.question}
      </h2>
      <p className="meta">
        <Badge tone={statusTone(r.status)}>{STATUS_LABEL[r.status]}</Badge>
        {r.category && ` · ${r.category}`}
      </p>
      {r.status === "planning" && <Loading label="Planning the analysis…" />}
      {r.status === "executing" && <Loading label="Running the approved query…" />}
      {r.status === "failed" && <Alert>{r.error_message ?? "The copilot could not answer this question."}</Alert>}
      {r.plan && (
        <Card title="Proposed analysis">
          <PlanView plan={r.plan} />
          {r.status === "awaiting_approval" ? (
            <form className="form" onSubmit={onApprove} aria-label="Review the analysis">
              <div className="field">
                <label htmlFor={sqlId}>SQL to run</label>
                <textarea
                  id={sqlId}
                  className="input"
                  rows={6}
                  value={current}
                  onChange={(e) => setSql(e.target.value)}
                  aria-describedby={`${sqlId}-hint`}
                  spellCheck={false}
                />
                <span id={`${sqlId}-hint`} className="field-hint">
                  Nothing runs until you approve. You can edit the query first; it is checked again.
                </span>
              </div>
              {r.plan.analysis && (
                <label className="field">
                  <span>
                    <input type="checkbox" checked={withAnalysis} onChange={(e) => setWithAnalysis(e.target.checked)} /> Also run the
                    statistical analysis
                  </span>
                </label>
              )}
              <div>
                <Button type="submit" variant="primary" disabled={approve.isPending}>
                  Approve and run
                </Button>{" "}
                <Button onClick={() => reject.mutate()} disabled={reject.isPending}>
                  Reject
                </Button>
              </div>
              {approve.isError && <Alert>{message(approve.error, "Could not start the analysis. Try again.")}</Alert>}
              {reject.isError && <Alert>{message(reject.error, "Could not reject the plan. Try again.")}</Alert>}
            </form>
          ) : (
            proposed && <pre className="table-wrap">{proposed}</pre>
          )}
        </Card>
      )}
      {r.answer && <AnswerView answer={r.answer} />}
      {r.query_run_id && (
        <p className="meta">
          The query ran as a recorded run; see <Link to={`/projects/${r.project_id}/query`}>Recent queries</Link>.
        </p>
      )}
      {r.stats_run_id && (
        <p className="meta">
          The statistical analysis ran as a recorded run; see <Link to={`/projects/${r.project_id}/analyze`}>Recent analyses</Link>.
        </p>
      )}
      <Trace runId={r.id} />
    </section>
  );
}

function PolicyNotice() {
  const api = useApi();
  const { tenantId } = useTenant();
  const qc = useQueryClient();
  const policy = useQuery({ queryKey: ["ai-policy", tenantId], queryFn: () => api.getAiPolicy(tenantId) });
  const enable = useMutation({
    mutationFn: () => api.setAiPolicy(tenantId, { ...policy.data!, enabled: true }),
    onSuccess: () => qc.invalidateQueries({ queryKey: ["ai-policy", tenantId] }),
  });
  if (!policy.data || policy.data.enabled) return null;
  return (
    <Alert kind="info">
      The copilot is off for this workspace. When it is on, the model sees table and column names and summary statistics
      {policy.data.allow_sample_values ? ", plus example values" : ", never individual values"}; you approve every query before it runs.{" "}
      <Button onClick={() => enable.mutate()} disabled={enable.isPending}>
        Turn on the copilot
      </Button>
      {enable.isError && <span className="meta"> {message(enable.error, "Could not change the setting.")}</span>}
    </Alert>
  );
}

export function CopilotPage() {
  const api = useApi();
  const { tenantId } = useTenant();
  const { projectId = "" } = useParams();
  const qc = useQueryClient();
  const questionId = useId();
  const [question, setQuestion] = useState("");
  const [selected, setSelected] = useState<string | null>(null);
  const runs = useQuery({ queryKey: ["copilot-runs", tenantId, projectId], queryFn: () => api.listCopilotRuns(tenantId, projectId) });
  const ask = useMutation({
    mutationFn: (q: string) => api.askCopilot(tenantId, projectId, q),
    onSuccess: (r) => {
      setSelected(r.id);
      setQuestion("");
      void qc.invalidateQueries({ queryKey: ["copilot-runs", tenantId, projectId] });
    },
  });

  function onSubmit(e: FormEvent) {
    e.preventDefault();
    if (question.trim()) ask.mutate(question.trim());
  }

  return (
    <div className="stack">
      <Link to={`/projects/${projectId}`}>← Project</Link>
      <PageHeader
        title="Ask the copilot"
        description="Ask a question about this project's data. The copilot proposes an analysis; you review it, and only an approved query runs."
      />
      <PolicyNotice />
      <Card title="Ask a question">
        <form className="form" onSubmit={onSubmit} aria-label="Ask the copilot">
          <div className="field">
            <label htmlFor={questionId}>Question</label>
            <textarea
              id={questionId}
              className="input"
              rows={3}
              maxLength={2000}
              value={question}
              onChange={(e) => setQuestion(e.target.value)}
              aria-describedby={`${questionId}-hint`}
            />
            <span id={`${questionId}-hint`} className="field-hint">
              For example: which school has the highest average score?
            </span>
          </div>
          <div>
            <Button type="submit" variant="primary" disabled={ask.isPending || !question.trim()}>
              Propose an analysis
            </Button>
          </div>
          {ask.isError && <Alert>{message(ask.error, "Could not send the question. Try again.")}</Alert>}
        </form>
      </Card>
      {selected && <RunView key={selected} runId={selected} />}
      <section className="stack" aria-labelledby="history-h">
        <h2 id="history-h" className="section-title">
          Recent questions
        </h2>
        {runs.isPending && <Loading label="Loading questions…" />}
        {runs.isError && (
          <Alert>
            {runs.error instanceof ApiError && runs.error.status === 404
              ? "This project does not exist or you do not have access to it."
              : "Could not load recent questions."}
          </Alert>
        )}
        {runs.data?.length === 0 && <EmptyState>No questions yet.</EmptyState>}
        {!!runs.data?.length && (
          <div className="table-wrap">
            <table className="table">
              <caption className="visually-hidden">Recent questions</caption>
              <thead>
                <tr>
                  <th scope="col">When</th>
                  <th scope="col">Status</th>
                  <th scope="col">Question</th>
                </tr>
              </thead>
              <tbody>
                {runs.data.map((r) => (
                  <tr key={r.id}>
                    <td>{new Date(r.created_at).toLocaleString()}</td>
                    <td>
                      <Badge tone={statusTone(r.status)}>{STATUS_LABEL[r.status]}</Badge>
                    </td>
                    <td>
                      <Button onClick={() => setSelected(r.id)} title="Open this question">
                        {r.question.length > 80 ? `${r.question.slice(0, 80)}…` : r.question}
                      </Button>
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        )}
      </section>
    </div>
  );
}
