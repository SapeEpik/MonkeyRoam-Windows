// SPDX-License-Identifier: MPL-2.0
//! Shared progress and storage bars. Each window follows its Appearance preference.
use crate::view::accent;
use eframe::egui::{self, pos2, vec2, Color32, FontId, Rect, Sense, Ui};
use std::time::Duration;

pub(crate) fn configure(ctx: &egui::Context, ascii: bool) {
    ctx.data_mut(|d| d.insert_temp(egui::Id::new("ascii-bars"), ascii));
}

pub(crate) fn percent(done: u64, total: u64) -> Option<u64> {
    (total != 0).then(|| (u128::from(done.min(total)) * 100 / u128::from(total)) as u64)
}

fn fraction(done: u64, total: u64) -> Option<f32> {
    (total != 0).then(|| done.min(total) as f32 / total as f32)
}

pub(crate) fn bar(ui: &mut Ui, label: &str, done: u64, total: u64, active: bool) {
    show(
        ui,
        ui.available_width(),
        17.,
        label,
        done,
        total,
        if active { Motion::Work } else { Motion::Still },
    );
}

pub(crate) fn busy(ui: &mut Ui) {
    show(
        ui,
        ui.available_width().min(72.),
        13.,
        "Working",
        0,
        0,
        Motion::Work,
    );
}

pub(crate) fn comparison(ui: &mut Ui, done: u64, total: u64) {
    show(
        ui,
        ui.available_width(),
        13.,
        "Relative size",
        done,
        total,
        Motion::Storage,
    );
}

#[derive(Clone, Copy, PartialEq)]
enum Motion {
    Still,
    Work,
    Storage,
}

fn show(ui: &mut Ui, width: f32, height: f32, label: &str, done: u64, total: u64, motion: Motion) {
    let (r, response) = ui.allocate_exact_size(vec2(width.max(0.), height), Sense::hover());
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::ProgressIndicator, true, label)
    });
    paint(ui, r, fraction(done, total), motion, accent(), &[]);
}

pub(crate) fn drive(ui: &Ui, r: Rect, free: u64, total: u64, tint: Color32) {
    let used = fraction(total.saturating_sub(free), total);
    let color = if used.is_some_and(|p| p > 0.9) {
        Color32::LIGHT_RED
    } else {
        tint
    };
    paint(ui, r, used, Motion::Storage, color, &[]);
}

pub(crate) fn categories(ui: &Ui, r: Rect, parts: &[(u64, Color32)]) {
    paint(
        ui,
        r,
        Some(if parts.is_empty() { 0. } else { 1. }),
        Motion::Storage,
        accent(),
        parts,
    );
}

// Quantize the whole category row once. Reserve one cell per nonempty
// category where possible, without leaving gaps between segments.
fn boundaries(parts: &[(u64, Color32)], count: usize) -> Vec<usize> {
    let total = parts.iter().map(|p| u128::from(p.0)).sum::<u128>().max(1);
    let mut cumulative = 0;
    let mut previous = 0;
    parts
        .iter()
        .enumerate()
        .map(|(i, (bytes, _))| {
            cumulative += u128::from(*bytes);
            let edge = ((cumulative * count as u128 + total / 2) / total) as usize;
            previous = if count >= parts.len() {
                edge.clamp(previous + 1, count - (parts.len() - i - 1))
            } else {
                edge
            };
            previous
        })
        .collect()
}

const GLYPHS: [&str; 11] = [".", "-", "+", "x", "=", "5", "8", "0", "@", "#", "%"];

// Stagger neighbouring cells, keeping each one in its density band.
fn symbol(cell: usize, phase: usize, heat: f32) -> usize {
    let seed = (cell as u32).wrapping_mul(0x9e3779b9).rotate_left(11) as usize;
    let tick = (phase + seed % 3) / 3;
    let offset = (seed % 4 + tick * if seed & 4 == 0 { 1 } else { 3 }) % 4;
    1 + (heat.clamp(0., 1.) * 6.) as usize + offset
}

fn filled_cells(value: f32, count: usize) -> usize {
    if value <= 0. {
        0
    } else if value >= 1. || count <= 1 {
        count
    } else {
        ((value * count as f32).round() as usize).clamp(1, count - 1)
    }
}

