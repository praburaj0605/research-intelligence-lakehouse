import { useId, useState } from "react";
import type { StatsFigure } from "../../api/schemas";
import { ticks } from "../query/ticks";

const W = 720;
const H = 260;
const M = { top: 12, right: 16, bottom: 48, left: 64 };
const iw = W - M.left - M.right;
const ih = H - M.top - M.bottom;
const fmt = (n: number) => n.toLocaleString(undefined, { maximumFractionDigits: 3 });

type Bar = { label: string; value: number };

function scale(lo: number, hi: number) {
  const t = ticks(lo, hi === lo ? lo + 1 : hi);
  const a = t[0]!;
  const b = t[t.length - 1]!;
  return { t, at: (v: number) => (v - a) / (b - a || 1) };
}

/** Bars from a zero baseline, one series, 4px rounded data ends (histogram or bar figure). */
function Bars({ bars, titleId, unit }: { bars: Bar[]; titleId: string; unit: string }) {
  const [hover, setHover] = useState<number | null>(null);
  const y = scale(0, Math.max(...bars.map((b) => b.value), 0));
  const sy = (v: number) => M.top + ih - y.at(v) * ih;
  const band = iw / Math.max(bars.length, 1);
  const barW = Math.max(2, Math.min(48, band - 2));
  const every = Math.ceil(bars.length / 10);
  const h = hover === null ? null : bars[hover];
  return (
    <div className="table-wrap" style={{ position: "relative", padding: "var(--space-2)" }}>
      <svg viewBox={`0 0 ${W} ${H}`} width="100%" role="img" aria-labelledby={titleId} onMouseLeave={() => setHover(null)}>
        {y.t.map((t) => (
          <g key={t}>
            <line x1={M.left} x2={W - M.right} y1={sy(t)} y2={sy(t)} stroke="var(--color-border)" strokeWidth={1} />
            <text x={M.left - 8} y={sy(t)} textAnchor="end" dominantBaseline="middle" fontSize={12} fill="var(--color-text-muted)">
              {fmt(t)}
            </text>
          </g>
        ))}
        {bars.map((b, i) => {
          const x = M.left + band * i + (band - barW) / 2;
          const top = sy(b.value);
          const bottom = sy(0);
          const r = Math.min(4, barW / 2, (bottom - top) / 2);
          return (
            <g key={i}>
              {b.value > 0 && (
                <path
                  d={`M${x},${bottom} V${top + r} Q${x},${top} ${x + r},${top} H${x + barW - r} Q${x + barW},${top} ${x + barW},${top + r} V${bottom} Z`}
                  fill="var(--color-series-1)"
                  opacity={hover === null || hover === i ? 1 : 0.55}
                />
              )}
              {i % every === 0 && (
                <text x={x + barW / 2} y={H - M.bottom + 16} textAnchor="middle" fontSize={12} fill="var(--color-text-muted)">
                  {b.label.length > 12 ? `${b.label.slice(0, 11)}…` : b.label}
                </text>
              )}
            </g>
          );
        })}
        <line x1={M.left} x2={W - M.right} y1={sy(0)} y2={sy(0)} stroke="var(--color-text-muted)" strokeWidth={1} />
        {bars.map((b, i) => (
          <rect key={`h${i}`} x={M.left + band * i} y={M.top} width={band} height={ih} fill="transparent" tabIndex={0}
            aria-label={`${b.label}: ${fmt(b.value)} ${unit}`} onMouseEnter={() => setHover(i)} onFocus={() => setHover(i)}
            onBlur={() => setHover(null)} />
        ))}
      </svg>
      {h && (
        <div role="status" className="card" style={{
          position: "absolute", top: "var(--space-2)", left: `${((M.left + band * hover! + band / 2) / W) * 100}%`,
          transform: "translateX(-50%)", padding: "var(--space-2) var(--space-3)", pointerEvents: "none", whiteSpace: "nowrap",
        }}>
          <div className="meta">{h.label}</div>
          <strong>{fmt(h.value)}</strong> {unit}
        </div>
      )}
    </div>
  );
}

