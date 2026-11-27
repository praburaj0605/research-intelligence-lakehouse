import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useState, type FormEvent } from "react";
import { ApiError } from "../../api/client";
import { useApi } from "../../api/context";
import { MEANING_ROLES, type Suggestion, type SuggestionDecision } from "../../api/schemas";
import { useTenant } from "../../app/tenant-context";
import { Alert, Badge, Button, Card, Loading, SelectField, TextField } from "../../design-system/components";
import { MEANING_LABEL, meaningLabel, percent } from "../files/meaning";

const STATUS_LABEL: Record<Suggestion["status"], string> = { proposed: "Proposed", accepted: "Accepted", rejected: "Rejected" };
const statusTone = (s: Suggestion["status"]) => (s === "accepted" ? "success" : s === "rejected" ? "danger" : "neutral");
const CARDINALITY_LABEL: Record<string, string> = {
  one_to_one: "One-to-one",
  many_to_one: "Many-to-one",
  many_to_many: "Many-to-many: a join multiplies rows",
};
const JOB_DONE = new Set(["succeeded", "failed", "cancelled"]);

/** The edit wins over the proposal; an edited unit of null means "no unit". */
function effective(s: Suggestion, field: "role" | "unit"): string | null {
  const d = s.decision;
  if (d && field in d && d[field] !== undefined) return d[field] ?? null;
  return s.proposal[field] ?? null;
}

function subject(s: Suggestion): string {
  const p = s.proposal;
  return s.kind === "join" && p.left && p.right
    ? `${p.left.table}.${p.left.column} = ${p.right.table}.${p.right.column}`
    : `${p.table}.${p.column}`;
}

