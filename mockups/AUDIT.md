# Design system audit: current web app (2026-11-27)

## Summary
**Components reviewed:** 9 (Button, TextField, SelectField, PageHeader, Card, Alert, EmptyState, Loading, Badge) plus 14 pages.
**Issues found:** 14 | **Score:** 46/100

The app works and is consistent with itself: no hard-coded colours in feature code, every page uses the shared components, and there are light and dark themes. But it is a minimal developer foundation, not a product design system. It has no brand layer, no icons, no layout system beyond one centred column, and too few components for a data product (no tabs, side navigation, data grid, split panes, command bar, toasts, dialogs, tooltips or empty-state illustrations).

## Naming consistency
| Issue | Where | Recommendation |
|---|---|---|
| Colour tokens mix role and state (`--color-accent-hover`) with no scale behind them | `tokens.css` | Three tiers: brand inputs, then derived ramps, then semantic roles (DTCG 2025.10 groups) |
| Type tokens are sizes only (`--text-sm`…`--text-xl`), with no weights or roles | `tokens.css` | Role tokens: `display`, `title`, `body`, `label`, `data`, `code`, each with size, weight, tracking and line height |
| Radius tokens exist (`--radius-sm/md`) but the brief is zero radius | `tokens.css`, 8 uses in `components.css` | A single `--radius: 0` token, and components that never round |

## Token coverage
| Category | Defined | Hard-coded values found |
|---|---|---|
| Colours | 16 roles plus 1 chart series | 0 in features (good); the accent is a fixed blue, with no tenant control |
| Spacing | 7-step 4px scale | 0 inline-style spacing; 8 `style={{…}}` uses, all chart geometry |
| Typography | 4 sizes, 1 family, 1 leading | Regular and semibold only; no thin weights, no numeric (tabular) style |
| Borders and radius | 2 radii, 1 shadow | Rounded corners throughout |
| Motion | Reduced-motion kill-switch only | No duration or easing tokens |
| Icons | **None** | 7 Unicode glyphs used as icons (arrows, a tick, a cross) |

## Component completeness
| Component | States | Variants | Docs | Score |
|---|---|---|---|---|
| Button | ⚠️ no loading or pressed state | primary, secondary | ❌ | 5/10 |
| TextField / SelectField | ✅ label, hint, error | one size | ❌ | 6/10 |
| Card | ✅ | one | ❌ | 5/10 |
| Badge | ⚠️ tone only | 4 tones | ❌ | 5/10 |
| Alert | ⚠️ error only | 1 | ❌ | 4/10 |
| Loading / EmptyState | ⚠️ text only | 1 | ❌ | 4/10 |
| Data table | ❌ a CSS class, not a component: no sorting, sticky header, density or column chooser | — | ❌ | 3/10 |
| Navigation | ❌ a top bar of links; no section navigation inside a project | — | ❌ | 2/10 |
| Missing entirely | tabs, side navigation, split pane, dialog, toast, tooltip, command bar, breadcrumbs, stepper, icon, avatar, progress, chart primitives | | | 0/10 |

## Experience issues (from the screenshots)
1. The project page is one 5,000px column of stacked cards. Research design, files, suggestions, activity, access and lifecycle all compete; there's no in-project navigation.
2. Primary actions aren't distinguished: "Delete …" sits next to everyday actions with the same weight.
3. Data is shown as text, not as data: the column profile has no distribution sparklines, and confidence is plain text.
4. The copilot answer is a long scroll; the plan, the SQL and the evidence aren't side by side, so checking claims means scrolling.
5. No product identity and no way for an institution to apply its own (logo, colour, type).

## Priority actions
1. **A brand layer (white-label contract):** one brand colour, a logo, a typeface and a density setting, from which every colour role is derived in OKLCH with guaranteed contrast. (See `DESIGN-SYSTEM.md`.)
2. **App shell and in-project navigation:** a persistent project rail or tabs, so the workspace is sections, not one long page.
3. **A custom icon set and the missing components:** data grid, tabs, split pane, dialog, toast, tooltip and command bar.