function Scatter({ xs, ys, xName, yName, titleId }: { xs: number[]; ys: number[]; xName: string; yName: string; titleId: string }) {
  const [hover, setHover] = useState<number | null>(null);
  const sx = scale(Math.min(...xs), Math.max(...xs));
  const sy = scale(Math.min(...ys), Math.max(...ys));
  const px = (v: number) => M.left + sx.at(v) * iw;
  const py = (v: number) => M.top + ih - sy.at(v) * ih;
  const h = hover === null ? null : { x: xs[hover]!, y: ys[hover]! };
  return (
    <div className="table-wrap" style={{ position: "relative", padding: "var(--space-2)" }}>
      <svg viewBox={`0 0 ${W} ${H}`} width="100%" role="img" aria-labelledby={titleId} onMouseLeave={() => setHover(null)}>
        {sy.t.map((t) => (
          <g key={`y${t}`}>
            <line x1={M.left} x2={W - M.right} y1={py(t)} y2={py(t)} stroke="var(--color-border)" strokeWidth={1} />
            <text x={M.left - 8} y={py(t)} textAnchor="end" dominantBaseline="middle" fontSize={12} fill="var(--color-text-muted)">
              {fmt(t)}
            </text>
          </g>
        ))}
        {sx.t.map((t) => (
          <text key={`x${t}`} x={px(t)} y={H - M.bottom + 16} textAnchor="middle" fontSize={12} fill="var(--color-text-muted)">
            {fmt(t)}
          </text>
        ))}
        <text x={M.left + iw / 2} y={H - 8} textAnchor="middle" fontSize={12} fill="var(--color-text-muted)">
          {xName}
        </text>
        {xs.map((x, i) => (
          <circle key={i} cx={px(x)} cy={py(ys[i]!)} r={hover === i ? 6 : 4} fill="var(--color-series-1)" fillOpacity={0.7}
            stroke="var(--color-surface)" strokeWidth={2} tabIndex={xs.length <= 200 ? 0 : undefined}
            aria-label={xs.length <= 200 ? `${xName} ${fmt(x)}, ${yName} ${fmt(ys[i]!)}` : undefined}
            onMouseEnter={() => setHover(i)} onFocus={() => setHover(i)} onBlur={() => setHover(null)} />
        ))}
      </svg>
      {h && (
        <div role="status" className="card" style={{
          position: "absolute", top: "var(--space-2)", right: "var(--space-2)", padding: "var(--space-2) var(--space-3)", pointerEvents: "none",
        }}>
          {xName} <strong>{fmt(h.x)}</strong> · {yName} <strong>{fmt(h.y)}</strong>
        </div>
      )}
    </div>
  );
}

/** One engine figure; `source` names the data it was computed from. */
export function FigureChart({ figure, source }: { figure: StatsFigure; source: string }) {
  const titleId = useId();
  let body = null;
  let note = "";
  if (figure.kind === "histogram" && "data" in figure && "edges" in (figure.data as object)) {
    const d = (figure as Extract<StatsFigure, { kind: "histogram" }>).data;
    const bars = d.counts.map((c, i) => ({ label: `${fmt(d.edges[i] ?? 0)}–${fmt(d.edges[i + 1] ?? 0)}`, value: c }));
    if (bars.length) body = <Bars bars={bars} titleId={titleId} unit="rows" />;
  } else if (figure.kind === "bar" && "data" in figure && "labels" in (figure.data as object)) {
    const d = (figure as Extract<StatsFigure, { kind: "bar" }>).data;
    const bars = d.labels.map((l, i) => ({ label: l, value: d.counts[i] ?? 0 }));
    if (bars.length) body = <Bars bars={bars} titleId={titleId} unit="rows" />;
  } else if (figure.kind === "scatter" && "x" in figure) {
    const f = figure as Extract<StatsFigure, { kind: "scatter" }>;
    const pts = f.data.x.map((x, i) => [x, f.data.y[i]] as const).filter((p): p is readonly [number, number] => p[0] !== null && p[1] != null);
    if (pts.length) body = <Scatter xs={pts.map((p) => p[0])} ys={pts.map((p) => p[1])} xName={f.x} yName={f.y} titleId={titleId} />;
    if (f.data.sampled) note = `Showing a fixed sample of ${pts.length.toLocaleString()} points; the statistics use every row.`;
  } else if (figure.kind === "box" && "data" in figure && Array.isArray(figure.data)) {
    const groups = (figure as Extract<StatsFigure, { kind: "box" }>).data;
    body = (
      <div className="table-wrap">
        <table className="table">
          <caption className="visually-hidden">{figure.title as string}</caption>
          <thead>
            <tr>
              {["Group", "n", "Lower whisker", "Q1", "Median", "Q3", "Upper whisker"].map((h) => (
                <th key={h} scope="col">{h}</th>
              ))}
            </tr>
          </thead>
          <tbody>
            {groups.map((g, i) => (
              <tr key={i}>
                <td>{String(g.label)}</td>
                {[g.n, g.whisker_low, g.q1, g.median, g.q3, g.whisker_high].map((v, j) => (
                  <td key={j}>{v === null ? "—" : fmt(v)}</td>
                ))}
              </tr>
            ))}
          </tbody>
        </table>
      </div>
    );
  }
  if (!body) return null;
  return (
    <section className="stack" aria-labelledby={titleId}>
      <h3 id={titleId} className="section-title">
        {figure.title as string}
      </h3>
      {body}
      <p className="meta">
        Source: {source}.{note && ` ${note}`}
      </p>
    </section>
  );
}
