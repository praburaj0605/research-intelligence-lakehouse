import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useState, type FormEvent } from "react";
import { Link, useParams } from "react-router";
import { ApiError } from "../../api/client";
import { useApi } from "../../api/context";
import { useTenant } from "../../app/tenant-context";
import type { ColumnProfile, StatsAnalysis, StatsResult, StatsRun, StatsTable } from "../../api/schemas";
import { Alert, Badge, Button, Card, EmptyState, Loading, PageHeader, SelectField, TextField } from "../../design-system/components";
import { FigureChart } from "./FigureChart";

const ANALYSIS_LABEL: Record<StatsAnalysis, string> = {
  describe: "Describe the data",
  correlation: "Correlation between two variables",
  ttest: "Compare means (t-test)",
  anova: "Compare several groups (ANOVA)",
  chisquare: "Association between categories (chi-square)",
  regression: "Linear regression",
};
const STATUS_LABEL: Record<StatsRun["status"], string> = {
  queued: "Queued",
  running: "Running",
  succeeded: "Finished",
  failed: "Failed",
  cancelled: "Cancelled",
};
const tone = (s: StatsRun["status"]) => (s === "succeeded" ? "success" : s === "failed" ? "danger" : "neutral");
const finished = (s: StatsRun["status"]) => s === "succeeded" || s === "failed" || s === "cancelled";
const fmt = (v: number | null | undefined, digits = 3) =>
  v === null || v === undefined ? "—" : Math.abs(v) >= 1e5 || (v !== 0 && Math.abs(v) < 1e-3) ? v.toExponential(2) : v.toFixed(digits);
const fmtP = (p: number | null | undefined) => (p === null || p === undefined ? "—" : p < 0.001 ? "< 0.001" : p.toFixed(3));
const cell = (v: string | number | boolean | null) => (v === null ? "—" : typeof v === "number" ? fmt(v, Number.isInteger(v) ? 0 : 3) : String(v));
const message = (e: unknown, fallback: string) => (e instanceof ApiError ? e.message : fallback);

function save(blob: Blob, name: string) {
  const url = URL.createObjectURL(blob);
  const a = document.createElement("a");
  a.href = url;
  a.download = name;
  a.click();
  URL.revokeObjectURL(url);
}

