// SPDX-License-Identifier: MPL-2.0
//! Physical geometry shared by preview and GDI. All rectangles are in mm.
use super::*;
use egui::{Rect, Vec2};
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Scale {
    Fit,
    Actual,
    Percent(u32),
}
#[derive(Clone, Copy, Debug)]
pub(super) struct Layout {
    pub margins: [f32; 4], // left, top, right, bottom from paper edge
    pub scale: Scale,
    pub per: usize,
}
impl Default for Layout {
    fn default() -> Self {
        Self {
            margins: [0.; 4],
            scale: Scale::Fit,
            per: 1,
        }
    }
}
pub(super) struct Placement {
    pub target: Rect,
    pub uv: Rect,
    pub cropped: bool,
}
impl Profile {
    pub fn printable_mm(&self) -> Rect {
        let [x, y, w, h] = self.printable;
        let size = Vec2::from(self.mm);
        Rect::from_min_size((size * vec2(x, y)).to_pos2(), size * vec2(w, h))
    }
}
impl Layout {
    pub fn side_count(self, pages: usize) -> usize {
        pages.div_ceil(self.per)
    }
    pub fn sheets(self, pages: usize, sides: Sides) -> usize {
        self.side_count(pages)
            .div_ceil(if sides.duplex() { 2 } else { 1 })
    }
    pub fn cell(self, p: &Profile, index: usize) -> Result<Rect, &'static str> {
        let [l, t, r, b] = self.margins;
        let area = Rect::from_min_max(egui::pos2(l, t), egui::pos2(p.mm[0] - r, p.mm[1] - b))
            .intersect(p.printable_mm());
        let (cols, rows) = match self.per {
            1 => (1, 1),
            2 => (1, 2),
            4 => (2, 2),
            6 => (2, 3),
            9 => (3, 3),
            16 => (4, 4),
            _ => return Err("Invalid page layout."),
        };
        let (cols, rows) = if p.mm[0] > p.mm[1] {
            (rows, cols)
        } else {
            (cols, rows)
        };
        let grid = vec2(cols as f32, rows as f32);
        let gap = 2.;
        let stride = (area.size() + Vec2::splat(gap)) / grid;
        let size = stride - Vec2::splat(gap);
        if size.min_elem() < 1. {
            return Err("Reduce the margins or pages per sheet.");
        }
        let origin = area.min + stride * vec2((index % cols) as f32, (index / cols) as f32);
        Ok(Rect::from_min_size(origin, size))
    }
    pub fn place(self, p: &Profile, index: usize, source: Vec2) -> Result<Placement, &'static str> {
        let slot = self.cell(p, index)?;
        let factor = match self.scale {
            Scale::Fit => (slot.size() / source).min_elem(),
            Scale::Actual => 1.,
            Scale::Percent(percent) => percent as f32 / 100.,
        };
        let full = Rect::from_center_size(slot.center(), source * factor);
        let target = slot.intersect(full);
        let uv = egui::emath::RectTransform::from_to(
            full,
            Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1., 1.)),
        )
        .transform_rect(target);
        Ok(Placement {
            target,
            uv,
            cropped: full.width() > slot.width() + 0.01 || full.height() > slot.height() + 0.01,
        })
    }
}
impl Panel {
    pub(super) fn layout_controls(&mut self, ui: &mut egui::Ui) {
        let l = &mut self.layout;
        ui.strong("Pages per sheet");
        ui.horizontal(|ui| {
            for n in [1, 2, 4, 6, 9, 16] {
                ui.selectable_value(&mut l.per, n, n.to_string());
            }
        });
        ui.separator();
        ui.strong("Margins");
        ui.horizontal_wrapped(|ui| {
            for (name, mm) in [("Minimum", 0.), ("10 mm", 10.), ("20 mm", 20.)] {
                if ui.selectable_label(l.margins == [mm; 4], name).clicked() {
                    l.margins = [mm; 4];
                }
            }
        });
        egui::Grid::new("print-margins")
            .num_columns(4)
            .spacing(vec2(7., 6.))
            .show(ui, |ui| {
                for (i, name) in ["Left", "Top", "Right", "Bottom"].iter().enumerate() {
                    ui.label(*name);
                    ui.add(
                        egui::DragValue::new(&mut l.margins[i])
                            .speed(0.25)
                            .range(0.0..=999.)
                            .max_decimals(1)
                            .suffix(" mm"),
                    );
                    if i % 2 == 1 {
                        ui.end_row();
                    }
                }
            });
        ui.weak("The printer’s minimum margins always apply.");
        ui.separator();
        ui.strong("Scaling");
        ui.horizontal_wrapped(|ui| {
            ui.selectable_value(&mut l.scale, Scale::Fit, "Fit");
            ui.selectable_value(&mut l.scale, Scale::Actual, "Actual size");
            if ui
                .selectable_label(matches!(l.scale, Scale::Percent(_)), "Custom")
                .clicked()
                && !matches!(l.scale, Scale::Percent(_))
            {
                l.scale = Scale::Percent(100);
            }
        });
        if let Scale::Percent(v) = &mut l.scale {
            ui.add(egui::Slider::new(v, 10..=400).suffix("%"));
        }
        if l.scale != Scale::Fit {
            ui.weak("Scale is relative to the original page. Images use 96 dpi. Oversized content is cropped.");
        }
    }
}
