//! PDF export of a report (TD-067): the same content as the HTML export, laid
//! out on A4 pages, as PDF/A-2b (self-contained, fonts embedded) for
//! archiving with ethics boards, journals and institutional repositories.
//!
//! Pure Rust (`krilla`): text is shaped and subset with IBM Plex Sans, the
//! charts are the same server-drawn SVG as in the HTML export, and nothing
//! in the report is interpreted (no HTML, scripts or links).

use crate::render::{ResultTable, assumptions, header, key_results, num, svg, tables};
use crate::{DocBlock, Document};
use krilla::color::rgb;
use krilla::configure::{Archival, ConfigurationBuilder};
use krilla::geom::{PathBuilder, Point, Size};
use krilla::metadata::{DateTime, Metadata};
use krilla::page::PageSettings;
use krilla::paint::{Fill, Stroke};
use krilla::surface::Surface;
use krilla::text::{Font, TextDirection};
use krilla::{Document as Pdf, SerializeSettings};
use krilla_svg::{SurfaceExt, SvgSettings};
use skrifa::MetadataProvider;
use skrifa::instance::{LocationRef, Size as FontSize};
use std::sync::{Arc, OnceLock};

static REGULAR: &[u8] = include_bytes!("../fonts/IBMPlexSans-Regular.ttf");
static MEDIUM: &[u8] = include_bytes!("../fonts/IBMPlexSans-Medium.ttf");

const PAGE_W: f32 = 595.28;
const PAGE_H: f32 = 841.89;
const MARGIN: f32 = 56.0;
const CONTENT_W: f32 = PAGE_W - 2.0 * MARGIN;
const BOTTOM: f32 = PAGE_H - MARGIN;

/// What the report is laid out from: the content of the HTML export, in order.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum El {
    Title(String),
    Meta(String),
    H2(String),
    H3(String),
    Para(String),
    Code(String),
    Bullet(String),
    Table {
        caption: String,
        head: Vec<String>,
        rows: Vec<Vec<String>>,
    },
    Figure {
        svg: String,
        caption: String,
    },
}

