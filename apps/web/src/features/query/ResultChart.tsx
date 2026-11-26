import { useId, useMemo, useState } from "react";
import { SelectField } from "../../design-system/components";

type Cell = string | number | boolean | null;
type Column = { name: string; data_type: string };

const MAX_BARS = 50;
const MAX_POINTS = 1000;
const W = 720;
const H = 280;
const M = { top: 12, right: 16, bottom: 56, left: 64 };

const isNumericType = (t: string) => /^(U?Int(8|16|32|64)|Float(16|32|64)|Decimal)/.test(t);
const isTemporalType = (t: string) => /^(Date|Timestamp)/.test(t);
const toNumber = (v: Cell) => (typeof v === "number" ? v : typeof v === "string" && v.trim() !== "" ? Number(v) : NaN);
const fmt = (n: number) => n.toLocaleString(undefined, { maximumFractionDigits: 3 });

/** "Nice" axis ticks covering [min, max]. */
export function ticks(min: number, max: number, count = 5): number[] {
  if (min === max) return [min];
  const step0 = (max - min) / count;
  const mag = 10 ** Math.floor(Math.log10(step0));
  const step = [1, 2, 5, 10].map((f) => f * mag).find((s) => s >= step0) ?? step0;
  // Round outward so the axis always covers every value.
  const out: number[] = [];
  const end = Math.ceil(max / step - 1e-9) * step;
  for (let v = Math.floor(min / step + 1e-9) * step; v <= end + step * 1e-9; v += step) out.push(Number(v.toPrecision(12)));
  return out;
}

