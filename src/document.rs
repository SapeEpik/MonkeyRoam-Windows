// SPDX-License-Identifier: MPL-2.0
//! Bounded, inert previews. No browser, script engine, URL handler or file reads.
use crate::view::{accent, ink, muted};
use eframe::egui::{self, text::LayoutJob, Color32, FontId, RichText, TextFormat, Ui};

const MAX_BYTES: usize = 65536;
const MAX_LINES: usize = 1500;
const MAX_COLS: usize = 32;
const MAX_CHARS: usize = 512;

#[derive(Debug)]
pub(crate) struct Document {
    body: Body,
    format: String,
    clipped: bool,
}
#[derive(Debug)]
enum Body {
    Table(Vec<Vec<String>>, Vec<f32>),
    Lines(Vec<Line>),
}
#[derive(Debug)]
enum Line {
    Code(usize, Vec<Span>),
    Prose(u8, Vec<Span>),
    Rule,
    Gap,
}
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
enum Style {
    Plain,
    Strong,
    Italic,
    Literal,
    Keyword,
    String,
    Number,
    Comment,
    Quote,
}
type Span = (Style, String);

fn extension(ext: &str) -> String {
    ext.trim_start_matches('.').to_ascii_lowercase()
}
pub(crate) fn supports(ext: &str) -> bool {
    let ext = extension(ext);
    "md markdown csv tsv rs py pyw js jsx ts tsx mjs cjs cs c h cpp cc hpp java kt go swift php rb lua sh bash zsh ps1 psm1 sql html htm css scss xml svg json jsonl yaml yml toml ini cfg conf"
        .split_ascii_whitespace().any(|e|e==ext)
}

pub(crate) fn parse(ext: &str, data: &[u8]) -> Document {
    let ext = extension(ext);
    let mut clipped = data.len() > MAX_BYTES;
    let text = String::from_utf8_lossy(&data[..data.len().min(MAX_BYTES)]);
    let text = text
        .trim_start_matches('\u{feff}')
        .replace("\r\n", "\n")
        .replace('\r', "\n");
    let body = match ext.as_str() {
        "csv" | "tsv" => table(&text, ext == "tsv", &mut clipped),
        "md" | "markdown" => Body::Lines(markdown(&text, &mut clipped)),
        _ => Body::Lines(
            text.lines()
                .take(MAX_LINES + 1)
                .enumerate()
                .filter_map(|(i, s)| {
                    if i >= MAX_LINES {
                        clipped = true;
                        return None;
                    }
                    Some(Line::Code(i + 1, code(&limit(s, &mut clipped), &ext)))
                })
                .collect(),
        ),
    };
    Document {
        body,
        format: ext.to_uppercase(),
        clipped,
    }
}

fn limit(s: &str, clipped: &mut bool) -> String {
    if let Some((index, _)) = s.char_indices().nth(MAX_CHARS) {
        *clipped = true;
        format!("{}…", &s[..index])
    } else {
        s.to_owned()
    }
}

// Recognize regional semicolon exports without counting delimiters inside quotes.
fn separator(text: &str) -> char {
    let (mut quote, mut commas, mut semis) = (false, 0, 0);
    for ch in text.chars() {
        match ch {
            '"' => quote = !quote,
            '\n' if !quote => break,
            ',' if !quote => commas += 1,
            ';' if !quote => semis += 1,
            _ => (),
        }
    }
    if semis > commas {
        ';'
    } else {
        ','
    }
}

fn table(text: &str, tsv: bool, clipped: &mut bool) -> Body {
    let delimiter = if tsv { '\t' } else { separator(text) };
    let mut chars = text.chars().peekable();
    let mut rows = Vec::new();
    let mut widths = Vec::new();
    let mut row = Vec::new();
    let mut field = String::new();
    let mut quoted = false;
    while let Some(ch) = chars.next() {
        if quoted {
            if ch == '"' {
                if chars.peek() == Some(&'"') {
                    chars.next();
                    field.push('"');
                } else {
                    quoted = false;
                }
            } else {
                field.push(ch);
            }
        } else if ch == '"' && field.is_empty() {
            quoted = true;
        } else if ch != delimiter && ch != '\n' {
            field.push(ch);
        }
        let end = chars.peek().is_none();
        if end || (!quoted && (ch == delimiter || ch == '\n')) {
            if row.len() < MAX_COLS {
                row.push(limit(&field, clipped));
            } else {
                *clipped = true;
            }
            field.clear();
            if end || (!quoted && ch == '\n') {
                if end && ch == delimiter && !quoted {
                    if row.len() < MAX_COLS {
                        row.push(String::new());
                    } else {
                        *clipped = true;
                    }
                }
                widths.resize(row.len().max(widths.len()), 76_f32);
                for (w, cell) in widths.iter_mut().zip(&row) {
                    *w = w.max((cell.chars().count() as f32 * 8. + 20.).min(230.));
                }
                rows.push(std::mem::take(&mut row));
                if rows.len() == MAX_LINES && !end {
                    *clipped = true;
                    break;
                }
            }
        }
    }
    *clipped |= quoted;
    Body::Table(rows, widths)
}