pub(crate) fn elements(doc: &Document, sha: Option<&str>) -> Vec<El> {
    let mut o = vec![El::Title(doc.title.clone()), El::Meta(header(doc, sha))];
    let para = |o: &mut Vec<El>, s: &str| {
        for p in s.split("\n\n").map(str::trim).filter(|p| !p.is_empty()) {
            o.push(El::Para(p.to_string()));
        }
    };
    for b in &doc.blocks {
        match b {
            DocBlock::Text { heading, body } => {
                if !heading.is_empty() {
                    o.push(El::H2(heading.clone()));
                }
                para(&mut o, body);
            }
            DocBlock::Stats {
                evidence,
                note,
                table,
                result,
                ..
            } => {
                o.push(El::H3(format!(
                    "[{evidence}] {} — {table}",
                    result["method"].as_str().unwrap_or("Analysis")
                )));
                para(&mut o, note);
                para(&mut o, result["summary"].as_str().unwrap_or(""));
                let k = key_results(result)
                    .into_iter()
                    .map(|(a, b)| vec![a, b])
                    .collect();
                o.push(El::Table {
                    caption: "Key results".into(),
                    head: vec!["Result".into(), "Value".into()],
                    rows: k,
                });
                let a = assumptions(result);
                if !a.is_empty() {
                    o.push(El::Table {
                        caption: "Assumption checks".into(),
                        head: ["Assumption", "Test", "Result", "Note"]
                            .map(String::from)
                            .to_vec(),
                        rows: a.into_iter().map(|r| r.to_vec()).collect(),
                    });
                }
                for (name, cols, rows, total) in tables(result) as Vec<ResultTable> {
                    let caption = if total > rows.len() {
                        format!("{name} (first {} of {total} rows)", rows.len())
                    } else {
                        name
                    };
                    o.push(El::Table {
                        caption,
                        head: cols,
                        rows,
                    });
                }
                for f in result["figures"].as_array().into_iter().flatten() {
                    if let Some(s) = svg(f) {
                        let caption = format!(
                            "{} · source: {table} [{evidence}]",
                            f["title"].as_str().unwrap_or("")
                        );
                        o.push(El::Figure { svg: s, caption });
                    }
                }
            }
            DocBlock::Query {
                evidence,
                note,
                sql,
                row_count,
                truncated,
                columns,
                preview,
            } => {
                o.push(El::H3(format!("[{evidence}] SQL query")));
                para(&mut o, note);
                o.push(El::Code(sql.clone()));
                let cut = if *truncated == Some(true) {
                    ", truncated at the row limit"
                } else {
                    ""
                };
                o.push(El::Meta(format!("{} row(s){cut}.", row_count.unwrap_or(0))));
                if !preview.is_empty() && !columns.is_empty() {
                    let rows = preview
                        .iter()
                        .map(|r| r.iter().map(num).collect())
                        .collect();
                    o.push(El::Table {
                        caption: "First rows".into(),
                        head: columns.clone(),
                        rows,
                    });
                }
            }
            DocBlock::Copilot {
                evidence,
                note,
                question,
                answer,
            } => {
                o.push(El::H3(format!("[{evidence}] Copilot: {question}")));
                para(&mut o, note);
                para(&mut o, answer["summary"].as_str().unwrap_or(""));
                for c in answer["claims"].as_array().into_iter().flatten() {
                    let mark = if c["verified"] == true {
                        "checked"
                    } else {
                        "not checked"
                    };
                    o.push(El::Bullet(format!(
                        "[{mark}] {}",
                        c["text"].as_str().unwrap_or("")
                    )));
                }
            }
            DocBlock::Missing { reason, .. } => o.push(El::Para(reason.clone())),
        }
    }
    if !doc.methods.is_empty() {
        o.push(El::H2("Methods".into()));
        o.extend(doc.methods.iter().map(|m| El::Bullet(m.clone())));
    }
    if !doc.data_versions.is_empty() {
        o.push(El::H2("Data versions".into()));
        let rows = doc
            .data_versions
            .iter()
            .map(|(t, s)| vec![t.clone(), s.clone()])
            .collect();
        o.push(El::Table {
            caption: "Tables and snapshots read".into(),
            head: vec!["Table".into(), "Snapshot".into()],
            rows,
        });
    }
    if !doc.caveats.is_empty() {
        o.push(El::H2("Caveats and limitations".into()));
        o.extend(doc.caveats.iter().map(|c| El::Bullet(c.clone())));
    }
    if !doc.evidence.is_empty() {
        o.push(El::H2("Evidence".into()));
        let rows = doc
            .evidence
            .iter()
            .map(|e| {
                let data = e
                    .snapshots
                    .iter()
                    .map(|(t, s)| format!("{t} @ {s}"))
                    .collect::<Vec<_>>()
                    .join(", ");
                let hashes = [
                    e.sql_sha256.as_deref().map(|h| format!("SQL {h}")),
                    e.output_sha256.as_deref().map(|h| format!("output {h}")),
                ]
                .into_iter()
                .flatten()
                .collect::<Vec<_>>()
                .join("; ");
                vec![
                    e.id.clone(),
                    e.label.clone(),
                    format!("{} · {data}", e.ref_id),
                    hashes,
                ]
            })
            .collect();
        o.push(El::Table {
            caption: String::new(),
            head: ["Id", "What", "Run and data", "SHA-256"]
                .map(String::from)
                .to_vec(),
            rows,
        });
    }
    o
}

/// Width of `s` at `size` points (advances; kerning is small and ignored, with margin left for it).
fn text_width(font: &[u8], s: &str, size: f32) -> f32 {
    let Ok(f) = skrifa::FontRef::new(font) else {
        return 0.0;
    };
    let charmap = f.charmap();
    let m = f.glyph_metrics(FontSize::new(size), LocationRef::default());
    s.chars()
        .map(|c| {
            charmap
                .map(c)
                .and_then(|g| m.advance_width(g))
                .unwrap_or(size * 0.5)
        })
        .sum()
}

/// One line without control characters (names and values come from people and data).
fn clean(s: &str) -> String {
    s.chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect()
}

/// Break `s` into lines no wider than `width`. Words longer than a line (hashes,
/// identifiers) are cut where they overflow.
pub(crate) fn wrap(font: &[u8], s: &str, size: f32, width: f32) -> Vec<String> {
    let fits = |t: &str| text_width(font, t, size) <= width * 0.98;
    let mut lines = Vec::new();
    for raw in s.split('\n') {
        let mut line = String::new();
        for word in clean(raw).split(' ').filter(|w| !w.is_empty()) {
            let candidate = if line.is_empty() {
                word.to_string()
            } else {
                format!("{line} {word}")
            };
            if fits(&candidate) {
                line = candidate;
                continue;
            }
            if !line.is_empty() {
                lines.push(std::mem::take(&mut line));
            }
            // The word alone: cut it if it is wider than the line.
            let mut piece = String::new();
            for c in word.chars() {
                piece.push(c);
                if !fits(&piece) {
                    piece.pop();
                    lines.push(std::mem::take(&mut piece));
                    piece.push(c);
                }
            }
            line = piece;
        }
        lines.push(line);
    }
    lines
}

