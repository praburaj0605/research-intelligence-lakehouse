// "Facet" icon set, drawn from scratch for the Research Lakehouse mockups.
// Grid: 24 x 24, 2px safe margin. Only straight segments: circles are octagons,
// curves are 45-degree facets. Square caps, mitred joins, no fills. Stroke width
// comes from the --icon-stroke token, so each direction sets its own weight.
// License: part of this repository.
(function () {
  const P = {
    home: "M3 11 L12 3 L21 11 M5 9.5 V21 H19 V9.5 M10 21 V15 H14 V21",
    projects: "M3 7 H9 L11 9 H21 V20 H3 Z M3 12 H21",
    files: "M7 3 H15 L19 7 V17 H7 Z M15 3 V7 H19 M4 6 V21 H16",
    table: "M3 4 H21 V20 H3 Z M3 9 H21 M3 14.5 H21 M9 4 V20",
    columns: "M3 4 H21 V20 H3 Z M9 4 V20 M15 4 V20",
    lake: "M5 5 L8 3 H16 L19 5 V19 L16 21 H8 L5 19 Z M5 5 L8 7 H16 L19 5 M5 12 L8 14 H16 L19 12",
    upload: "M12 16 V4 M7 9 L12 4 L17 9 M4 15 V20 H20 V15",
    download: "M12 4 V16 M7 11 L12 16 L17 11 M4 15 V20 H20 V15",
    search: "M7.8 4.5 H13.2 L17 8.3 V12.7 L13.2 16.5 H7.8 L4 12.7 V8.3 Z M15.8 15.8 L21 21",
    copilot: "M12 2.5 L14 10 L21.5 12 L14 14 L12 21.5 L10 14 L2.5 12 L10 10 Z M18.5 3.5 H20.5 V5.5 H18.5 Z",
    analysis: "M4 3 V20 H21 M8 17 V12 M12 17 V7 M16 17 V10 M20 17 V5",
    trend: "M3 3 V21 H21 M6 16 L10 11 L13 14 L19 6 M15 6 H19 V10",
    histogram: "M3 21 H21 M5 21 V15 H8 V21 M8 21 V9 H11 V21 M11 21 V5 H14 V21 M14 21 V12 H17 V21 M17 21 V17 H20 V21",
    report: "M5 3 H15 L19 7 V21 H5 Z M15 3 V7 H19 M8 11 H16 M8 14.5 H16 M8 18 H13",
    settings: "M4 6 H20 M4 12 H20 M4 18 H20 M9 3.5 V8.5 M15 9.5 V14.5 M7 15.5 V20.5",
    audit: "M12 3 L20 6 V12 L12 21 L4 12 V6 Z M8.5 12 L11 14.5 L15.5 9.5",
    user: "M12 3 L15.5 6.5 L12 10 L8.5 6.5 Z M5 21 V17 L8 13 H16 L19 17 V21",
    users: "M10 3 L13.5 6.5 L10 10 L6.5 6.5 Z M3 21 V17 L6 13 H14 L17 17 V21 M15 3.5 L18 6.5 L16 8.5 M18 13 L21 16.5 V21",
    join: "M3 4 H10 V11 H3 Z M14 13 H21 V20 H14 Z M10 7.5 H17.5 V13",
    tag: "M3 3 H12 L21 12 L12 21 L3 12 Z M7 7 H9 V9 H7 Z",
    check: "M4 12.5 L9.5 18 L20 6",
    close: "M5 5 L19 19 M19 5 L5 19",
    warning: "M12 3 L22 20 H2 Z M12 9 V14 M12 16.5 V18",
    info: "M4 4 H20 V20 H4 Z M12 10 V17 M12 7 V8",
    arrowRight: "M4 12 H20 M14 6 L20 12 L14 18",
    arrowLeft: "M20 12 H4 M10 6 L4 12 L10 18",
    chevronDown: "M6 9 L12 15 L18 9",
    chevronRight: "M9 6 L15 12 L9 18",
    plus: "M12 4 V20 M4 12 H20",
    more: "M5 11 H7 V13 H5 Z M11 11 H13 V13 H11 Z M17 11 H19 V13 H17 Z",
    lock: "M5 10 H19 V21 H5 Z M8 10 V6 L10 3 H14 L16 6 V10 M12 14 V17",
    eye: "M2 12 L7 6 H17 L22 12 L17 18 H7 Z M12 9 L15 12 L12 15 L9 12 Z",
    filter: "M3 4 H21 L14 12 V20 L10 18 V12 Z",
    date: "M3 5 H21 V21 H3 Z M3 9 H21 M8 3 V7 M16 3 V7 M7 13 H9 M11 13 H13 M15 13 H17 M7 17 H9 M11 17 H13",
    identifier: "M9 3 L7 21 M17 3 L15 21 M4 8 H21 M3 16 H20",
    measure: "M3 15 L15 3 L21 9 L9 21 Z M7 11 L9 13 M10 8 L12 10 M13 5 L15 7 M4.5 13.5 L6 15",
    contact: "M3 5 H21 V19 H3 Z M3 5 L12 13 L21 5",
    flag: "M5 21 V3 M5 4 H18 L15 8.5 L18 13 H5",
    text: "M4 6 H14 M9 6 V19 M15 11 H21 M18 11 V19",
    category: "M4 4 H10 V10 H4 Z M14 4 H20 V10 H14 Z M4 14 H10 V20 H4 Z M14 17 H20",
    code: "M8 6 L3 12 L8 18 M16 6 L21 12 L16 18 M14 4 L10 20",
    run: "M6 4 L19 12 L6 20 Z",
    history: "M8.3 3 H15.7 L21 8.3 V15.7 L15.7 21 H8.3 L3 15.7 V8.3 Z M12 7 V12 L15.5 14",
    bell: "M6 17 V10 L9 5 H15 L18 10 V17 L20 19 H4 Z M10 21 H14",
    command: "M9 6 H6 V9 H9 Z M15 6 H18 V9 H15 Z M9 15 H6 V18 H9 Z M15 15 H18 V18 H15 Z M9 9 H15 V15 H9 Z",
    layers: "M12 3 L21 8 L12 13 L3 8 Z M3 12.5 L12 17.5 L21 12.5 M3 16.5 L12 21.5 L21 16.5",
    external: "M14 4 H20 V10 M20 4 L11 13 M18 14 V20 H4 V6 H10",
    grid: "M3 3 H10 V10 H3 Z M14 3 H21 V10 H14 Z M3 14 H10 V21 H3 Z M14 14 H21 V21 H14 Z",
    brand: "M12 2 L22 12 L12 22 L2 12 Z M12 2 V22 M2 12 H22",
    contrast: "M4 4 H20 V20 H4 Z M4 20 L20 4 M9 20 L20 9 M14 20 L20 14",
    link: "M10 14 L14 10 M8 11 L5 14 L10 19 L13 16 M16 13 L19 10 L14 5 L11 8",
    sort: "M7 4 V20 M3 8 L7 4 L11 8 M17 20 V4 M13 16 L17 20 L21 16",
    hypothesis: "M9 3 H15 M10 3 V9 L4 20 H20 L14 9 V3 M7 15 H17",
    milestone: "M12 2 L22 12 L12 22 L2 12 Z M12 7 L17 12 L12 17 L7 12 Z",
    evidence: "M4 3 H14 L18 7 V11 M4 3 V21 H11 M14 3 V7 H18 M15 14 L17 16 L21 12 M7 10 H13 M7 14 H10",
    sliders: "M5 4 V20 M12 4 V20 M19 4 V20 M3 15 H7 M10 8 H14 M17 13 H21",
    logout: "M10 4 H4 V20 H10 M15 7 L20 12 L15 17 M20 12 H9",
    expand: "M4 10 V4 H10 M14 4 H20 V10 M20 14 V20 H14 M10 20 H4 V14",
    pin: "M9 3 H15 L14 9 L18 13 H6 L10 9 Z M12 13 V21",
    archive: "M3 4 H21 V8 H3 Z M5 8 V20 H19 V8 M10 12 H14",
    sun: "M9 7 H15 L17 9 V15 L15 17 H9 L7 15 V9 Z M12 2 V4 M12 20 V22 M2 12 H4 M20 12 H22 M4.9 4.9 L6.3 6.3 M17.7 17.7 L19.1 19.1 M4.9 19.1 L6.3 17.7 M17.7 6.3 L19.1 4.9",
    moon: "M14 3 L9 5 L6 9 V15 L9 19 L14 21 L19 19 L21 16 L16 15 L13 12 L12 8 Z",
  };
  const ROLE_ICON = { identifier: "identifier", date: "date", measure: "measure", category: "category", flag: "flag", contact: "contact", text: "text", other: "more" };
  function icon(name, opts = {}) {
    const d = P[name] || P.more;
    const size = opts.size || 20;
    const label = opts.label ? ` role="img" aria-label="${opts.label}"` : ' aria-hidden="true"';
    return `<svg class="i ${opts.cls || ""}" width="${size}" height="${size}" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-linecap="square" stroke-linejoin="miter" stroke-miterlimit="10"${label}><path d="${d}"/></svg>`;
  }
  window.Facet = { icon, names: Object.keys(P), roleIcon: (r) => icon(ROLE_ICON[r] || "more") };
})();
