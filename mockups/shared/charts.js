// Minimal SVG chart primitives for the mockups. Colours come from CSS classes
// (.s1 brand series, .s2 secondary series, .ax axis), so each direction styles them.
(function () {
  const sum = (a) => a.reduce((x, y) => x + y, 0);
  // Distribution sparkline as bars (profile rows). Square-ended bars, 1px gaps.
  function spark(values, w = 96, h = 24) {
    if (!values || !values.length) return `<svg width="${w}" height="${h}" aria-hidden="true"><line class="ax" x1="0" y1="${h - 0.5}" x2="${w}" y2="${h - 0.5}"/></svg>`;
    const max = Math.max(...values), bw = w / values.length;
    return `<svg width="${w}" height="${h}" viewBox="0 0 ${w} ${h}" aria-hidden="true">${values.map((v, i) => {
      const bh = Math.max(1, (v / max) * (h - 2));
      return `<rect class="s1" x="${(i * bw + 0.5).toFixed(1)}" y="${(h - bh).toFixed(1)}" width="${Math.max(1, bw - 1.5).toFixed(1)}" height="${bh.toFixed(1)}"/>`;
    }).join("")}</svg>`;
  }
  // Two overlaid distributions (analysis histogram) with labelled axis.
  function hist(edges, a, b, w = 560, h = 220, labels = ["Not mentored", "Mentored"]) {
    const pad = { l: 36, r: 8, t: 10, b: 28 }, iw = w - pad.l - pad.r, ih = h - pad.t - pad.b;
    const max = Math.max(...a, ...b), n = a.length, bw = iw / n;
    const y = (v) => pad.t + ih - (v / max) * ih;
    const ticks = [0, Math.round(max / 2), max];
    let s = `<svg viewBox="0 0 ${w} ${h}" width="100%" role="img" aria-label="Distribution of attendance rate by group: ${labels.join(" and ")}">`;
    s += ticks.map((t) => `<line class="grid" x1="${pad.l}" x2="${w - pad.r}" y1="${y(t)}" y2="${y(t)}"/><text class="tick" x="${pad.l - 6}" y="${y(t) + 4}" text-anchor="end">${t}</text>`).join("");
    for (let i = 0; i < n; i++) {
      const x = pad.l + i * bw;
      s += `<rect class="s2" x="${x + 2}" y="${y(a[i])}" width="${bw / 2 - 3}" height="${pad.t + ih - y(a[i])}"/>`;
      s += `<rect class="s1" x="${x + bw / 2 + 1}" y="${y(b[i])}" width="${bw / 2 - 3}" height="${pad.t + ih - y(b[i])}"/>`;
    }
    s += `<line class="ax" x1="${pad.l}" x2="${w - pad.r}" y1="${pad.t + ih}" y2="${pad.t + ih}"/>`;
    s += edges.map((e, i) => `<text class="tick" x="${pad.l + i * bw}" y="${h - 8}" text-anchor="${i === 0 ? "start" : i === edges.length - 1 ? "end" : "middle"}">${e}%</text>`).join("");
    return s + "</svg>";
  }
  // Horizontal comparison bars (group means), HTML so labels never collide.
  function meanBars(groups, unit = "%", min = 85, max = 95) {
    return `<div class="mbars">${groups.map(([name, n, v], i) => `<div class="mbar"><span class="mbar-l">${name}<small> n = ${n.toLocaleString()}</small></span>
      <span class="mbar-t"><span class="mbar-f ${i ? "s1bg" : "s2bg"}" style="width:${(((v - min) / (max - min)) * 100).toFixed(1)}%"></span></span><span class="mbar-v">${v}${unit}</span></div>`).join("")}</div>`;
  }
  // Workflow progress as four flat segments.
  function stages(progress) {
    const names = ["Collect", "Explore", "Analyse", "Report"];
    return `<span class="stages" role="img" aria-label="Progress: ${progress.map((p, i) => `${names[i]} ${Math.round(p * 100)}%`).join(", ")}">${progress.map((p) => `<span class="stg"><span style="width:${Math.round(p * 100)}%"></span></span>`).join("")}</span>`;
  }
  window.Charts = { spark, hist, meanBars, stages, sum };
})();