struct Fonts {
    regular: Font,
    medium: Font,
}

fn fonts() -> &'static Fonts {
    static FONTS: OnceLock<Fonts> = OnceLock::new();
    FONTS.get_or_init(|| Fonts {
        regular: Font::new(REGULAR.into(), 0).expect("bundled font"),
        medium: Font::new(MEDIUM.into(), 0).expect("bundled font"),
    })
}

fn svg_options() -> usvg::Options<'static> {
    let mut db = usvg::fontdb::Database::new();
    db.load_font_data(REGULAR.to_vec());
    db.load_font_data(MEDIUM.to_vec());
    usvg::Options {
        font_family: "IBM Plex Sans".into(),
        fontdb: Arc::new(db),
        ..Default::default()
    }
}

const INK: (u8, u8, u8) = (0x1d, 0x23, 0x2b);
const MUTED: (u8, u8, u8) = (0x5b, 0x64, 0x70);
const RULE: (u8, u8, u8) = (0xd9, 0xdd, 0xe3);

fn fill(c: (u8, u8, u8)) -> Fill {
    Fill {
        paint: rgb::Color::new(c.0, c.1, c.2).into(),
        ..Fill::default()
    }
}

/// Lays elements out page by page.
struct Writer {
    pages: Vec<Vec<Draw>>,
    y: f32,
}

/// What a page holds, drawn once the layout is done (so footers can count pages).
enum Draw {
    Text {
        x: f32,
        y: f32,
        size: f32,
        medium: bool,
        color: (u8, u8, u8),
        text: String,
    },
    Line {
        x1: f32,
        y1: f32,
        x2: f32,
        y2: f32,
    },
    Svg {
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        tree: Box<usvg::Tree>,
    },
}

impl Writer {
    fn page(&mut self) -> &mut Vec<Draw> {
        if self.pages.is_empty() {
            self.pages.push(Vec::new());
        }
        self.pages.last_mut().expect("a page")
    }

    fn new_page(&mut self) {
        self.pages.push(Vec::new());
        self.y = MARGIN;
    }

    /// Room for `h` more points, or a new page.
    fn need(&mut self, h: f32) {
        if self.y + h > BOTTOM && self.y > MARGIN {
            self.new_page();
        }
    }

    fn lines(
        &mut self,
        text: &str,
        size: f32,
        medium: bool,
        color: (u8, u8, u8),
        x: f32,
        width: f32,
    ) {
        let font = if medium { MEDIUM } else { REGULAR };
        let lh = size * 1.4;
        for line in wrap(font, text, size, width) {
            self.need(lh);
            self.y += lh;
            let y = self.y - size * 0.3;
            self.page().push(Draw::Text {
                x,
                y,
                size,
                medium,
                color,
                text: line,
            });
        }
    }