/** Column meanings and joins found in the project's data, for researchers to accept, reject or correct (US-5.4, 5.5). */
export function SuggestionsCard({ projectId, readOnly }: { projectId: string; readOnly: boolean }) {
  const api = useApi();
  const { tenantId } = useTenant();
  const qc = useQueryClient();
  const key = ["project-suggestions", tenantId, projectId];
  const list = useQuery({ queryKey: key, queryFn: () => api.listSuggestions(tenantId, projectId) });
  const reload = () => qc.invalidateQueries({ queryKey: key });
  const [jobId, setJobId] = useState<string | null>(null);
  const job = useQuery({
    queryKey: ["job", tenantId, jobId],
    queryFn: async () => {
      const j = await api.getJob(tenantId, jobId!);
      // The refresh finished: show what it found.
      if (JOB_DONE.has(j.status)) await reload();
      return j;
    },
    enabled: jobId !== null,
    refetchInterval: (q) => (q.state.data && JOB_DONE.has(q.state.data.status) ? false : 1500),
  });
  const jobDone = job.data !== undefined && JOB_DONE.has(job.data.status);
  const failedJob = job.data?.status === "failed";
  const refresh = useMutation({
    mutationFn: () => api.refreshSuggestions(tenantId, projectId),
    onSuccess: (j) => setJobId(j.id),
  });
  const decide = useMutation({
    mutationFn: ({ id, d }: { id: string; d: SuggestionDecision }) => api.decideSuggestion(tenantId, id, d),
    onSuccess: () => {
      setEditing(null);
      void reload();
    },
  });
  const [editing, setEditing] = useState<string | null>(null);
  const [role, setRole] = useState("");
  const [unit, setUnit] = useState("");

  if (list.isPending) return <Loading label="Loading the data suggestions…" />;
  if (list.isError) return <Alert>Could not load the data suggestions.</Alert>;
  const all = list.data;
  const joins = all.filter((s) => s.kind === "join");
  const meanings = all.filter((s) => s.kind === "column_meaning");
  const running = (jobId !== null && !jobDone) || refresh.isPending;
  const error = [refresh.error, decide.error].find(Boolean);

  function startEdit(s: Suggestion) {
    setEditing(s.id);
    setRole(effective(s, "role") ?? "other");
    setUnit(effective(s, "unit") ?? "");
  }
  function onSave(e: FormEvent, s: Suggestion) {
    e.preventDefault();
    decide.mutate({ id: s.id, d: { status: "accepted", role, unit: unit.trim() } });
  }

  const actions = (s: Suggestion) =>
    readOnly ? null : s.status === "proposed" ? (
      <div>
        <Button onClick={() => decide.mutate({ id: s.id, d: { status: "accepted" } })} disabled={decide.isPending}>
          Accept {subject(s)}
        </Button>{" "}
        <Button onClick={() => decide.mutate({ id: s.id, d: { status: "rejected" } })} disabled={decide.isPending}>
          Reject {subject(s)}
        </Button>
        {s.kind === "column_meaning" && (
          <>
            {" "}
            <Button onClick={() => startEdit(s)} disabled={decide.isPending}>
              Correct {subject(s)}
            </Button>
          </>
        )}
      </div>
    ) : (
      <div>
        <Button onClick={() => decide.mutate({ id: s.id, d: { status: "proposed" } })} disabled={decide.isPending}>
          Undo the decision on {subject(s)}
        </Button>
      </div>
    );

  const evidence = (s: Suggestion) => (
    <ul className="meta" aria-label={`Why: ${subject(s)}`}>
      {s.evidence.map((e) => (
        <li key={e}>{e}</li>
      ))}
    </ul>
  );

  return (
    <Card title="Data suggestions">
      <h2>Data suggestions</h2>
      <div className="stack">
        <p>
          Found from the tables' profiles and by comparing their values. The copilot is given only the joins and meanings you accept.
        </p>
        {all.length === 0 && <p className="muted">No suggestions yet.</p>}
        {joins.length > 0 && (
          <div className="stack">
            <h3 className="section-title">Joins</h3>
            <ul className="card-list" aria-label="Joins">
              {joins.map((s) => (
                <li key={s.id}>
                  <strong>{subject(s)}</strong> <Badge tone={statusTone(s.status)}>{STATUS_LABEL[s.status]}</Badge>
                  <div className="meta">
                    {CARDINALITY_LABEL[s.proposal.cardinality ?? ""] ?? "Unknown cardinality"} · {percent(s.confidence)} confidence
                  </div>
                  {s.decision?.note && <div className="meta">Note: {s.decision.note}</div>}
                  {evidence(s)}
                  {actions(s)}
                </li>
              ))}
            </ul>
          </div>
        )}
        {meanings.length > 0 && (
          <div className="stack">
            <h3 className="section-title">Column meanings</h3>
            <ul className="card-list" aria-label="Column meanings">
              {meanings.map((s) => {
                const u = effective(s, "unit");
                return (
                  <li key={s.id}>
                    <strong>{subject(s)}</strong> <Badge tone={statusTone(s.status)}>{STATUS_LABEL[s.status]}</Badge>
                    <div className="meta">
                      {meaningLabel(effective(s, "role") ?? undefined)}
                      {u && ` (${u})`} · {percent(s.confidence)} confidence
                      {(effective(s, "role") !== (s.proposal.role ?? null) || u !== (s.proposal.unit ?? null)) && " · corrected"}
                    </div>
                    {evidence(s)}
                    {editing === s.id ? (
                      <form className="form" onSubmit={(e) => onSave(e, s)} aria-label={`Correct ${subject(s)}`}>
                        <SelectField label="Meaning" value={role} onChange={(e) => setRole(e.target.value)}>
                          {MEANING_ROLES.map((r) => (
                            <option key={r} value={r}>
                              {MEANING_LABEL[r]}
                            </option>
                          ))}
                        </SelectField>
                        <TextField label="Unit" value={unit} onChange={(e) => setUnit(e.target.value)} maxLength={32} />
                        <div>
                          <Button type="submit" variant="primary" disabled={decide.isPending}>
                            Save and accept
                          </Button>{" "}
                          <Button onClick={() => setEditing(null)}>Cancel</Button>
                        </div>
                      </form>
                    ) : (
                      actions(s)
                    )}
                  </li>
                );
              })}
            </ul>
          </div>
        )}
        {!readOnly && (
          <div>
            <Button onClick={() => refresh.mutate()} disabled={running}>
              {running ? "Finding suggestions…" : "Find suggestions"}
            </Button>
          </div>
        )}
        {failedJob && <Alert>Could not find suggestions. Try again.</Alert>}
        {error && <Alert>{error instanceof ApiError ? error.message : "Could not change the suggestion. Try again."}</Alert>}
      </div>
    </Card>
  );
}