// One pass over each source line. Highlighting is lexical, not a compiler.
fn code(line: &str, ext: &str) -> Vec<Span> {
    let line = line.replace('\t', "    ");
    let mut s = line.as_str();
    let mut spans: Vec<Span> = Vec::new();
    let comment = match ext {
        "py" | "pyw" | "rb" | "sh" | "bash" | "zsh" | "ps1" | "psm1" | "yaml" | "yml" | "toml"
        | "ini" | "conf" => "#",
        "sql" | "lua" => "--",
        "xml" | "html" | "htm" | "svg" => "<!--",
        _ => "//",
    };
    while let Some(ch) = s.chars().next() {
        let mut len = ch.len_utf8();
        let style = if s.starts_with(comment) {
            len = s.len();
            Style::Comment
        } else if matches!(ch, '\'' | '"' | '\u{60}') {
            let mut escaped = false;
            for c in s[ch.len_utf8()..].chars() {
                len += c.len_utf8();
                if !escaped && c == ch {
                    break;
                }
                escaped = !escaped && c == '\\';
            }
            Style::String
        } else if ch.is_alphanumeric() || ch == '_' {
            len = s
                .find(|c: char| !c.is_alphanumeric() && c != '_')
                .unwrap_or(s.len());
            if ch.is_ascii_digit() {
                Style::Number
            } else if matches!(
                s[..len].to_ascii_lowercase().as_str(),
                "fn" | "async"
                    | "await"
                    | "pub"
                    | "impl"
                    | "struct"
                    | "enum"
                    | "let"
                    | "var"
                    | "mut"
                    | "if"
                    | "else"
                    | "for"
                    | "while"
                    | "loop"
                    | "match"
                    | "return"
                    | "true"
                    | "false"
                    | "null"
                    | "none"
                    | "use"
                    | "import"
                    | "from"
                    | "in"
                    | "as"
                    | "def"
                    | "class"
                    | "self"
                    | "const"
                    | "function"
                    | "export"
                    | "new"
                    | "switch"
                    | "case"
                    | "break"
                    | "continue"
                    | "static"
                    | "public"
                    | "private"
                    | "void"
                    | "int"
                    | "string"
                    | "try"
                    | "catch"
                    | "except"
                    | "throw"
                    | "select"
                    | "where"
                    | "join"
                    | "order"
                    | "by"
                    | "group"
                    | "insert"
                    | "update"
                    | "delete"
                    | "into"
                    | "and"
                    | "or"
                    | "not"
                    | "end"
            ) {
                Style::Keyword
            } else {
                Style::Plain
            }
        } else {
            Style::Plain
        };
        if let Some((last, buf)) = spans.last_mut() {
            if *last == style {
                buf.push_str(&s[..len]);
                s = &s[len..];
                continue;
            }
        }
        spans.push((style, s[..len].to_owned()));
        s = &s[len..];
    }
    spans
}

fn inline(mut s: &str, base: Style) -> Vec<Span> {
    let mut spans = Vec::new();
    let mut buf = String::new();
    while let Some(ch) = s.chars().next() {
        let marker = match ch {
            '*' if s.starts_with("**") => Some(("**", Style::Strong)),
            '*' => Some(("*", Style::Italic)),
            '\u{60}' => Some(("\u{60}", Style::Literal)),
            _ => None,
        };
        if let Some((sep, style)) = marker {
            if let Some((body, rest)) = s[sep.len()..].split_once(sep) {
                if !buf.is_empty() {
                    spans.push((base, std::mem::take(&mut buf)));
                }
                spans.push((style, body.to_owned()));
                s = rest;
                continue;
            }
        }
        buf.push(ch);
        s = &s[ch.len_utf8()..];
    }
    if !buf.is_empty() {
        spans.push((base, buf));
    }
    spans
}