    fn table(&mut self, caption: &str, head: &[String], rows: &[Vec<String>]) {
        let n = head.len().max(1);
        let size = if n > 4 { 7.5 } else { 8.5 };
        // Columns share the width in proportion to their longest content, each at least a little.
        let natural: Vec<f32> = (0..n)
            .map(|i| {
                std::iter::once(head.get(i))
                    .chain(rows.iter().map(|r| r.get(i)))
                    .flatten()
                    .map(|c| text_width(REGULAR, &clean(c), size).min(220.0))
                    .fold(24.0, f32::max)
            })
            .collect();
        let pad = 4.0;
        // Each column at least as wide as its longest word (up to a limit), so
        // short words are never cut; the rest of the width goes by content.
        let word_min: Vec<f32> = (0..n)
            .map(|i| {
                std::iter::once(head.get(i))
                    .chain(rows.iter().map(|r| r.get(i)))
                    .flatten()
                    .flat_map(|c| {
                        c.split_whitespace()
                            .map(|w| text_width(REGULAR, w, size))
                            .collect::<Vec<_>>()
                    })
                    .fold(0.0, f32::max)
                    .min(90.0)
                    / 0.98
                    + 2.0 * pad
                    + 1.0
            })
            .collect();
        let floor: f32 = word_min.iter().sum();
        let widths: Vec<f32> = if floor >= CONTENT_W {
            let total: f32 = natural.iter().sum();
            natural.iter().map(|w| w / total * CONTENT_W).collect()
        } else {
            let total: f32 = natural.iter().sum();
            word_min
                .iter()
                .zip(&natural)
                .map(|(m, w)| m + w / total * (CONTENT_W - floor))
                .collect()
        };
        if !caption.is_empty() {
            self.need(40.0);
            self.lines(caption, 8.5, true, MUTED, MARGIN, CONTENT_W);
        }
        let row_lines = |cells: &[String], medium: bool| -> Vec<Vec<String>> {
            (0..n)
                .map(|i| {
                    wrap(
                        if medium { MEDIUM } else { REGULAR },
                        cells.get(i).map(String::as_str).unwrap_or(""),
                        size,
                        widths[i] - 2.0 * pad,
                    )
                })
                .collect()
        };
        let lh = size * 1.35;
        let draw_row = |w: &mut Self, cells: &[Vec<String>], medium: bool| {
            let h = cells.iter().map(Vec::len).max().unwrap_or(1) as f32 * lh + 2.0 * pad;
            let top = w.y;
            let mut x = MARGIN;
            for (i, lines) in cells.iter().enumerate() {
                for (j, l) in lines.iter().enumerate() {
                    let y = top + pad + (j as f32 + 1.0) * lh - size * 0.3;
                    w.page().push(Draw::Text {
                        x: x + pad,
                        y,
                        size,
                        medium,
                        color: INK,
                        text: l.clone(),
                    });
                }
                x += widths[i];
            }
            w.y = top + h;
            let y = w.y;
            w.page().push(Draw::Line {
                x1: MARGIN,
                y1: y,
                x2: MARGIN + CONTENT_W,
                y2: y,
            });
        };
        let head_cells = row_lines(head, true);
        let head_h = head_cells.iter().map(Vec::len).max().unwrap_or(1) as f32 * lh + 2.0 * pad;
        self.need(head_h + lh + 2.0 * pad);
        draw_row(self, &head_cells, true);
        for r in rows {
            let cells = row_lines(r, false);
            let h = cells.iter().map(Vec::len).max().unwrap_or(1) as f32 * lh + 2.0 * pad;
            if self.y + h > BOTTOM {
                // The header again on the next page.
                self.new_page();
                draw_row(self, &head_cells, true);
            }
            draw_row(self, &cells, false);
        }
        self.y += 10.0;
    }

    fn figure(&mut self, svg: &str, caption: &str, opts: &usvg::Options) {
        let Ok(tree) = usvg::Tree::from_str(svg, opts) else {
            return self.lines(
                &format!("[Chart could not be drawn: {caption}]"),
                9.0,
                false,
                MUTED,
                MARGIN,
                CONTENT_W,
            );
        };
        let w = CONTENT_W * 0.85;
        let h = w * tree.size().height() / tree.size().width();
        self.need(h + 24.0);
        let (x, y) = (MARGIN + (CONTENT_W - w) / 2.0, self.y + 6.0);
        self.page().push(Draw::Svg {
            x,
            y,
            w,
            h,
            tree: Box::new(tree),
        });
        self.y = y + h;
        self.lines(caption, 8.5, false, MUTED, MARGIN, CONTENT_W);
        self.y += 8.0;
    }
}

fn draw_page(s: &mut Surface, items: &[Draw], footer: &str) {
    let f = fonts();
    for d in items.iter().chain(std::iter::once(&Draw::Text {
        x: MARGIN,
        y: PAGE_H - MARGIN / 2.0,
        size: 7.5,
        medium: false,
        color: MUTED,
        text: footer.to_string(),
    })) {
        match d {
            Draw::Text {
                x,
                y,
                size,
                medium,
                color,
                text,
            } => {
                s.set_fill(Some(fill(*color)));
                let font = if *medium {
                    f.medium.clone()
                } else {
                    f.regular.clone()
                };
                s.draw_text(
                    Point::from_xy(*x, *y),
                    font,
                    *size,
                    text,
                    false,
                    TextDirection::Auto,
                );
            }
            Draw::Line { x1, y1, x2, y2 } => {
                let mut p = PathBuilder::new();
                p.move_to(*x1, *y1);
                p.line_to(*x2, *y2);
                if let Some(path) = p.finish() {
                    s.set_fill(None);
                    s.set_stroke(Some(Stroke {
                        paint: rgb::Color::new(RULE.0, RULE.1, RULE.2).into(),
                        width: 0.6,
                        ..Stroke::default()
                    }));
                    s.draw_path(&path);
                    s.set_stroke(None);
                }
            }
            Draw::Svg { x, y, w, h, tree } => {
                if let Some(size) = Size::from_wh(*w, *h) {
                    s.push_transform(&krilla::geom::Transform::from_translate(*x, *y));
                    s.draw_svg(tree, size, SvgSettings::default());
                    s.pop();
                }
            }
        }
    }
}

