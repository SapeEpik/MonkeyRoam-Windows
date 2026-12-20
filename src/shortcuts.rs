// SPDX-License-Identifier: MPL-2.0
//! Settings and Help share this read-only reference.
use super::*;
use egui::{FontId, Sense};
use std::sync::LazyLock;

struct Section {
    title: &'static str,
    icon: &'static str,
    items: Vec<Binding>,
}
struct Binding {
    keys: &'static str,
    action: &'static str,
    index: String,
}
fn normalized(text: &str) -> String {
    text.to_lowercase()
        .replace(['+', ' '], "")
        .replace('←', "left")
        .replace('→', "right")
        .replace('↑', "up")
}
static CATALOG: LazyLock<Vec<Section>> = LazyLock::new(|| {
    let mut groups = Vec::new();
    for line in include_str!("../shortcuts.txt")
        .lines()
        .filter(|l| !l.is_empty())
    {
        if let Some((keys, action)) = line.split_once("  ") {
            let group: &mut Section = groups.last_mut().expect("section before shortcuts");
            group.items.push(Binding {
                keys,
                action,
                index: format!(
                    "{} {} {}",
                    normalized(group.title),
                    normalized(action),
                    normalized(keys)
                ),
            });
        } else {
            let icon = match line {
                "Navigation" => "\u{e72a}",
                "Tabs and panes" => "\u{e8a7}",
                "Files and folders" => "\u{e8a5}",
                "Clipboard and Shelf" => "\u{e77f}",
                "Search and commands" => "\u{e721}",
                "Preview and Quick Look" => "\u{e8a1}",
                _ => "\u{e713}",
            };
            groups.push(Section {
                title: line,
                icon,
                items: vec![],
            });
        }
    }
    groups
});

fn matches(item: &Binding, terms: &[String]) -> bool {
    terms.iter().all(|term| item.index.contains(term))
}

fn binding(ui: &mut Ui, item: &Binding) {
    let font = FontId::proportional(13.);
    let mut width = 0.;
    let caps: Vec<_> = item
        .keys
        .split('+')
        .map(|key| {
            let text = match key {
                "Left" => "←",
                "Right" => "→",
                "Up" => "↑",
                s => s,
            };
            let galley = ui
                .painter()
                .layout_no_wrap(text.into(), font.clone(), view::ink());
            let w = (galley.size().x + 14.).max(25.);
            width += w + 5.;
            (galley, w)
        })
        .collect();
    let w = ui.available_width();
    let stacked = w < width + 120.;
    let text = ui.painter().layout(
        item.action.into(),
        FontId::proportional(14.),
        view::ink(),
        if stacked { w } else { w - width - 9. },
    );
    let h = if stacked {
        text.size().y + 38.
    } else {
        (text.size().y + 12.).max(36.)
    };
    let (r, resp) = ui.allocate_exact_size(vec2(w, h), Sense::hover());
    if !ui.is_rect_visible(r) {
        return;
    }
    resp.widget_info(|| {
        egui::WidgetInfo::labeled(
            egui::WidgetType::Label,
            true,
            format!("{}  {}", item.action, item.keys),
        )
    });
    let p = ui.painter();
    if resp.hovered() {
        p.rect_filled(
            r.expand2(vec2(5., 0.)),
            6.,
            view::accent().gamma_multiply(0.08),
        );
    }
    let y = if stacked {
        r.top() + 4.
    } else {
        r.center().y - text.size().y / 2.
    };
    p.galley(egui::pos2(r.left(), y), text, view::ink());
    let mut x = r.right();
    for (g, w) in caps.into_iter().rev() {
        let center = egui::pos2(
            x - w / 2.,
            if stacked {
                r.bottom() - 16.
            } else {
                r.center().y
            },
        );
        let key = Rect::from_center_size(center, vec2(w, 23.));
        p.rect_filled(key.translate(vec2(0., 1.5)), 5., C::from_black_alpha(85));
        p.rect_filled(
            key,
            5.,
            view::color(C::from_rgb(39, 53, 76), C::from_rgb(49, 50, 62)),
        );
        p.rect_stroke(
            key,
            5.,
            (1., C::from_white_alpha(12)),
            egui::StrokeKind::Inside,
        );
        p.galley(center - g.size() / 2., g, view::ink());
        x -= w + 5.;
    }
}
fn section(ui: &mut Ui, section: &Section, terms: &[String]) {
    egui::Frame::new()
        .fill(view::color(
            C::from_rgba_unmultiplied(22, 34, 55, 213),
            C::from_rgba_unmultiplied(32, 33, 45, 213),
        ))
        .stroke((1., C::from_white_alpha(5)))
        .corner_radius(12)
        .inner_margin(15)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 0.;
            ui.horizontal(|ui| {
                let (r, _) = ui.allocate_exact_size(vec2(19., 26.), Sense::hover());
                view::symbol(ui, r.center(), section.icon, 16., view::accent());
                ui.label(
                    RichText::new(section.title)
                        .size(16.)
                        .strong()
                        .color(view::accent()),
                );
            });
            ui.add_space(6.);
            for item in section.items.iter().filter(|i| matches(i, terms)) {
                let at = ui.cursor().min;
                ui.painter().hline(
                    at.x..=at.x + ui.available_width(),
                    at.y,
                    (1., C::from_white_alpha(3)),
                );
                binding(ui, item);
            }
        });
}