fn markdown(text: &str, clipped: &mut bool) -> Vec<Line> {
    let mut rows = Vec::new();
    let mut fence: Option<(&str, &str)> = None;
    for (i, raw) in text.lines().enumerate() {
        if i >= MAX_LINES {
            *clipped = true;
            break;
        }
        let t = raw.trim_start();
        if let Some((sep, lang)) = fence {
            if t.starts_with(sep) {
                fence = None;
            } else {
                rows.push(Line::Code(i + 1, code(&limit(raw, clipped), lang)));
            }
            continue;
        }
        if let Some(sep) = ["\u{60}\u{60}\u{60}", "~~~"]
            .into_iter()
            .find(|m| t.starts_with(m))
        {
            fence = Some((sep, t[sep.len()..].trim()));
            continue;
        }
        let line = limit(t, clipped);
        let t = line.as_str();
        let level = t.bytes().take_while(|&b| b == b'#').count();
        if (1..=6).contains(&level) && t[level..].starts_with(' ') {
            rows.push(Line::Prose(
                level as u8,
                inline(t[level + 1..].trim(), Style::Plain),
            ));
        } else if matches!(t.trim(), "---" | "***" | "___") {
            rows.push(Line::Rule);
        } else if t.is_empty() {
            rows.push(Line::Gap);
        } else if let Some(quote) = t.strip_prefix("> ") {
            rows.push(Line::Prose(0, inline(&format!("│  {quote}"), Style::Quote)));
        } else if let Some(bullet) = t
            .strip_prefix("- ")
            .or_else(|| t.strip_prefix("* "))
            .or_else(|| t.strip_prefix("+ "))
        {
            rows.push(Line::Prose(
                0,
                inline(&format!("•  {bullet}"), Style::Plain),
            ));
        } else {
            rows.push(Line::Prose(0, inline(t, Style::Plain)));
        }
    }
    rows
}

fn rich(spans: &[Span], level: u8, source: bool) -> LayoutJob {
    let size = match level {
        0 => 14.,
        1 => 23.,
        2 => 19.,
        _ => 16.,
    };
    let mut job = LayoutJob::default();
    for (style, s) in spans {
        let color = match style {
            Style::String => Color32::from_rgb(143, 226, 179),
            Style::Comment | Style::Quote => muted(),
            Style::Number => Color32::from_rgb(243, 192, 132),
            Style::Keyword => Color32::from_rgb(203, 170, 255),
            Style::Strong | Style::Literal => accent(),
            _ if level > 0 => accent(),
            _ => ink(),
        };
        let font_id = if source || *style == Style::Literal {
            FontId::monospace(13.)
        } else {
            FontId::proportional(size)
        };
        job.append(
            s,
            0.,
            TextFormat {
                font_id,
                color,
                italics: matches!(style, Style::Italic | Style::Quote),
                background: if *style == Style::Literal {
                    Color32::from_white_alpha(18)
                } else {
                    Color32::TRANSPARENT
                },
                ..Default::default()
            },
        );
    }
    job
}

fn draw_table(ui: &mut Ui, rows: &[Vec<String>], widths: &[f32]) {
    let base = widths.iter().sum::<f32>();
    let width = base.max(ui.clip_rect().width() - 18.);
    let extra = (width - base) / widths.len().max(1) as f32;
    let row_height = 27.;
    for (i, row) in rows.iter().enumerate() {
        let (r, _) = ui.allocate_exact_size(egui::vec2(width, row_height), egui::Sense::hover());
        if !ui.is_rect_visible(r) {
            continue;
        }
        if i % 2 == 0 {
            ui.painter().rect_filled(
                r,
                2.,
                if i == 0 {
                    accent().gamma_multiply(0.12)
                } else {
                    Color32::from_white_alpha(4)
                },
            );
        }
        let mut x = r.left();
        for (j, &w) in widths.iter().enumerate() {
            let w = w + extra;
            let rect = egui::Rect::from_min_size(egui::pos2(x, r.top()), egui::vec2(w, row_height));
            x += w;
            if !ui.is_rect_visible(rect) {
                continue;
            }
            let Some(cell) = row.get(j) else {
                continue;
            };
            let painter = ui
                .painter()
                .with_clip_rect(rect.shrink(2.).intersect(ui.clip_rect()));
            let shape = painter.text(
                rect.left_center() + egui::vec2(7., 0.),
                egui::Align2::LEFT_CENTER,
                cell.replace('\n', " ↵ "),
                FontId::proportional(13.),
                if i == 0 { accent() } else { ink() },
            );
            if shape.width() + 10. > w || cell.contains('\n') {
                ui.interact(rect, ui.id().with(("cell", i, j)), egui::Sense::hover())
                    .on_hover_text(cell);
            }
        }
    }
}

