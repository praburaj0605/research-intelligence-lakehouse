import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useId, useState, type FormEvent } from "react";
import { ApiError } from "../../api/client";
import { useApi } from "../../api/context";
import { useTenant } from "../../app/tenant-context";
import type { DesignInput, DesignItem, DesignKind } from "../../api/schemas";
import { Alert, Badge, Button, Card, Loading, SelectField, TextField } from "../../design-system/components";

const KIND_LABEL: Record<DesignKind, string> = {
  hypothesis: "Hypotheses",
  variable: "Variables",
  note: "Methodology notes",
  milestone: "Milestones",
};
const KIND_ONE: Record<DesignKind, string> = {
  hypothesis: "Hypothesis",
  variable: "Variable",
  note: "Methodology note",
  milestone: "Milestone",
};
const KINDS = Object.keys(KIND_LABEL) as DesignKind[];
const STATUS_LABEL: Record<string, string> = {
  unverified: "Unverified",
  supported: "Supported",
  refuted: "Refuted",
  inconclusive: "Inconclusive",
};
const STATUSES = Object.keys(STATUS_LABEL);
const ROLE_LABEL: Record<string, string> = {
  outcome: "Outcome",
  predictor: "Predictor",
  covariate: "Covariate",
  grouping: "Grouping",
  identifier: "Identifier",
  other: "Other",
};
const ROLES = Object.keys(ROLE_LABEL);
const statusTone = (s: string) => (s === "supported" ? "success" : s === "refuted" ? "danger" : "neutral");
const str = (v: unknown) => (typeof v === "string" ? v : "");
const input = (d: DesignItem, details: Record<string, unknown>, title = d.title): DesignInput => ({
  kind: d.kind,
  title,
  body: d.body,
  details,
  position: d.position,
});