pub(super) fn show(ui: &mut Ui, query: &mut String) -> bool {
    let mut open = false;
    ui.spacing_mut().item_spacing = vec2(14., 12.);
    egui::Frame::new()
        .fill(C::from_black_alpha(86))
        .stroke((1., C::from_white_alpha(9)))
        .corner_radius(10)
        .inner_margin(10)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                let (r, _) = ui.allocate_exact_size(vec2(18., 24.), Sense::hover());
                view::symbol(ui, r.center(), "\u{e721}", 16., view::muted());
                let clear = !query.is_empty();
                let search = ui.add(
                    egui::TextEdit::singleline(query)
                        .frame(false)
                        .hint_text(if ui.available_width() < 320. {
                            "Search shortcuts"
                        } else {
                            "Search actions, categories or keys"
                        })
                        .desired_width(
                            (ui.available_width() - if clear { 88. } else { 4. }).max(50.),
                        ),
                );
                if clear && ui.small_button("Clear").clicked() {
                    query.clear();
                    search.request_focus();
                }
            });
        });
    let terms: Vec<_> = query
        .split_whitespace()
        .map(normalized)
        .filter(|s| !s.is_empty())
        .collect();
    let mut count = 0;
    let groups: Vec<_> = CATALOG
        .iter()
        .filter(|g| {
            let hits = g.items.iter().filter(|i| matches(i, &terms)).count();
            count += hits;
            hits > 0
        })
        .collect();
    let compact = ui.available_width() < 440.;
    ui.horizontal_wrapped(|ui| {
        ui.label(
            RichText::new(if count == 1 {
                "1 shortcut".into()
            } else {
                format!("{count} shortcuts")
            })
            .color(view::muted()),
        );
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if ui
                .button(if compact {
                    "Apply and open palette"
                } else {
                    "Apply and open command palette"
                })
                .on_hover_text("Save settings and find a command to run")
                .clicked()
            {
                open = true;
            }
        });
    });
    if groups.is_empty() {
        ui.add_space(24.);
        ui.vertical_centered(|ui| {
            ui.strong("No matching shortcuts");
            ui.weak("Try a command like Rename or a key like F3.");
            if ui.button("Show all shortcuts").clicked() {
                query.clear();
            }
        });
    }
    let cols = if ui.available_width() >= 780. && groups.len() > 1 {
        2
    } else {
        1
    };
    for pair in groups.chunks(cols) {
        ui.columns(cols, |columns| {
            for (ui, group) in columns.iter_mut().zip(pair) {
                section(ui, group, &terms);
            }
        });
    }
    open
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn search_actions_keys_and_sections() {
        assert_eq!(CATALOG.len(), 7);
        let hits = |term: &str| {
            CATALOG
                .iter()
                .flat_map(|g| &g.items)
                .filter(|i| matches(i, &[normalized(term)]))
                .count()
        };
        assert_eq!(hits("Ctrl + Shift + M"), 1);
        assert_eq!(hits("quick look"), 5);
        assert_eq!(hits("alt+←"), 1);
        assert_eq!(hits("ctrl+enter"), 2);
        assert_eq!(hits("no matches here"), 0);
        assert_eq!(hits("Shift+Escape"), 1);
        assert_eq!(hits("Reopen closed tab"), 1);
        assert_eq!(hits(""), 50);
        assert_eq!(hits("background tab"), 1);
    }
    #[test]
    fn responsive_shortcuts_and_empty_state() {
        let ctx = Context::default();
        view::theme(&ctx);
        for width in [350., 550., 780., 980.] {
            for mut query in ["".to_string(), "ctrl+shift".into(), "missing".into()] {
                let _ = ctx.run(
                    egui::RawInput {
                        screen_rect: Some(Rect::from_min_size(
                            egui::Pos2::ZERO,
                            vec2(width, 2400.),
                        )),
                        ..Default::default()
                    },
                    |ctx| {
                        egui::CentralPanel::default()
                            .frame(egui::Frame::NONE)
                            .show(ctx, |ui| {
                                assert!(!show(ui, &mut query));
                                assert!(
                                    ui.min_rect().width() <= width + 1.,
                                    "width {width} expanded to {} for {query:?}",
                                    ui.min_rect().width()
                                );
                            });
                    },
                );
            }
        }
    }
}
