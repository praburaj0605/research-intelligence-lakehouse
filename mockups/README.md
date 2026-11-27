# UI mockups: five directions

Clickable, self-contained HTML mockups for the next Research Lakehouse interface. They are proposals, not production code: nothing here is imported by `apps/web`.

## Open them
They are static files and need no build. Serve the folder (browsers block some features on `file://`):

```sh
cd mockups && python3 -m http.server 8080
# then open http://localhost:8080/
```

Start at `index.html`. Every mockup has a **Brand this app** button: pick a preset institution, or type a name, choose any colour, upload a logo, switch typeface, theme, body weight and density. The choice is remembered and carries across all five directions. For a shareable branded preview, add `?brand=<preset>&theme=dark`, where the presets are `northfield`, `helix`, `ardent`, `marigold`, `basalt` and `orchid`.

## What is here
| Path | What |
|---|---|
| `index.html` | Gallery of the five directions with screenshots |
| `01-ledger/` … `05-monolith/` | The five mockups, six screens each (`#projects`, `#workspace`, `#dataset`, `#copilot`, `#analysis`, `#brand`) |
| `AUDIT.md` | Design-system audit of the current web app |
| `RESEARCH.md` | Standards and trends behind the decisions, with sources |
| `DESIGN-SYSTEM.md` | Brand contract, tokens, icons, components, the five directions compared |
| `tokens/brand.tokens.json` | The white-label contract in W3C Design Tokens format (2025.10) |
| `shared/brand.css`, `shared/brand.js` | White-label engine: one colour → every role, with contrast guaranteed |
| `shared/icons.js`, `icons.html` | The Facet icon set (62 icons, drawn for this product) and its specimen sheet |
| `shared/charts.js` | Small SVG chart primitives used by the mockups |
| `shared/data.js` | Sample content (made up) |
| `fonts/`, `shared/fonts.css` | Self-hosted typefaces (SIL OFL 1.1, licences included) |
| `tests/contrast-sweep.html` | Measures brand-derived contrast for 600 random colours per theme |
| `screens/` | Screenshots of every screen, desktop and phone |

## How they were checked
- **Accessibility:** axe-core with WCAG 2.0, 2.1 and 2.2 A and AA rules on all 30 screens: 0 violations.
- **Responsive:** no horizontal overflow at 390px on any screen.
- **Contrast:** worst case across 1,200 random brand colours: 5.8:1 for brand text and 4.58:1 for text on brand fills.
- **Fonts:** thin weights confirmed loaded in each direction.

## Next step
Choose a direction, or a combination (for example Ledger as the shell, Console for data and query, Atlas for reports). Then the chosen one is rebuilt into `apps/web/src/design-system` as tokens and React components, screen by screen, behind the existing tests.