/// The report as a PDF/A-2b document.
pub fn to_pdf(doc: &Document, sha: Option<&str>) -> Result<Vec<u8>, String> {
    let els = elements(doc, sha);
    let opts = svg_options();
    let config = ConfigurationBuilder::new()
        .with_archival_validator(Archival::A2_B)
        .finish()
        .map_err(|e| format!("{e:?}"))?;
    let mut pdf = Pdf::new_with(SerializeSettings {
        configuration: config,
        ..SerializeSettings::default()
    });
    let mut w = Writer {
        pages: vec![Vec::new()],
        y: MARGIN,
    };
    for el in &els {
        match el {
            El::Title(t) => w.lines(t, 20.0, true, INK, MARGIN, CONTENT_W),
            El::Meta(t) => {
                w.lines(t, 8.5, false, MUTED, MARGIN, CONTENT_W);
                w.y += 6.0;
            }
            El::H2(t) => {
                w.need(60.0);
                w.y += 12.0;
                w.lines(t, 14.0, true, INK, MARGIN, CONTENT_W);
                w.y += 4.0;
            }
            El::H3(t) => {
                w.need(50.0);
                w.y += 8.0;
                w.lines(t, 11.0, true, INK, MARGIN, CONTENT_W);
                w.y += 2.0;
            }
            El::Para(t) => {
                w.lines(t, 10.0, false, INK, MARGIN, CONTENT_W);
                w.y += 6.0;
            }
            El::Code(t) => {
                w.lines(t, 8.5, false, MUTED, MARGIN + 8.0, CONTENT_W - 8.0);
                w.y += 6.0;
            }
            El::Bullet(t) => {
                let before = w.y;
                w.lines(t, 10.0, false, INK, MARGIN + 12.0, CONTENT_W - 12.0);
                let y = before + 10.0 * 1.4 - 3.0;
                if w.y > before {
                    w.page().push(Draw::Text {
                        x: MARGIN + 2.0,
                        y,
                        size: 10.0,
                        medium: false,
                        color: INK,
                        text: "•".into(),
                    });
                }
                w.y += 2.0;
            }
            El::Table {
                caption,
                head,
                rows,
            } => w.table(caption, head, rows),
            El::Figure { svg, caption } => w.figure(svg, caption, &opts),
        }
    }
    let pages = std::mem::take(&mut w.pages);
    let total = pages.len();
    let title: String = clean(&doc.title).chars().take(80).collect();
    for (i, items) in pages.iter().enumerate() {
        let footer = match sha {
            Some(h) if doc.status == "final" => format!(
                "{title} · page {} of {total} · SHA-256 {}",
                i + 1,
                &h[..h.len().min(16)]
            ),
            _ => format!("{title} · page {} of {total} · draft", i + 1),
        };
        let mut page = pdf.start_page_with(PageSettings::new(
            Size::from_wh(PAGE_W, PAGE_H).expect("A4"),
        ));
        let mut s = page.surface();
        draw_page(&mut s, items, &footer);
        s.finish();
        page.finish();
    }
    let now = chrono::Utc::now();
    use chrono::{Datelike, Timelike};
    pdf.set_metadata(
        Metadata::new()
            .title(clean(&doc.title))
            .creator("Research Intelligence Lakehouse".into())
            .creation_date(
                DateTime::new(now.year() as u16)
                    .month(now.month() as u8)
                    .day(now.day() as u8)
                    .hour(now.hour() as u8)
                    .minute(now.minute() as u8)
                    .second(now.second() as u8),
            ),
    );
    pdf.finish().map_err(|e| format!("{e:?}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_wrap_within_the_width_and_long_words_are_cut() {
        let lines = wrap(
            REGULAR,
            "Readmission within thirty days after discharge from cardiology wards",
            10.0,
            120.0,
        );
        assert!(lines.len() > 1);
        assert!(
            lines.iter().all(|l| text_width(REGULAR, l, 10.0) <= 120.0),
            "{lines:?}"
        );
        assert_eq!(
            lines.join(" "),
            "Readmission within thirty days after discharge from cardiology wards"
        );
        let hash = "9f".repeat(32);
        let cut = wrap(REGULAR, &hash, 8.0, 60.0);
        assert!(cut.len() > 2 && cut.concat() == hash, "{cut:?}");
        assert_eq!(
            wrap(REGULAR, "a\u{7}b\nc", 10.0, 500.0),
            ["a b", "c"],
            "control characters never reach the page"
        );
    }
}
