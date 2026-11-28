import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { ApiError } from "../../api/client";
import { useApi } from "../../api/context";
import type { PlanResult, SourceTable } from "../../api/schemas";
import { useTenant } from "../../app/tenant-context";
import { Alert, Button } from "../../design-system/components";

const message = (e: unknown, fallback: string) => (e instanceof ApiError ? e.message : fallback);
const n = (v: number) => v.toLocaleString("en");

/** EN-2.5: compare an import's counts with its source. */
export function ReconcileButton({ importId, name }: { importId: string; name: string }) {
  const api = useApi();
  const { tenantId } = useTenant();
  const check = useMutation({ mutationFn: () => api.reconcileImport(tenantId, importId) });
  const r = check.data;
  const differing = r?.columns.filter((c) => c.matches === false).map((c) => c.name) ?? [];
  return (
    <>
      <Button onClick={() => check.mutate()} disabled={check.isPending}>
        Check {name} against the source
      </Button>
      {r && (
        <p role="status">
          {r.source_rows === null
            ? `${n(r.imported_rows)} rows imported; this source is counted when it is copied, so there is nothing more to compare.`
            : r.matches
              ? `Matches the source: ${n(r.imported_rows)} rows, and the same non-empty values in every column.`
              : `Differs from the source: ${n(r.source_rows)} rows there, ${n(r.imported_rows)} here${differing.length ? `; columns that differ: ${differing.join(", ")}` : ""}. Re-import to catch up.`}
        </p>
      )}
      {check.isError && <Alert>{message(check.error, "Could not check against the source.")}</Alert>}
    </>
  );
}

/** EN-2.5: check several tables of a connection, then import them all. */
export function ManyTables({ projectId, connectionId, tables }: { projectId: string; connectionId: string; tables: SourceTable[] }) {
  const api = useApi();
  const qc = useQueryClient();
  const { tenantId } = useTenant();
  const [picked, setPicked] = useState<string[]>([]);
  const [results, setResults] = useState<{ dry: boolean; rows: PlanResult[] } | null>(null);
  const plan = useMutation({
    mutationFn: (dry: boolean) =>
      api.planImports(tenantId, projectId, {
        connection_id: connectionId,
        dry_run: dry,
        tables: picked.map((p) => {
          const t = tables.find((x) => `${x.schema}.${x.name}` === p);
          return { schema: t?.schema ?? "", table: t?.name ?? "" };
        }),
      }),
    onSuccess: async (rows, dry) => {
      setResults({ dry, rows });
      if (!dry) await qc.invalidateQueries({ queryKey: ["imports", tenantId, projectId] });
    },
  });
  const toggle = (k: string) => setPicked((p) => (p.includes(k) ? p.filter((x) => x !== k) : [...p, k]));
  return (
    <fieldset className="stack">
      <legend>Several tables at once</legend>
      <p className="field-hint">Each is imported whole. Check them first: nothing is imported until you choose to.</p>
      {tables.map((t) => {
        const k = `${t.schema}.${t.name}`;
        return (
          <label key={k} className="check">
            <input type="checkbox" checked={picked.includes(k)} onChange={() => toggle(k)} /> {k}
          </label>
        );
      })}
      <div className="brand-row">
        <Button onClick={() => plan.mutate(true)} disabled={plan.isPending || picked.length === 0}>
          Check {picked.length || ""} tables
        </Button>
        <Button variant="primary" onClick={() => plan.mutate(false)} disabled={plan.isPending || picked.length === 0}>
          Import {picked.length || ""} tables
        </Button>
      </div>
      {results && (
        <ul aria-label={results.dry ? "Check results" : "Import results"}>
          {results.rows.map((r) => (
            <li key={`${r.schema}.${r.table}`}>
              {r.schema}.{r.table}: {r.ok ? (results.dry ? "can be read" : "import started") : r.error}
            </li>
          ))}
        </ul>
      )}
      {plan.isError && <Alert>{message(plan.error, "Could not check the tables.")}</Alert>}
    </fieldset>
  );
}