pub(crate) fn show(ui: &mut Ui, doc: &Document) {
    let width = (ui.clip_rect().width() - 16.).clamp(128., 670.);
    ui.scope(|ui| {
        ui.set_width(width);
        ui.horizontal_wrapped(|ui| {
            ui.label(
                RichText::new(&doc.format)
                    .color(accent())
                    .strong()
                    .size(12.),
            );
            if let Body::Table(rows, columns) = &doc.body {
                ui.label(
                    RichText::new(format!("{} rows × {} columns", rows.len(), columns.len()))
                        .size(12.)
                        .color(muted()),
                );
            }
        });
        if doc.clipped {
            ui.label(
                RichText::new("Partial preview")
                    .small()
                    .color(Color32::GOLD),
            );
        }
        ui.separator();
        ui.spacing_mut().item_spacing.y = 1.;
        match &doc.body {
            Body::Table(rows, widths) => draw_table(ui, rows, widths),
            Body::Lines(lines) => {
                for line in lines {
                    match line {
                        Line::Rule => {
                            ui.separator();
                        }
                        Line::Gap => ui.add_space(7.),
                        Line::Prose(level, spans) => {
                            if *level > 0 {
                                ui.add_space(5.);
                            }
                            ui.add_sized(
                                [width, 0.],
                                egui::Label::new(rich(spans, *level, false)).wrap(),
                            );
                        }
                        Line::Code(n, spans) => {
                            let chars = spans.iter().map(|(_, s)| s.chars().count()).sum::<usize>();
                            let (r, _) = ui.allocate_exact_size(
                                egui::vec2(width.max(45. + chars as f32 * 8.), 20.),
                                egui::Sense::hover(),
                            );
                            if !ui.is_rect_visible(r) {
                                continue;
                            }
                            ui.painter().text(
                                r.left_center() + egui::vec2(34., 0.),
                                egui::Align2::RIGHT_CENTER,
                                n.to_string(),
                                FontId::monospace(11.),
                                muted(),
                            );
                            let galley = ui.fonts(|f| f.layout_job(rich(spans, 0, true)));
                            let pos = r.left_top() + egui::vec2(44., 1.);
                            ui.expand_to_include_rect(egui::Rect::from_min_size(
                                pos,
                                galley.size(),
                            ));
                            ui.painter().galley(pos, galley, ink());
                        }
                    }
                }
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn csv_quoted_delimiters_newlines_and_empty_cells() {
        let doc = parse(
            "CSV",
            "\u{feff}title;details;note\r\n東京;\"x;\"\"yes\"\"\r\nline\";".as_bytes(),
        );
        let Body::Table(rows, widths) = doc.body else {
            panic!()
        };
        assert_eq!(widths.len(), 3);
        assert_eq!(rows[1], ["東京", "x;\"yes\"\nline", ""]);
        assert!(!doc.clipped);
        let Body::Table(rows, _) = parse("tsv", b"1\t2\n3\t4\n").body else {
            panic!()
        };
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[1], ["3", "4"]);
    }
    #[test]
    fn incomplete_tables_and_large_inputs_are_bounded() {
        assert!(parse("csv", b"one,\"unfinished").clipped);
        assert!(parse("csv", &[b','; 100]).clipped);
        assert!(parse("rs", &vec![b'x'; MAX_BYTES + 1]).clipped);
        assert!(parse("py", &vec![b'\n'; MAX_LINES + 1]).clipped);
    }
    #[test]
    fn code_preserves_unicode_strings_and_comments() {
        assert!(supports(".Rs") && !supports("exe"));
        let input = "let s = \"東京 //\"; // note";
        let spans = code(input, "rs");
        assert_eq!(
            spans.iter().map(|(_, s)| s.as_str()).collect::<String>(),
            input
        );
        assert_eq!(spans[0].0, Style::Keyword);
        assert_eq!(spans.last().unwrap().0, Style::Comment);
    }
    #[test]
    fn markdown_and_tables_render_without_opening_links() {
        let ctx = egui::Context::default();
        crate::view::theme(&ctx);
        let md=parse("md",b"# Heading\n**Bold**\n> Quoted\n- List\n~~~rs\nlet a = 1;\n~~~\n![image](https://example.invalid)");
        let Body::Lines(lines) = &md.body else {
            panic!()
        };
        assert!(matches!(lines[0], Line::Prose(1, _)));
        assert!(matches!(lines[4], Line::Code(..)));
        for doc in [
            md,
            parse("csv", b"x,y\n=1+2,example"),
            parse("js", b"let v = 2;"),
        ] {
            let output = ctx.run(Default::default(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    ui.set_width(180.);
                    egui::ScrollArea::both().show(ui, |ui| show(ui, &doc));
                });
            });
            assert!(!output.shapes.is_empty());
            assert!(output.platform_output.commands.is_empty());
        }
    }
}