function Table({ t }: { t: StatsTable }) {
  return (
    <div className="table-wrap">
      <table className="table">
        <caption>{t.name}</caption>
        <thead>
          <tr>
            {t.columns.map((c) => (
              <th key={c} scope="col">
                {c}
              </th>
            ))}
          </tr>
        </thead>
        <tbody>
          {t.rows.map((r, i) => (
            <tr key={i}>
              {r.map((v, j) => (
                <td key={j}>{cell(v)}</td>
              ))}
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}

function KeyResults({ r }: { r: StatsResult }) {
  const rows: [string, string][] = [];
  if (r.statistic) {
    const df = Array.isArray(r.statistic.df) ? ` (df ${r.statistic.df.join(", ")})` : r.statistic.df !== null ? ` (df ${fmt(r.statistic.df, 2)})` : "";
    rows.push([`Test statistic ${r.statistic.name}${df}`, fmt(r.statistic.value)]);
  }
  if (r.p_value !== null) rows.push(["p-value", fmtP(r.p_value)]);
  if (r.effect_size) {
    const ci = r.effect_size.ci && r.effect_size.ci[0] !== null ? ` (95% CI ${fmt(r.effect_size.ci[0])} to ${fmt(r.effect_size.ci[1])})` : "";
    rows.push([`Effect size ${r.effect_size.name.replace(/_/g, " ")}`, `${fmt(r.effect_size.value)}${ci}${r.effect_size.interpretation ? `, ${r.effect_size.interpretation}` : ""}`]);
  }
  if (r.ci) rows.push([`${r.ci.name}`, `${fmt(r.ci.estimate)} (95% CI ${fmt(r.ci.low)} to ${fmt(r.ci.high)})`]);
  rows.push(["Observations", r.n.toLocaleString()]);
  return (
    <div className="table-wrap">
      <table className="table">
        <caption className="visually-hidden">Key results</caption>
        <tbody>
          {rows.map(([k, v]) => (
            <tr key={k}>
              <th scope="row">{k}</th>
              <td>{v}</td>
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}

function ResultView({ r, source }: { r: StatsResult; source: string }) {
  return (
    <div className="stack">
      <p>{r.summary}</p>
      {r.analysis !== "describe" && <KeyResults r={r} />}
      {r.warnings.length > 0 && (
        <Alert kind="info">
          <ul aria-label="Caveats">
            {r.warnings.map((w, i) => (
              <li key={i}>{w}</li>
            ))}
          </ul>
        </Alert>
      )}
      {r.assumptions.length > 0 && (
        <div className="table-wrap">
          <table className="table">
            <caption>Assumption checks</caption>
            <thead>
              <tr>
                <th scope="col">Check</th>
                <th scope="col">Test</th>
                <th scope="col">Statistic</th>
                <th scope="col">p</th>
                <th scope="col">Result</th>
                <th scope="col">Note</th>
              </tr>
            </thead>
            <tbody>
              {r.assumptions.map((a, i) => (
                <tr key={i}>
                  <td>{a.name}</td>
                  <td>{a.test ?? "—"}</td>
                  <td>{fmt(a.statistic)}</td>
                  <td>{fmtP(a.p_value)}</td>
                  <td>
                    {a.passed === null ? <Badge>Not tested</Badge> : a.passed ? <Badge tone="success">Met</Badge> : <Badge tone="danger">Not met</Badge>}
                  </td>
                  <td>{a.note ?? ""}</td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
      {r.alternatives.length > 0 && (
        <div className="table-wrap">
          <table className="table">
            <caption>Alternative methods</caption>
            <thead>
              <tr>
                <th scope="col">Method</th>
                <th scope="col">Statistic</th>
                <th scope="col">p</th>
              </tr>
            </thead>
            <tbody>
              {r.alternatives.map((a, i) => (
                <tr key={i}>
                  <td>{a.method}</td>
                  <td>
                    {a.statistic.name} = {fmt(a.statistic.value)}
                  </td>
                  <td>{fmtP(a.p_value)}</td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
      {r.tables.map((t, i) => (
        <Table key={i} t={t} />
      ))}
      {r.figures.map((f, i) => (
        <FigureChart key={i} figure={f} source={source} />
      ))}
    </div>
  );
}

/** Original vs rerun: identical output, or the key numbers side by side (US-9.3). */
function Comparison({ run }: { run: StatsRun }) {
  const api = useApi();
  const { tenantId } = useTenant();
  const orig = useQuery({ queryKey: ["stats-run", tenantId, run.rerun_of], queryFn: () => api.getStatsRun(tenantId, run.rerun_of!) });
  if (!orig.data || !run.result || !orig.data.result) return null;
  if (orig.data.output_sha256 === run.output_sha256) {
    return (
      <p className="meta">
        <Badge tone="success">Identical to the original run</Badge> Same data versions, same result (output hash matches).
      </p>
    );
  }
  const a = orig.data.result;
  const b = run.result;
  const rows: [string, string, string][] = [
    ["Observations", a.n.toLocaleString(), b.n.toLocaleString()],
    [`Statistic ${a.statistic?.name ?? ""}`, fmt(a.statistic?.value), fmt(b.statistic?.value)],
    ["p-value", fmtP(a.p_value), fmtP(b.p_value)],
    [`Effect size ${a.effect_size?.name.replace(/_/g, " ") ?? ""}`, fmt(a.effect_size?.value), fmt(b.effect_size?.value)],
  ];
  return (
    <div className="table-wrap">
      <table className="table">
        <caption>Compared with the original run</caption>
        <thead>
          <tr>
            <th scope="col">Measure</th>
            <th scope="col">Original</th>
            <th scope="col">This run</th>
          </tr>
        </thead>
        <tbody>
          {rows.map(([k, x, y]) => (
            <tr key={k}>
              <th scope="row">{k}</th>
              <td>{x}</td>
              <td>{y}</td>
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}

function RunView({ runId, onOpen }: { runId: string; onOpen: (id: string) => void }) {
  const api = useApi();
  const { tenantId } = useTenant();
  const qc = useQueryClient();
  const run = useQuery({
    queryKey: ["stats-run", tenantId, runId],
    queryFn: () => api.getStatsRun(tenantId, runId),
    refetchInterval: (q) => (q.state.data && finished(q.state.data.status) ? false : 1500),
  });
  const rerun = useMutation({
    mutationFn: (data: "pinned" | "latest") => api.rerunStatsRun(tenantId, runId, data),
    onSuccess: (r) => {
      void qc.invalidateQueries({ queryKey: ["stats-runs"] });
      onOpen(r.id);
    },
  });
  const download = useMutation({
    mutationFn: async (file: "input.csv" | "code") =>
      save(await api.downloadStatsFile(tenantId, runId, file), file === "code" ? `reproduce_${runId}.py` : `stats-input-${runId}.csv`),
  });
  if (run.isPending) return <Loading label="Loading the analysis…" />;
  if (run.isError) return <Alert>Could not load the analysis.</Alert>;
  const r = run.data;
  const snaps = r.snapshots ?? r.pins;
  const source = `${r.table_alias}${snaps[r.table_alias] ? ` at version ${snaps[r.table_alias]}` : ""}`;
  return (
    <section className="stack" aria-labelledby="run-h">
      <h2 id="run-h" className="section-title">
        {r.result?.method ?? ANALYSIS_LABEL[r.analysis]} · {r.table_alias}
      </h2>
      <p className="meta">
        <Badge tone={tone(r.status)}>{STATUS_LABEL[r.status]}</Badge>
        {r.input_rows !== null && ` ${r.input_rows.toLocaleString()} input rows`}
        {r.elapsed_ms !== null && ` · ${r.elapsed_ms.toLocaleString()} ms`}
      </p>
      {!finished(r.status) && <Loading label="Running the analysis…" />}
      {r.status === "failed" && <Alert>{r.error_message ?? "The analysis failed."}</Alert>}
      {r.rerun_of && r.status === "succeeded" && <Comparison run={r} />}
      {r.result && <ResultView r={r.result} source={source} />}
      {finished(r.status) && (
        <Card title="Reproducibility">
          <div className="stack">
            <p className="meta">
              Input: <code>{r.sql_text}</code>
            </p>
            <p className="meta">
              Data version: {Object.entries(snaps).map(([k, v]) => `${k} @ ${v}`).join(", ") || "the current version at run time"}
              {r.engine && ` · Engine ${r.engine.engine_version} (SciPy ${r.engine.scipy}, statsmodels ${r.engine.statsmodels})`}
            </p>
            {r.output_sha256 && (
              <p className="meta">
                Output hash: <code title={r.output_sha256}>{r.output_sha256.slice(0, 16)}</code>
              </p>
            )}
            <div>
              <Button onClick={() => rerun.mutate("pinned")} disabled={rerun.isPending || !r.snapshots}>
                Rerun on the same data
              </Button>{" "}
              <Button onClick={() => rerun.mutate("latest")} disabled={rerun.isPending}>
                Rerun on the latest data
              </Button>{" "}
              {r.status === "succeeded" && (
                <Button onClick={() => download.mutate("input.csv")} disabled={download.isPending}>
                  Download input (CSV)
                </Button>
              )}{" "}
              <Button onClick={() => download.mutate("code")} disabled={download.isPending}>
                Download code
              </Button>
            </div>
            {rerun.isError && <Alert>{message(rerun.error, "Could not start the rerun. Try again.")}</Alert>}
            {download.isError && <Alert>{message(download.error, "Could not download the file. Try again.")}</Alert>}
          </div>
        </Card>
      )}
    </section>
  );
}

const numericCols = (cols: ColumnProfile[]) => cols.filter((c) => c.kind === "numeric");

function ColumnSelect({ label, cols, value, onChange }: { label: string; cols: ColumnProfile[]; value: string; onChange: (v: string) => void }) {
  return (
    <SelectField label={label} value={value} onChange={(e) => onChange(e.target.value)} required>
      <option value="">Choose a column</option>
      {cols.map((c) => (
        <option key={c.name} value={c.name}>
          {c.name}
        </option>
      ))}
    </SelectField>
  );
}

export function AnalyzePage() {
  const api = useApi();
  const { tenantId } = useTenant();
  const { projectId = "" } = useParams();
  const qc = useQueryClient();
  const tables = useQuery({ queryKey: ["tables", tenantId, projectId], queryFn: () => api.listTables(tenantId, projectId) });
  const [alias, setAlias] = useState("");
  const table = tables.data?.find((t) => t.alias === (alias || tables.data?.[0]?.alias));
  const profile = useQuery({
    queryKey: ["profile", tenantId, table?.dataset_file_id],
    queryFn: () => api.getProfile(tenantId, table!.dataset_file_id),
    enabled: !!table,
  });
  const [analysis, setAnalysis] = useState<StatsAnalysis>("describe");
  const [p, setP] = useState<Record<string, string>>({ kind: "two_sample", method: "auto", mu: "0" });
  const [predictors, setPredictors] = useState<string[]>([]);
  const [selected, setSelected] = useState<string | null>(null);
  const runs = useQuery({ queryKey: ["stats-runs", tenantId, projectId], queryFn: () => api.listStatsRuns(tenantId, projectId) });
  const create = useMutation({
    mutationFn: (params: Record<string, unknown>) => api.createStatsRun(tenantId, projectId, { analysis, table: table!.alias, params }),
    onSuccess: (r) => {
      setSelected(r.id);
      void qc.invalidateQueries({ queryKey: ["stats-runs", tenantId, projectId] });
    },
  });
  const cols = profile.data?.columns ?? [];
  const nums = numericCols(cols);
  const set = (k: string) => (v: string) => setP((x) => ({ ...x, [k]: v }));

  function params(): Record<string, unknown> {
    switch (analysis) {
      case "describe":
        return {};
      case "correlation":
        return { x: p.x, y: p.y, method: p.method };
      case "ttest":
        return p.kind === "paired"
          ? { kind: "paired", x: p.x, y: p.y }
          : p.kind === "one_sample"
            ? { kind: "one_sample", x: p.x, mu: Number(p.mu) }
            : { kind: "two_sample", value: p.value, group: p.group };
      case "anova":
        return { value: p.value, group: p.group };
      case "chisquare":
        return { row: p.row, col: p.col };
      case "regression":
        return { outcome: p.outcome, predictors };
    }
  }

  function onSubmit(e: FormEvent) {
    e.preventDefault();
    create.mutate(params());
  }

  return (
    <div className="stack">
      <Link to={`/projects/${projectId}`}>← Project</Link>
      <PageHeader
        title="Analyze"
        description="Run a statistical analysis on a project table. Every run records its data version, method and engine, so it can be rerun and checked."
      />
      {tables.isPending && <Loading label="Loading tables…" />}
      {tables.isError && (
        <Alert>
          {tables.error instanceof ApiError && tables.error.status === 404
            ? "This project does not exist or you do not have access to it."
            : "Could not load the project's tables."}
        </Alert>
      )}
      {tables.data?.length === 0 && <EmptyState>No tables yet. Upload a file to the project to create one.</EmptyState>}
      {!!tables.data?.length && (
        <Card title="New analysis">
          <form className="form" onSubmit={onSubmit} aria-label="New analysis">
            <SelectField label="Table" value={table?.alias ?? ""} onChange={(e) => setAlias(e.target.value)}>
              {tables.data.map((t) => (
                <option key={t.id} value={t.alias}>
                  {t.title ?? t.alias} ({t.row_count.toLocaleString()} rows)
                </option>
              ))}
            </SelectField>
            <SelectField label="Analysis" value={analysis} onChange={(e) => setAnalysis(e.target.value as StatsAnalysis)}>
              {(Object.keys(ANALYSIS_LABEL) as StatsAnalysis[]).map((a) => (
                <option key={a} value={a}>
                  {ANALYSIS_LABEL[a]}
                </option>
              ))}
            </SelectField>
            {profile.isPending && !!table && <Loading label="Loading columns…" />}
            {analysis === "describe" && <p className="field-hint">Summarises every column of the table.</p>}
            {analysis === "correlation" && (
              <>
                <ColumnSelect label="First variable" cols={nums} value={p.x ?? ""} onChange={set("x")} />
                <ColumnSelect label="Second variable" cols={nums} value={p.y ?? ""} onChange={set("y")} />
                <SelectField label="Method" value={p.method} onChange={(e) => set("method")(e.target.value)}>
                  <option value="auto">Choose from the data (Pearson if both look normal, else Spearman)</option>
                  <option value="pearson">Pearson (linear)</option>
                  <option value="spearman">Spearman (rank)</option>
                  <option value="kendall">Kendall (rank)</option>
                </SelectField>
              </>
            )}
            {analysis === "ttest" && (
              <>
                <SelectField label="Design" value={p.kind} onChange={(e) => set("kind")(e.target.value)}>
                  <option value="two_sample">Two independent groups</option>
                  <option value="paired">Paired measurements</option>
                  <option value="one_sample">One group against a value</option>
                </SelectField>
                {p.kind === "two_sample" && (
                  <>
                    <ColumnSelect label="Measure" cols={nums} value={p.value ?? ""} onChange={set("value")} />
                    <ColumnSelect label="Group" cols={cols} value={p.group ?? ""} onChange={set("group")} />
                  </>
                )}
                {p.kind === "paired" && (
                  <>
                    <ColumnSelect label="First measurement" cols={nums} value={p.x ?? ""} onChange={set("x")} />
                    <ColumnSelect label="Second measurement" cols={nums} value={p.y ?? ""} onChange={set("y")} />
                  </>
                )}
                {p.kind === "one_sample" && (
                  <>
                    <ColumnSelect label="Measure" cols={nums} value={p.x ?? ""} onChange={set("x")} />
                    <TextField label="Compare with" type="number" step="any" value={p.mu} onChange={(e) => set("mu")(e.target.value)} required />
                  </>
                )}
              </>
            )}
            {analysis === "anova" && (
              <>
                <ColumnSelect label="Measure" cols={nums} value={p.value ?? ""} onChange={set("value")} />
                <ColumnSelect label="Group" cols={cols} value={p.group ?? ""} onChange={set("group")} />
              </>
            )}
            {analysis === "chisquare" && (
              <>
                <ColumnSelect label="Rows" cols={cols} value={p.row ?? ""} onChange={set("row")} />
                <ColumnSelect label="Columns" cols={cols} value={p.col ?? ""} onChange={set("col")} />
              </>
            )}
            {analysis === "regression" && (
              <>
                <ColumnSelect label="Outcome" cols={nums} value={p.outcome ?? ""} onChange={set("outcome")} />
                <fieldset className="field">
                  <legend>Predictors</legend>
                  {cols
                    .filter((c) => c.name !== p.outcome)
                    .map((c) => (
                      <label key={c.name}>
                        <input
                          type="checkbox"
                          checked={predictors.includes(c.name)}
                          onChange={(e) => setPredictors((x) => (e.target.checked ? [...x, c.name] : x.filter((n) => n !== c.name)))}
                        />{" "}
                        {c.name}
                        {c.kind !== "numeric" && " (categorical)"}
                      </label>
                    ))}
                </fieldset>
              </>
            )}
            <div>
              <Button type="submit" variant="primary" disabled={create.isPending || !table || (analysis === "regression" && predictors.length === 0)}>
                Run analysis
              </Button>
            </div>
            {create.isError && <Alert>{message(create.error, "Could not start the analysis. Try again.")}</Alert>}
          </form>
        </Card>
      )}
      {selected && <RunView key={selected} runId={selected} onOpen={setSelected} />}
      <section className="stack" aria-labelledby="history-h">
        <h2 id="history-h" className="section-title">
          Recent analyses
        </h2>
        {runs.isPending && <Loading label="Loading analyses…" />}
        {runs.data?.length === 0 && <EmptyState>No analyses yet.</EmptyState>}
        {!!runs.data?.length && (
          <div className="table-wrap">
            <table className="table">
              <caption className="visually-hidden">Recent analyses</caption>
              <thead>
                <tr>
                  <th scope="col">When</th>
                  <th scope="col">Analysis</th>
                  <th scope="col">Table</th>
                  <th scope="col">Status</th>
                  <th scope="col">Result</th>
                </tr>
              </thead>
              <tbody>
                {runs.data.map((r) => (
                  <tr key={r.id}>
                    <td>{new Date(r.created_at).toLocaleString()}</td>
                    <td>
                      {ANALYSIS_LABEL[r.analysis]}
                      {r.rerun_of && " (rerun)"}
                    </td>
                    <td>
                      <code>{r.table_alias}</code>
                    </td>
                    <td>
                      <Badge tone={tone(r.status)}>{STATUS_LABEL[r.status]}</Badge>
                    </td>
                    <td>
                      <Button onClick={() => setSelected(r.id)} title="Open this analysis">
                        Open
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