/** A bar or line chart of one numeric result column against another column. */
export function ResultChart({ columns, rows }: { columns: Column[]; rows: Cell[][] }) {
  const numeric = columns.map((c, i) => ({ c, i })).filter(({ c }) => isNumericType(c.data_type));
  const [xi, setXi] = useState(() => columns.findIndex((c) => !isNumericType(c.data_type)));
  const [yi, setYi] = useState(() => numeric.find(({ i }) => i !== xi)?.i ?? -1);
  const [hover, setHover] = useState<number | null>(null);
  const titleId = useId();

  const x = columns[xi];
  const temporal = !!x && isTemporalType(x.data_type);
  const data = useMemo(() => {
    if (xi < 0 || yi < 0) return [];
    const pts = rows
      .map((r) => ({ label: r[xi] === null ? "NULL" : String(r[xi]), y: toNumber(r[yi] ?? null) }))
      .filter((p) => Number.isFinite(p.y));
    if (temporal) pts.sort((a, b) => (a.label < b.label ? -1 : a.label > b.label ? 1 : 0));
    return pts.slice(0, temporal ? MAX_POINTS : MAX_BARS);
  }, [rows, xi, yi, temporal]);

  if (numeric.length === 0 || columns.length < 2) return null;
  const y = columns[yi];
  const ys = data.map((d) => d.y);
  // Bars always start at zero; a line may not.
  const lo = temporal ? Math.min(...ys) : Math.min(0, ...ys);
  const hi = Math.max(temporal ? Math.max(...ys) : 0, ...ys);
  const yTicks = ticks(lo, hi === lo ? lo + 1 : hi);
  const y0 = yTicks[0]!;
  const y1 = yTicks[yTicks.length - 1]!;
  const iw = W - M.left - M.right;
  const ih = H - M.top - M.bottom;
  const sy = (v: number) => M.top + ih - ((v - y0) / (y1 - y0 || 1)) * ih;
  const band = iw / Math.max(data.length, 1);
  const cx = (i: number) => M.left + band * i + band / 2;
  const barW = Math.max(2, Math.min(48, band - 2));
  const labelEvery = Math.ceil(data.length / 12);
  const title = y && x ? `${y.name} by ${x.name}` : "";
  const dropped = rows.length - data.length;
  const h = hover === null ? null : data[hover];

  return (
    <section className="stack" aria-labelledby={titleId}>
      <h3 id={titleId} className="section-title">
        Chart: {title}
      </h3>
      <div className="form" style={{ gridTemplateColumns: "repeat(auto-fit, minmax(12rem, 1fr))", display: "grid" }}>
        <SelectField label="Category or time" value={xi} onChange={(e) => setXi(Number(e.target.value))}>
          {columns.map((c, i) => (
            <option key={i} value={i}>
              {c.name}
            </option>
          ))}
        </SelectField>
        <SelectField label="Value" value={yi} onChange={(e) => setYi(Number(e.target.value))}>
          {numeric.map(({ c, i }) => (
            <option key={i} value={i}>
              {c.name}
            </option>
          ))}
        </SelectField>
      </div>
      {data.length === 0 ? (
        <p className="meta">No numeric values to chart.</p>
      ) : (
        <div className="table-wrap" style={{ position: "relative", padding: "var(--space-2)" }}>
          <svg viewBox={`0 0 ${W} ${H}`} width="100%" role="img" aria-labelledby={titleId} onMouseLeave={() => setHover(null)}>
            {yTicks.map((t) => (
              <g key={t}>
                <line x1={M.left} x2={W - M.right} y1={sy(t)} y2={sy(t)} stroke="var(--color-border)" strokeWidth={1} />
                <text x={M.left - 8} y={sy(t)} textAnchor="end" dominantBaseline="middle" fontSize={12} fill="var(--color-text-muted)">
                  {fmt(t)}
                </text>
              </g>
            ))}
            {data.map((d, i) =>
              i % labelEvery === 0 ? (
                <text key={`l${i}`} x={cx(i)} y={H - M.bottom + 16} textAnchor="end" fontSize={12} fill="var(--color-text-muted)"
                  transform={`rotate(-35 ${cx(i)} ${H - M.bottom + 16})`}>
                  {d.label.length > 16 ? `${d.label.slice(0, 15)}…` : d.label}
                </text>
              ) : null,
            )}
            {temporal ? (
              <polyline fill="none" stroke="var(--color-series-1)" strokeWidth={2} strokeLinejoin="round"
                points={data.map((d, i) => `${cx(i)},${sy(d.y)}`).join(" ")} />
            ) : (
              data.map((d, i) => {
                const top = sy(Math.max(d.y, 0));
                const bottom = sy(Math.min(d.y, 0));
                const r = Math.min(4, barW / 2, (bottom - top) / 2);
                const xl = cx(i) - barW / 2;
                // 4px rounded data end, square at the baseline.
                const path = d.y >= 0
                  ? `M${xl},${bottom} V${top + r} Q${xl},${top} ${xl + r},${top} H${xl + barW - r} Q${xl + barW},${top} ${xl + barW},${top + r} V${bottom} Z`
                  : `M${xl},${top} V${bottom - r} Q${xl},${bottom} ${xl + r},${bottom} H${xl + barW - r} Q${xl + barW},${bottom} ${xl + barW},${bottom - r} V${top} Z`;
                return <path key={i} d={path} fill="var(--color-series-1)" opacity={hover === null || hover === i ? 1 : 0.55} />;
              })
            )}
            <line x1={M.left} x2={W - M.right} y1={sy(Math.max(y0, Math.min(0, y1)))} y2={sy(Math.max(y0, Math.min(0, y1)))}
              stroke="var(--color-text-muted)" strokeWidth={1} />
            {h && temporal && (
              <>
                <line x1={cx(hover!)} x2={cx(hover!)} y1={M.top} y2={M.top + ih} stroke="var(--color-text-muted)" strokeWidth={1} />
                <circle cx={cx(hover!)} cy={sy(h.y)} r={5} fill="var(--color-series-1)" stroke="var(--color-surface)" strokeWidth={2} />
              </>
            )}
            {/* Hit targets: the full column, wider than the mark; focusable for keyboard users. */}
            {data.map((d, i) => (
              <rect key={`h${i}`} x={M.left + band * i} y={M.top} width={band} height={ih} fill="transparent" tabIndex={0}
                aria-label={`${d.label}: ${fmt(d.y)}`} onMouseEnter={() => setHover(i)} onFocus={() => setHover(i)}
                onBlur={() => setHover(null)} />
            ))}
          </svg>
          {h && (
            <div role="status" className="card" style={{
              position: "absolute", top: "var(--space-2)", left: `${(cx(hover!) / W) * 100}%`, transform: "translateX(-50%)",
              padding: "var(--space-2) var(--space-3)", pointerEvents: "none", whiteSpace: "nowrap",
            }}>
              <div className="meta">{h.label}</div>
              <strong>{fmt(h.y)}</strong> {y?.name}
            </div>
          )}
        </div>
      )}
      {dropped > 0 && (
        <p className="meta">
          Charting {data.length.toLocaleString()} of {rows.length.toLocaleString()} rows{temporal ? "" : ` (first ${MAX_BARS} categories)`}; rows
          without a number are left out. The table below has every row.
        </p>
      )}
    </section>
  );
}