/** A project's research design: hypotheses, variables, methodology notes and milestones (US-3.2). */
export function DesignCard({ projectId, readOnly }: { projectId: string; readOnly: boolean }) {
  const api = useApi();
  const { tenantId } = useTenant();
  const qc = useQueryClient();
  const bodyId = useId();
  const key = ["project-design", tenantId, projectId];
  const items = useQuery({ queryKey: key, queryFn: () => api.listDesign(tenantId, projectId) });
  const refresh = () => qc.invalidateQueries({ queryKey: key });
  const [kind, setKind] = useState<DesignKind>("hypothesis");
  const [title, setTitle] = useState("");
  const [body, setBody] = useState("");
  const [extra, setExtra] = useState<Record<string, string>>({});
  const add = useMutation({
    mutationFn: () =>
      api.createDesignItem(tenantId, projectId, {
        kind,
        title: title.trim(),
        body,
        details: {
          // The role shown in the form is the role sent.
          ...(kind === "variable" ? { role: "outcome" } : {}),
          ...Object.fromEntries(Object.entries(extra).filter(([, v]) => v.trim() !== "")),
        },
      }),
    onSuccess: () => {
      setTitle("");
      setBody("");
      setExtra({});
      void refresh();
    },
  });
  const update = useMutation({
    mutationFn: ({ d, details, title }: { d: DesignItem; details: Record<string, unknown>; title?: string }) =>
      api.updateDesignItem(tenantId, d.id, input(d, details, title)),
    onSuccess: () => {
      setRenaming(null);
      void refresh();
    },
  });
  // Renaming one item in place: its id and the title being typed.
  const [renaming, setRenaming] = useState<{ id: string; title: string } | null>(null);
  function onRename(e: FormEvent, d: DesignItem) {
    e.preventDefault();
    const t = renaming?.title.trim() ?? "";
    if (t && t !== d.title) update.mutate({ d, details: d.details, title: t });
    else setRenaming(null);
  }
  const remove = useMutation({ mutationFn: (id: string) => api.deleteDesignItem(tenantId, id), onSuccess: refresh });
  const error = [add.error, update.error, remove.error].find(Boolean);
  const set = (k: string) => (e: { target: { value: string } }) => setExtra({ ...extra, [k]: e.target.value });

  function onAdd(e: FormEvent) {
    e.preventDefault();
    if (title.trim()) add.mutate();
  }

  if (items.isPending) return <Loading label="Loading the research design…" />;
  if (items.isError) return <Alert>Could not load the research design.</Alert>;
  const all = items.data;
  return (
    <Card title="Research design">
      <h2>Research design</h2>
      <div className="stack">
        {all.length === 0 && <p className="muted">No hypotheses, variables, notes or milestones yet.</p>}
        {KINDS.map((k) => {
          const list = all.filter((d) => d.kind === k);
          if (list.length === 0) return null;
          return (
            <div key={k} className="stack">
              <h3 className="section-title">{KIND_LABEL[k]}</h3>
              <ul className="card-list" aria-label={KIND_LABEL[k]}>
                {list.map((d) => (
                  <li key={d.id}>
                    {renaming?.id === d.id ? (
                      <form className="form" onSubmit={(e) => onRename(e, d)} aria-label={`Rename ${d.title}`}>
                        <TextField
                          label={`New name for ${d.title}`}
                          value={renaming.title}
                          onChange={(e) => setRenaming({ id: d.id, title: e.target.value })}
                          maxLength={300}
                          required
                          autoFocus
                        />
                        <div>
                          <Button type="submit" variant="primary" disabled={update.isPending || !renaming.title.trim()}>
                            Save name
                          </Button>{" "}
                          <Button onClick={() => setRenaming(null)}>Cancel</Button>
                        </div>
                      </form>
                    ) : (
                      <strong>{d.title}</strong>
                    )}
                    {k === "hypothesis" && (
                      <>
                        {" "}
                        <Badge tone={statusTone(str(d.details.status))}>{STATUS_LABEL[str(d.details.status)] ?? "Unverified"}</Badge>
                        {str(d.details.proposed_test) && <div className="meta">Proposed test: {str(d.details.proposed_test)}</div>}
                        {str(d.details.rationale) && <div className="meta">Rationale: {str(d.details.rationale)}</div>}
                      </>
                    )}
                    {k === "variable" && (
                      <div className="meta">
                        {ROLE_LABEL[str(d.details.role)] ?? "Other"}
                        {str(d.details.table) && ` · ${str(d.details.table)}${str(d.details.column) ? `.${str(d.details.column)}` : ""}`}
                        {str(d.details.unit) && ` · ${str(d.details.unit)}`}
                        {str(d.details.definition) && ` · ${str(d.details.definition)}`}
                      </div>
                    )}
                    {k === "milestone" && (
                      <>
                        {" "}
                        <Badge tone={d.details.done === true ? "success" : "neutral"}>{d.details.done === true ? "Done" : "Open"}</Badge>
                        {str(d.details.due_date) && <span className="meta"> · due {str(d.details.due_date)}</span>}
                      </>
                    )}
                    {d.body && <p>{d.body}</p>}
                    {!readOnly && (
                      <div>
                        {k === "hypothesis" && (
                          <SelectField
                            label={`Status of ${d.title}`}
                            value={str(d.details.status) || "unverified"}
                            onChange={(e) => update.mutate({ d, details: { ...d.details, status: e.target.value } })}
                          >
                            {STATUSES.map((s) => (
                              <option key={s} value={s}>
                                {STATUS_LABEL[s]}
                              </option>
                            ))}
                          </SelectField>
                        )}
                        {k === "milestone" && (
                          <Button onClick={() => update.mutate({ d, details: { ...d.details, done: d.details.done !== true } })} disabled={update.isPending}>
                            {d.details.done === true ? `Reopen ${d.title}` : `Mark ${d.title} done`}
                          </Button>
                        )}{" "}
                        {renaming?.id !== d.id && (
                          <>
                            <Button onClick={() => setRenaming({ id: d.id, title: d.title })}>Rename {d.title}</Button>{" "}
                          </>
                        )}
                        <Button onClick={() => remove.mutate(d.id)} disabled={remove.isPending}>
                          Delete {d.title}
                        </Button>
                      </div>
                    )}
                  </li>
                ))}
              </ul>
            </div>
          );
        })}
        {!readOnly && (
          <form className="form" onSubmit={onAdd} aria-label="Add to the research design">
            <SelectField
              label="Kind"
              value={kind}
              onChange={(e) => {
                setKind(e.target.value as DesignKind);
                setExtra({});
              }}
            >
              {KINDS.map((k) => (
                <option key={k} value={k}>
                  {KIND_ONE[k]}
                </option>
              ))}
            </SelectField>
            <TextField label={kind === "hypothesis" ? "Hypothesis" : "Title"} value={title} onChange={(e) => setTitle(e.target.value)} maxLength={300} required />
            {kind === "hypothesis" && (
              <>
                <TextField label="Proposed test" value={extra.proposed_test ?? ""} onChange={set("proposed_test")} maxLength={1000} />
                <TextField label="Rationale" value={extra.rationale ?? ""} onChange={set("rationale")} maxLength={4000} />
              </>
            )}
            {kind === "variable" && (
              <>
                <SelectField label="Role" value={extra.role ?? "outcome"} onChange={set("role")}>
                  {ROLES.map((r) => (
                    <option key={r} value={r}>
                      {ROLE_LABEL[r]}
                    </option>
                  ))}
                </SelectField>
                <TextField label="Table" value={extra.table ?? ""} onChange={set("table")} maxLength={128} />
                <TextField label="Column" value={extra.column ?? ""} onChange={set("column")} maxLength={128} />
                <TextField label="Definition" value={extra.definition ?? ""} onChange={set("definition")} maxLength={2000} />
                <TextField label="Unit" value={extra.unit ?? ""} onChange={set("unit")} maxLength={64} />
              </>
            )}
            {kind === "milestone" && <TextField label="Due date" type="date" value={extra.due_date ?? ""} onChange={set("due_date")} />}
            {kind !== "milestone" && kind !== "variable" && (
              <div className="field">
                <label htmlFor={bodyId}>{kind === "note" ? "Note" : "Details"}</label>
                <textarea id={bodyId} className="input" rows={3} maxLength={20000} value={body} onChange={(e) => setBody(e.target.value)} />
              </div>
            )}
            <p className="field-hint">Hypotheses and variables are given to the copilot as context when it plans an analysis.</p>
            <div>
              <Button type="submit" variant="primary" disabled={add.isPending || !title.trim()}>
                Add {KIND_ONE[kind].toLowerCase()}
              </Button>
            </div>
          </form>
        )}
        {error && <Alert>{error instanceof ApiError ? error.message : "Could not change the research design. Try again."}</Alert>}
      </div>
    </Card>
  );
}
