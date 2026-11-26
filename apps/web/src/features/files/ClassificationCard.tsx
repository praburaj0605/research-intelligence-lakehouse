import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useId, useState, type FormEvent } from "react";
import { ApiError } from "../../api/client";
import { useApi } from "../../api/context";
import { useTenant } from "../../app/tenant-context";
import type { ClassificationView, Sensitivity } from "../../api/schemas";
import { Alert, Badge, Button, Card, Loading, SelectField } from "../../design-system/components";
import { SENSITIVITY } from "./sensitivity";

const LEVELS = Object.keys(SENSITIVITY) as Sensitivity[];
const tone = (s: Sensitivity) => (s === "sensitive" || s === "restricted" ? "danger" : "neutral");

function Form({ v, onSaved }: { v: ClassificationView; onSaved: (v: ClassificationView) => void }) {
  const api = useApi();
  const { tenantId } = useTenant();
  const noteId = useId();
  const [label, setLabel] = useState<Sensitivity>(v.table.sensitivity);
  const [cols, setCols] = useState<string[]>(v.table.sensitive_columns);
  const [note, setNote] = useState(v.table.classification_note);
  const save = useMutation({
    mutationFn: () => api.setClassification(tenantId, v.table.id, { sensitivity: label, sensitive_columns: cols, note }),
    onSuccess: onSaved,
  });
  function onSubmit(e: FormEvent) {
    e.preventDefault();
    save.mutate();
  }
  const suggestion = v.suggested_sensitive_columns.length > 0 && !v.table.classified_at;
  return (
    <form className="form" onSubmit={onSubmit} aria-label="Classify this table">
      {suggestion && (
        <Alert kind="info">
          Suggested: {SENSITIVITY[v.suggested_sensitivity].label}. These columns look like personal data: {v.suggested_sensitive_columns.join(", ")}.{" "}
          <Button
            onClick={() => {
              setLabel(v.suggested_sensitivity);
              setCols(v.suggested_sensitive_columns);
            }}
          >
            Use the suggestion
          </Button>
        </Alert>
      )}
      <SelectField label="Sensitivity label" value={label} onChange={(e) => setLabel(e.target.value as Sensitivity)}>
        {LEVELS.map((l) => (
          <option key={l} value={l}>
            {SENSITIVITY[l].label}
          </option>
        ))}
      </SelectField>
      <p className="field-hint">{SENSITIVITY[label].effect}</p>
      <fieldset className="field">
        <legend>Sensitive columns (kept out of AI context and AI-written queries)</legend>
        {v.columns.map((c) => (
          <label key={c}>
            <input type="checkbox" checked={cols.includes(c)} onChange={(e) => setCols((x) => (e.target.checked ? [...x, c] : x.filter((n) => n !== c)))} />{" "}
            {c}
          </label>
        ))}
      </fieldset>
      <div className="field">
        <label htmlFor={noteId}>Review note</label>
        <textarea id={noteId} className="input" rows={2} maxLength={2000} value={note} onChange={(e) => setNote(e.target.value)} />
      </div>
      <div>
        <Button type="submit" variant="primary" disabled={save.isPending}>
          Save classification
        </Button>
      </div>
      {save.isError && <Alert>{save.error instanceof ApiError ? save.error.message : "Could not save the classification. Try again."}</Alert>}
    </form>
  );
}

/** Sensitivity label and steward review of one table (US-10.1). */
export function ClassificationCard({ tableId }: { tableId: string }) {
  const api = useApi();
  const { tenantId } = useTenant();
  const qc = useQueryClient();
  const key = ["classification", tenantId, tableId];
  const view = useQuery({ queryKey: key, queryFn: () => api.getClassification(tenantId, tableId) });
  if (view.isPending) return <Loading label="Loading the classification…" />;
  if (view.isError) return <Alert>Could not load the classification.</Alert>;
  const v = view.data;
  const t = v.table;
  return (
    <Card title="Sensitivity">
      <div className="stack">
        <p>
          <Badge tone={tone(t.sensitivity)}>{SENSITIVITY[t.sensitivity].label}</Badge> {SENSITIVITY[t.sensitivity].effect}
        </p>
        <p className="meta">
          {t.classified_at ? `Reviewed ${new Date(t.classified_at).toLocaleString()}.` : "Not reviewed by a data steward yet."}
          {t.sensitive_columns.length > 0 && ` Sensitive columns: ${t.sensitive_columns.join(", ")}.`}
          {t.classification_note && ` Note: ${t.classification_note}`}
        </p>
        {v.can_classify ? (
          <Form key={t.updated_at} v={v} onSaved={(nv) => qc.setQueryData(key, nv)} />
        ) : (
          v.suggested_sensitive_columns.length > 0 &&
          !t.classified_at && <p className="meta">Columns that look like personal data: {v.suggested_sensitive_columns.join(", ")}. Ask a data steward to review.</p>
        )}
      </div>
    </Card>
  );
}
