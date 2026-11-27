# UI/UX standards and trends that shape these mockups (November 2026)

What we took from current standards and practice, and how each mockup applies it. The sources are listed at the end.

## Standards we must meet
| Standard | What it requires | How the mockups apply it |
|---|---|---|
| **WCAG 2.2 AA** (W3C Recommendation, Oct 2023) | Adds nine criteria to 2.1, among them Focus Not Obscured (2.4.11), Target Size Minimum, 24×24 CSS px (2.5.8), Dragging Movements (2.5.7), Consistent Help (3.2.6), Redundant Entry (3.3.7) and Accessible Authentication (3.3.8). Body text contrast stays 4.5:1. | Every control is ≥ 32px tall (44px on touch); focus is a 2px outline offset from the element plus a 1px inner ring, never hidden under sticky bars; nothing needs dragging; help sits in the same place on every screen. |
| **Design Tokens Format Module 2025.10** (W3C Community Group, first stable version, Oct 2025) | One JSON format for tokens that tools exchange (`$value`, `$type`, groups, aliases), plus a resolver module for themes. | The brand contract ships as `tokens/brand.tokens.json` in DTCG format; each organisation edits one file, and the app derives the rest. |
| **APCA / WCAG 3 draft guidance** on font weight | Perceived contrast depends on weight and size: thin strokes need more contrast or more size. Light weights are fine for headings and short passages but risky for long body text. | See "Thin type, done safely" below. |

## Trends that matter for a research data product
1. **Calm, dense, workflow-first.** B2B products are moving from feature-first pages to workflow-first structure, with minimal chrome and more information density for expert users. This matches researchers who live in tables. → Every mockup is organised around the research workflow (collect → explore → analyse → report), not around features.
2. **Dark-first data workbenches.** Dashboards are shifting away from card-heavy white UIs toward minimal chrome and dark-first designs. → Direction 2 (Console) is dark-first; all five have light and dark.
3. **Customisation and white-label are now expected.** Custom UI and dashboards moved from a differentiator to a requirement in B2B SaaS. → A brand contract that every direction obeys, with a live brand switcher in every mockup.
4. **OKLCH as the colour space for theming.** OKLCH is now the de facto space for palette generation (Tailwind v4, Radix and most modern tooling). One brand colour re-derives the whole system, and contrast can be checked when tokens are generated. → Every colour role is computed from `--brand` with CSS relative colour syntax (`oklch(from var(--brand) …)`), with lightness clamped so text and focus colours always pass.
5. **AI with verifiable output.** Trust is the biggest hurdle for AI features; citations and visible action plans are the patterns that help. But a citation only helps if it's real: users rarely click through, so a confident citation can create undeserved trust. → The copilot screens show the plan for approval first, then each claim with a "checked" or "not checked" state tied to concrete evidence (the query result hash or the statistics run), never a bare link. Confidence is shown as a band that changes behaviour (low confidence asks for review), following the "confidence bands" copilot pattern.
6. **Sharp, flat and typographic.** Hairline rules, zero radius, flat colour fields and strong grids (Swiss / technical-drawing traditions) suit dense data and read as precise. → All five directions use zero radius and 1px rules, and draw hierarchy from type, space and colour fields instead of shadows and rounded cards.

## Thin type, done safely
The brief asks for thin fonts. Research is consistent that very light weights hurt legibility in body text, especially at small sizes. The system therefore treats weight as a token with these rules:

| Role | Weight | Size | Contrast target |
|---|---|---|---|
| Display, big numbers | 200 | ≥ 28px | ≥ 4.5:1 (comfortably above the 3:1 for large text) |
| Titles | 300 | 18–24px | ≥ 4.5:1 |
| Body and data | 300 (thin families with sturdy hinting) | 15–16px | ≥ 7:1: body ink is near-black or near-white, never mid-grey |
| Labels, small meta | 400 | 12–13px | ≥ 4.5:1 |

`--weight-body` is part of the brand contract, so an organisation (or a user's "comfortable reading" setting) can raise body text to 400 without touching anything else.

## Sources
- W3C WAI, What's New in WCAG 2.2: https://www.w3.org/WAI/standards-guidelines/wcag/new-in-22/
- W3C Design Tokens CG, first stable specification (2025.10): https://www.w3.org/community/design-tokens/2025/10/28/design-tokens-specification-reaches-first-stable-version/ and https://www.designtokens.org/tr/2025.10/
- W3C WCAG 3 draft, visual contrast of text (APCA, weight and size): https://www.w3.org/WAI/GL/WCAG3/2022/how-tos/visual-contrast-of-text
- Penn State Accessibility, Beware light weight fonts: https://accessibility.psu.edu/2021/10/beware-light-weight-fonts
- UX Studio, B2B SaaS design trends (July 2026): https://uxstudioteam.com/ux-blog/b2b-saas-design-trends
- SaaS dashboard design trends in 2026: https://dev.to/thekitbase/saas-dashboard-design-trends-in-2026-with-examples-121m
- The shift to custom UI dashboards in B2B SaaS: https://dev.to/fan-song/the-shift-to-custom-ui-dashboards-in-b2b-saas-market-trends-whats-winning-2026-4dja
- A guide to colour palettes (OKLCH in modern tooling): https://hexdocs.pm/color/palettes.md
- Telerik, AI UX patterns for user trust: https://www.telerik.com/blogs/ai-ux-patterns-user-trust
- Nielsen Norman Group, Explainable AI in chat interfaces: https://nngroup.com/articles/explainable-ai/
- IEEE Computer Society, Copilot ergonomics: https://www.computer.org/publications/tech-news/community-voices/copilot-ergonomics-ui-patterns