fn span(value: Option<f32>, active: bool, phase: usize) -> (f32, f32) {
    match value {
        Some(p) => (0., p),
        None if active => {
            let t = 1. - ((phase % 40) as f32 / 20. - 1.).abs();
            let start = t * 0.68;
            (start, start + 0.32)
        }
        None => (0., 0.),
    }
}

fn solid(
    ui: &Ui,
    r: Rect,
    value: Option<f32>,
    motion: Motion,
    tint: Color32,
    parts: &[(u64, Color32)],
) {
    // Restore the slim capacity strips and size comparisons.
    let height = if motion == Motion::Storage && parts.is_empty() {
        if r.height() <= 12. {
            2.
        } else if r.height() <= 13. {
            3.
        } else {
            5.
        }
    } else {
        r.height().min(12.)
    };
    let track = Rect::from_center_size(r.center(), vec2(r.width(), height));
    let painter = ui.painter_at(track);
    let radius = height * 0.5;
    painter.rect_filled(track, radius, Color32::from_white_alpha(34));
    if !parts.is_empty() {
        let mut x = track.left();
        for ((_, color), edge) in parts
            .iter()
            .zip(boundaries(parts, track.width().round() as usize))
        {
            let end = (track.left() + edge as f32).min(track.right());
            painter.rect_filled(
                Rect::from_min_max(pos2(x, track.top()), pos2(end, track.bottom())),
                0.,
                *color,
            );
            x = end;
        }
        return;
    }
    let phase = if value.is_none() && motion == Motion::Work {
        ui.ctx().request_repaint_after(Duration::from_millis(50));
        ui.input(|i| (i.time * 20.) as usize)
    } else {
        0
    };
    let (a, b) = span(value, motion == Motion::Work, phase);
    if b > a {
        let filled = Rect::from_min_max(
            pos2(track.left() + a * track.width(), track.top()),
            pos2(track.left() + b * track.width(), track.bottom()),
        );
        painter.rect_filled(filled, radius, tint);
    }
}

