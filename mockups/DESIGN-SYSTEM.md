# Research Lakehouse design system (proposal)

This system replaces the minimal foundation in `apps/web/src/design-system` (see `AUDIT.md`). Five visual directions share one brand contract, one icon set and one set of component rules; they differ in layout grammar, typeface and how loudly the brand speaks.

## 1. White-label brand contract

An organisation supplies **one file**, `tokens/brand.tokens.json` (W3C Design Tokens Format 2025.10). It sets:

| Token | Type | Default | Notes |
|---|---|---|---|
| `brand.name` | string | Northfield University | Shell, sign-in, report covers |
| `brand.color` | color | `#2b59c3` | **Any** colour; see derivation below |
| `brand.logo` | asset | none (initials) | SVG or PNG on a white square |
| `brand.fontFamily` | fontFamily | per direction | Needs weights 200, 300 and 400; self-hosted |
| `brand.weightBody` | fontWeight | 300 | 300 thin or 400 comfortable; users can raise it |
| `brand.density` | number | 1 | 1 comfortable, 0.8 compact (vertical padding only) |

Everything else is derived at runtime in CSS (`shared/brand.css`). There are no per-brand palettes to maintain:

| Role | Light theme | Dark theme | Guarantee |
|---|---|---|---|
| `--brand-fill` | the brand colour | the brand colour | Fills, planes, primary buttons |
| `--on-brand` | white or black, picked on WCAG relative luminance (switch at Y = 0.179) | same | Text on fills ≥ 4.58:1 for **any** colour |
| `--brand-ink` | brand with OKLCH L ≤ 0.46 | L ≥ 0.80, chroma ≤ 0.13 | Links, focus rings, brand text ≥ 4.5:1 on the page |
| `--brand-tint`, `--brand-tint-2` | L 0.965 / 0.92, low chroma | L 0.25 / 0.31 | Selected rows, washes |
| `--brand-line` | L 0.80 | L 0.45 | Brand-tinted rules |
| `--brand-chart`, `--brand-chart-2` | L 0.50–0.62, chroma ≥ 0.12 | L 0.66–0.76 | Data series (non-text, ≥ 3:1) |

**Verified:** `tests/contrast-sweep.html` derives the roles for 600 random brand colours per theme and measures them. The worst cases are 5.8:1 for brand text and 4.58:1 for text on brand fills, with zero failures. The brand panel in every mockup shows the measured ratios live for the current brand.

**Not brandable, on purpose:** radius (always 0), status colours (success, danger; they must stay recognisable), the focus-ring geometry, and the type scale.

## 2. Shape and space

- **Radius 0 everywhere.** It is enforced globally (`border-radius: 0 !important`), including focus rings and form controls.
- 1px rules carry structure instead of shadows. Shadows are used only for floating layers (drawer, menus).
- 4px spacing scale (`space.1`–`space.7`). Density scales vertical padding only, never targets below 24px (WCAG 2.5.8).
- Targets: 32–40px desktop controls; 44–48px at touch widths.

## 3. Type

Thin by design, safe by rule (see `RESEARCH.md`, "Thin type, done safely").

| Role | Weight | Size | Use |
|---|---|---|---|
| Display / figures | 200 | 32–96px | Page titles, key numbers |
| Title | 300 | 18–28px | Section titles |
| Body / data | `brand.weightBody` (300) | 15–16px | Text, table cells; tabular figures |
| Label | 400 | 12–13px | Column headers, meta |
| Code | 300 mono | 12.5–13px | SQL, hashes |

All typefaces are **self-hosted** (`fonts/`, SIL OFL 1.1; licences included), so the product makes no third-party font requests. That matters for institutional privacy reviews and for the app's content security policy.

| Direction | Display / body | Mono |
|---|---|---|
| 1 Ledger | Hanken Grotesk 200–500 | system mono |
| 2 Console | IBM Plex Sans 200–500 | IBM Plex Mono 300–400 |
| 3 Atlas | Newsreader 200–300 (+ italic) over Figtree 300–500 | system mono |
| 4 Blueprint | Space Grotesk 300–500 | JetBrains Mono 200–400 |
| 5 Monolith | Jost 200–500 | system mono |
| Brand override options | Inter Tight, Work Sans, Public Sans, Raleway | |

## 4. Icons: the Facet set

`shared/icons.js` holds 62 icons drawn for this product, not taken from a library.

- **Grid** 24 × 24 with a 2px safe margin. **Only straight segments:** circles become octagons (search, history), curves become 45° facets. Square caps, mitred joins, no fills, so every icon reads as sharp-edged as the components.
- **Stroke is a token** (`--icon-stroke`): 1 in Blueprint, 1.25 in Ledger, Atlas and Monolith, 1.5 in Console. One drawing serves five weights.
- **Semantic icons** for column meanings (identifier `#`, date grid, measure ruler, category tiles, contact envelope, flag, text), shared with the profile and the suggestions.
- **Accessibility:** decorative by default (`aria-hidden`); pass `label` for a standalone icon (`role="img"`).

## 5. Components (shared rules)

| Component | Variants | States | Accessibility |
|---|---|---|---|
| Button | primary (brand fill), secondary (rule), quiet | hover, focus (2px brand-ink outline, 2px offset), disabled, pending label | Native `<button>`; verb-first labels, unique per row ("Accept students.weight_kg") |
| Status tag | neutral, ok, bad, brand | — | Text always present; colour is never the only signal |
| Confidence meter | bar, segmented (Console), dimension (Blueprint) | — | Percentage printed beside it |
| Data table | dense (Console), editorial (Atlas), ruled (Ledger) | selected row (brand tint), hover | `<table>` with `<th scope>`; scroll containers focusable |
| Suggestion card | join, column meaning | proposed (accept, reject, correct), decided (undo) | Evidence listed in words; no values shown |
| Claim row | checked, not checked | — | "Not checked" is text plus icon, not colour alone |
| Brand panel and drawer | — | open or closed (closed is `visibility:hidden`) | Escape closes; focus returns to the trigger |

## 6. The five directions

| | Layout grammar | Best for | Brand loudness |
|---|---|---|---|
| **1 Ledger** | Text rail + 12-column hairline grid, very large thin figures | A general-purpose default; institutions with formal identities | Quiet: one accent rule and the primary action |
| **2 Console** | IDE: activity bar, explorer tree, tabs, inspector, status bar; dark-first | Power users and data teams who live in the tool all day | Medium: status bar and selection |
| **3 Atlas** | Research paper: contents, reading measure, margin notes, numbered figures and footnoted claims | Academic researchers; narrative, report-heavy work | Quiet: references, margin notes, abstract rule |
| **4 Blueprint** | Technical drawing: lineage canvas (files → tables → runs → report), title block, dimension lines | Showing provenance and reproducibility; audit-minded teams | Medium: the drawing ink |
| **5 Monolith** | Bauhaus colour fields: mosaic tiles, workflow stage bands, huge numerals | Executive summaries, onboarding, institutions with bold brands | Loud: full brand planes |

They can also combine: for example Ledger as the default shell, Console as a "pro mode" for the query and data areas, and Atlas for reports.

## 7. Verification of the mockups
- **axe-core (WCAG 2.0, 2.1 and 2.2, levels A and AA):** 0 violations on all 30 screens (light; Console in dark).
- **Layout:** no horizontal overflow at a 390px phone width on any screen.
- **Contrast:** brand-derived colours measured per preset and across 1,200 random colours (above).
- **Fonts:** confirmed loaded per direction (thin weights 200 and 300 in use).