fn paint(
    ui: &Ui,
    r: Rect,
    value: Option<f32>,
    motion: Motion,
    tint: Color32,
    parts: &[(u64, Color32)],
) {
    if r.width() < 6. || !ui.is_rect_visible(r) {
        return;
    }
    if !ui.ctx().data(|d| {
        d.get_temp::<bool>(egui::Id::new("ascii-bars"))
            .unwrap_or(true)
    }) {
        return solid(ui, r, value, motion, tint, parts);
    }
    let phase = if motion == Motion::Still || value == Some(0.) {
        0
    } else {
        let ms = if motion == Motion::Work { 84 } else { 330 };
        if ui.input(|i| i.focused) {
            ui.ctx().request_repaint_after(Duration::from_millis(ms));
        }
        ui.input(|i| (i.time * 1000. / ms as f64) as usize)
    };
    let painter = ui.painter_at(r);
    painter.rect_filled(r, 4., Color32::from_rgb(12, 14, 20));
    let font = FontId::monospace(if r.height() <= 13. { 9. } else { 10. });
    let count = ((r.width() - 4.) / (font.size * 0.62)).floor().max(1.) as usize;
    let step = (r.width() - 4.) / count as f32;
    let edges = boundaries(parts, count);
    let mut group = 0;
    let (a, b) = span(value, motion == Motion::Work, phase);
    let start = (a * count as f32).round() as usize;
    let end = if let Some(v) = value {
        filled_cells(v, count)
    } else {
        (b * count as f32).round() as usize
    };
    let idle = Color32::from_rgb(83, 90, 109);
    // Shape each distinct character once per meter, including long runs of dots.
    let mut layouts = [const { None }; GLYPHS.len()];
    for i in 0..count {
        let (key, color) = if i >= start && i < end {
            while edges.get(group).is_some_and(|&edge| i >= edge) {
                group += 1;
            }
            let tint = parts.get(group).map_or(tint, |part| part.1);
            let heat = (i - start) as f32 / (end - start).saturating_sub(1).max(1) as f32;
            (
                symbol(i, phase, heat),
                tint.lerp_to_gamma(Color32::WHITE, 0.18)
                    .gamma_multiply(0.75 + 0.25 * heat),
            )
        } else {
            (0, idle)
        };
        let glyph = layouts[key].get_or_insert_with(|| {
            painter.layout_no_wrap(GLYPHS[key].to_owned(), font.clone(), Color32::WHITE)
        });
        let center = pos2(r.left() + 2. + step * (i as f32 + 0.5), r.center().y);
        painter.galley_with_override_text_color(center - glyph.size() * 0.5, glyph.clone(), color);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_unknown_active_work_pulses() {
        assert_eq!(fraction(0, 0), None);
        assert_eq!(fraction(12, 10), Some(1.));
        assert_eq!(fraction(0, 10), Some(0.));
        assert_ne!(span(None, true, 0), span(None, true, 20));
        for phase in 0..80 {
            assert_eq!(span(None, false, phase), (0., 0.));
            assert_eq!(span(Some(0.7), true, phase), (0., 0.7));
            let (a, b) = span(None, true, phase);
            assert!(a >= 0. && a < b && b <= 1.);
        }
    }
    #[test]
    fn tiny_categories_and_nonzero_shares_remain_visible() {
        let parts = [849000, 16800, 6600, 6600, 2500, 937, 804].map(|n| (n, Color32::WHITE));
        for n in 1..160 {
            let edges = boundaries(&parts, n);
            assert_eq!(edges.last(), Some(&n));
            assert!(edges
                .windows(2)
                .all(|p| p[0] <= p[1] && (n < 7 || p[0] < p[1])));
        }
        assert_eq!(filled_cells(0.001, 90), 1);
        assert_eq!(filled_cells(0.999, 90), 89);
        assert_eq!(filled_cells(0., 90), 0);
        assert_eq!(filled_cells(1., 90), 90);
    }
    #[test]
    fn each_position_cycles_between_four_ascii_symbols() {
        for i in 0..128 {
            let keys = [0, 3, 6, 9].map(|phase| symbol(i, phase, i as f32 / 127.));
            assert!(keys.iter().all(|&k| GLYPHS[k].is_ascii()));
            assert_eq!(
                keys.into_iter()
                    .collect::<std::collections::HashSet<_>>()
                    .len(),
                4
            );
        }
    }
    #[test]
    fn switching_styles_removes_and_restores_glyphs() {
        let ctx = egui::Context::default();
        for ascii in [true, false, true] {
            configure(&ctx, ascii);
            let output = ctx.run(Default::default(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    ui.set_width(200.);
                    bar(ui, "Copy", 50, 100, true);
                    busy(ui);
                    comparison(ui, 10, 20);
                    let (r, _) = ui.allocate_exact_size(vec2(200., 12.), Sense::hover());
                    drive(ui, r, 50, 100, Color32::LIGHT_BLUE);
                    let (r, _) = ui.allocate_exact_size(vec2(200., 15.), Sense::hover());
                    categories(ui, r, &[(1, Color32::GREEN), (2, Color32::RED)]);
                });
            });
            assert_eq!(
                output
                    .shapes
                    .iter()
                    .any(|s| matches!(s.shape, egui::Shape::Text(_))),
                ascii
            );
            if !ascii {
                assert!(output.shapes.iter().any(|s|matches!(&s.shape,egui::Shape::Rect(t) if t.fill==Color32::LIGHT_BLUE && t.rect.width()==100.)));
            }
        }
    }
    #[test]
    fn compact_and_full_meters_fit() {
        let ctx = egui::Context::default();
        let _ = ctx.run(Default::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                for width in [1., 6., 42., 212., 540.] {
                    let r = Rect::from_min_size(ui.cursor().min, vec2(width, 12.));
                    for (free, total) in [(0, 0), (1, 0), (0, 100), (95, 100), (200, 100)] {
                        drive(ui, r, free, total, accent());
                    }
                    show(ui, width, 17., "Paused", 5, 10, Motion::Still);
                    show(ui, width, 13., "Scanning", 0, 0, Motion::Work);
                }
            });
        });
    }
}
