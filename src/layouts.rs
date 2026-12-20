// SPDX-License-Identifier: MPL-2.0
//! Virtualized file layouts. Geometry depends on viewport and index only:
//! thumbnails never reflow the grid or shift a selection under the pointer.
use super::*;

#[path = "miller.rs"]
pub(super) mod miller;
struct Geometry {
    mode: usize,
    lanes: usize,
    width: f32,
    height: f32,
}
impl Geometry {
    fn new(mode: usize, space: egui::Vec2, tile: f32) -> Self {
        let width = (space.x - 12.).max(40.);
        let tile = tile.clamp(80., 180.);
        match mode {
            1 => Self {
                mode,
                lanes: 1,
                width,
                height: 27.,
            },
            3 => Self {
                mode,
                lanes: (((space.y - 14.) / 34.).floor() as usize).max(1),
                width: width.min(246.),
                height: 34.,
            },
            _ => {
                let lanes = ((width / tile).floor() as usize).max(1);
                Self {
                    mode,
                    lanes,
                    width: width / lanes as f32,
                    height: tile + 29.,
                }
            }
        }
    }
    fn content(&self, count: usize) -> egui::Vec2 {
        let steps = count.div_ceil(self.lanes);
        if self.mode == 3 {
            vec2(steps as f32 * self.width, self.lanes as f32 * self.height)
        } else {
            let extra = if self.mode == 4 && steps % 2 == 1 {
                self.height * 0.25
            } else {
                0.
            };
            vec2(
                self.width * self.lanes as f32,
                self.height * steps as f32 + extra,
            )
        }
    }
    fn visible(&self, viewport: Rect, count: usize) -> std::ops::Range<usize> {
        let (lo, hi, step) = if self.mode == 3 {
            (viewport.left(), viewport.right(), self.width)
        } else {
            (viewport.top(), viewport.bottom(), self.height)
        };
        let margin = usize::from(self.mode == 4);
        let start = (lo / step).floor() as usize;
        let end = (hi / step).ceil() as usize;
        let first = start.saturating_sub(margin) * self.lanes;
        first.min(count)..((end + margin) * self.lanes).min(count)
    }
    fn cell(&self, pos: usize) -> Rect {
        let (group, lane) = (pos / self.lanes, pos % self.lanes);
        let (col, row) = if self.mode == 3 {
            (group, lane)
        } else {
            (lane, group)
        };
        let mut y = row as f32 * self.height;
        let mut height = self.height;
        if self.mode == 4 && self.lanes > 1 {
            // Vary the split within each pair of rows. Every column meets
            // again on the next pair, so lookup stays O(visible cells).
            let delta = self.height
                * match (col + row / 2) % 4 {
                    0 => 0.23,
                    1 => -0.18,
                    2 => 0.10,
                    _ => -0.08,
                };
            if row.is_multiple_of(2) {
                height += delta
            } else {
                y += delta;
                height -= delta
            }
        }
        let inset = if matches!(self.mode, 2 | 4) { 3.5 } else { 1. };
        Rect::from_min_size(pos2(col as f32 * self.width, y), vec2(self.width, height))
            .shrink(inset)
    }
}
pub(super) fn shortcut_icon(ui: &Ui, row: &FileRow, center: egui::Pos2, side: f32) -> bool {
    let Some(tex) = crate::thumbs::get(ui.ctx(), row) else {
        return false;
    };
    ui.painter().image(
        tex.id(),
        Rect::from_center_size(center, egui::Vec2::splat(side)),
        Rect::from_min_max(pos2(0., 0.), pos2(1., 1.)),
        C::WHITE,
    );
    true
}
pub(super) fn glyph(row: &FileRow) -> (&'static str, C) {
    if row.dir {
        return ("\u{e8b7}", C::from_rgb(255, 201, 101));
    }
    match row.kind.as_str() {
        "JPEG" | "PNG" | "JPG" | "GIF" | "BMP" | "ICO" | "WEBP" => {
            ("\u{eb9f}", C::from_rgb(115, 228, 174))
        }
        ext if crate::music::supports(ext) => ("\u{e8d6}", MUSIC),
        ext if crate::media::video(ext) => ("\u{e714}", VIDEO),
        "ZIP" | "7Z" | "TAR" | "RAR" | "GZ" => ("\u{e7b8}", C::from_rgb(241, 173, 104)),
        "RS" | "CS" | "TS" | "PY" | "CSS" | "JS" | "HTML" | "JSON" => {
            ("\u{e943}", C::from_rgb(195, 155, 255))
        }
        "LNK" => ("\u{e8a7}", C::LIGHT_BLUE),
        "PDF" => ("\u{ea90}", C::LIGHT_RED),
        "XLSX" | "CSV" | "TSV" => ("\u{e80a}", C::from_rgb(94, 211, 159)),
        _ => ("\u{e8a5}", C::from_rgb(150, 198, 251)),
    }
}
pub(super) fn caption(ui: &Ui, box_: Rect, text: &str, center: bool, size: f32, tint: C) {
    filtered_caption(ui, box_, text, center, size, tint, &[]);
}
pub(super) fn filtered_caption(
    ui: &Ui,
    box_: Rect,
    text: &str,
    center: bool,
    size: f32,
    tint: C,
    terms: &[String],
) {
    if box_.width() < 6. {
        return;
    }
    let mut job = crate::matches::job(text, terms, FontId::proportional(size), tint);
    job.wrap.max_width = box_.width();
    job.wrap.max_rows = 1;
    job.wrap.break_anywhere = true;
    let galley = ui.fonts(|f| f.layout_job(job));
    let x = if center {
        box_.center().x - galley.size().x / 2.
    } else {
        box_.left()
    };
    ui.painter()
        .with_clip_rect(box_.intersect(ui.clip_rect()))
        .galley(
            pos2(x, box_.center().y - galley.size().y / 2.),
            galley,
            tint,
        );
}
fn paint(
    ui: &Ui,
    row: &FileRow,
    r: Rect,
    mode: usize,
    selected: bool,
    hover: bool,
    terms: &[String],
) {
    let tile = matches!(mode, 2 | 4);
    let p = ui.painter();
    if tile {
        glass(ui, r, selected || hover);
    } else if selected || hover {
        p.rect_filled(
            r,
            5.,
            if selected {
                ui.visuals().selection.bg_fill
            } else {
                frost(24)
            },
        );
    }
    if selected {
        if tile {
            p.rect_stroke(
                r,
                9.,
                Stroke::new(1.5_f32, accent()),
                egui::StrokeKind::Inside,
            );
        } else {
            p.rect_filled(
                Rect::from_center_size(r.left_center() + vec2(2., 0.), vec2(3., r.height() * 0.64)),
                2.,
                accent(),
            );
        }
    }
    let (symbol_name, tint) = glyph(row);
    let image = if tile {
        Rect::from_min_max(r.min + vec2(7., 7.), r.max - vec2(7., 32.))
    } else {
        Rect::from_center_size(
            r.left_center() + vec2(17., 0.),
            egui::Vec2::splat(if mode == 1 { 19. } else { 23. }),
        )
    };
    let album = tile && crate::music::supports(&row.kind);
    let texture = if (crate::devices::virtual_path(&row.path)
        || row.dir
        || album
        || symbol_name == "\u{eb9f}"
        || row.kind == "LNK"
        || crate::media::video(&row.kind))
        && ui.is_rect_visible(image)
    {
        if crate::devices::virtual_path(&row.path) {
            crate::devices::thumbnail(ui.ctx(), row)
        } else {
            crate::thumbs::get(ui.ctx(), row)
        }
    } else {
        None
    };
    if let Some(texture) = texture {
        let size = texture.size_vec2().max(egui::Vec2::splat(1.));
        let limit = if tile && row.kind == "LNK" { 0.74 } else { 1. };
        let scale = limit * (image.width() / size.x).min(image.height() / size.y);
        let bounds = if album {
            let edge = image.width().min(image.height());
            let square = Rect::from_center_size(image.center(), egui::Vec2::splat(edge));
            crate::music::paint_cover(ui, &texture, square, 8);
            square
        } else {
            p.image(
                texture.id(),
                Rect::from_center_size(image.center(), size * scale),
                Rect::from_min_max(pos2(0., 0.), pos2(1., 1.)),
                C::WHITE,
            );
            Rect::from_center_size(image.center(), size * scale)
        };
        if tile && bounds.width() > 32. && bounds.height() > 22. {
            let side = (bounds.width() * 0.24).clamp(12., 18.);
            let center = bounds.left_bottom() + vec2(0.42, -0.42) * side;
            if row.kind == "LNK" {
                p.rect_filled(
                    Rect::from_center_size(center, egui::Vec2::splat(side)),
                    3.,
                    C::from_rgb(240, 246, 255),
                );
                symbol(
                    ui,
                    center,
                    "\u{e8a7}",
                    side * 0.86,
                    C::from_rgb(29, 88, 157),
                );
            } else if album {
                let center = bounds.left_bottom() + vec2(12., -12.);
                p.circle_filled(center, 9., C::from_black_alpha(192));
                symbol(ui, center, "\u{e8d6}", 12., C::WHITE);
            } else if crate::media::video(&row.kind) {
                let center = bounds.left_bottom() + vec2(12., -12.);
                p.circle_filled(center, 8., C::from_black_alpha(175));
                p.add(egui::Shape::convex_polygon(
                    vec![
                        center + vec2(-2., -4.),
                        center + vec2(4., 0.),
                        center + vec2(-2., 4.),
                    ],
                    C::WHITE,
                    Stroke::NONE,
                ));
            }
        }
    } else {
        let side = image.width().min(image.height());
        if tile && !row.dir {
            let badge = Rect::from_center_size(image.center(), egui::Vec2::splat(side * 0.74));
            p.rect_filled(badge, 10., tint.gamma_multiply(0.13));
        }
        let size = if tile {
            (side * if row.dir { 0.69 } else { 0.45 }).min(84.)
        } else {
            side * 0.87
        };
        symbol(ui, image.center(), symbol_name, size, tint);
    }
    if tile {
        let area = Rect::from_min_max(pos2(r.left() + 6., r.bottom() - 30.), r.max - vec2(6., 3.));
        filtered_caption(ui, area, &row.name, true, 13.5, ink(), terms);
    } else {
        let show_size = mode == 1 && r.width() > 320. && !row.dir;
        let name = Rect::from_min_max(
            r.min + vec2(33., 0.),
            r.max - vec2(if show_size { 96. } else { 5. }, 0.),
        );
        filtered_caption(ui, name, &row.name, false, 14., ink(), terms);
        if show_size {
            caption(
                ui,
                Rect::from_min_max(pos2(r.right() - 89., r.top()), r.max),
                &bytes(row.len),
                false,
                12.,
                muted(),
            );
        }
    }
}
pub(super) fn listing(
    ui: &mut Ui,
    t: &mut Tab,
    drag: &mut Option<(usize, Vec<PathBuf>)>,
    id: usize,
) -> Option<Action> {
    if t.visible.is_empty() {
        ui.weak(if t.pending.is_some() {
            "Opening folder…"
        } else if t.unavailable {
            "Folder unavailable. Press F5 to retry."
        } else if t.query.is_empty() {
            "This folder is empty."
        } else {
            "No matches."
        });
        return None;
    }
    let terms = [t.query.to_lowercase()];
    let local_column = t.layout == 3 && !crate::devices::virtual_path(&t.at);
    let mode = if local_column { 1 } else { t.layout };
    let geometry = Geometry::new(mode, ui.available_size(), t.tile_size);
    t.lanes = geometry.lanes;
    let mut scroll = if mode == 3 {
        egui::ScrollArea::horizontal().horizontal_scroll_offset(t.position.scroll)
    } else {
        egui::ScrollArea::vertical().vertical_scroll_offset(t.position.scroll)
    };
    if let Some(index) = t.reveal_match() {
        let offset = geometry.cell(index).center().to_vec2() - ui.available_size() * 0.5;
        scroll = if mode == 3 {
            scroll.horizontal_scroll_offset(offset.x.max(0.))
        } else {
            scroll.vertical_scroll_offset(offset.y.max(0.))
        };
    }
    let mut action = None;
    let bounds = ui.available_rect_before_wrap();
    let output = scroll
        .drag_to_scroll(false)
        .id_salt(("files", id, t.layout, &t.at, &t.query))
        .auto_shrink([false, false])
        .show_viewport(ui, |ui, viewport| {
            let marquee = pointer::BoxSelect::begin(ui, t, id, bounds);
            let origin = ui.min_rect().min.to_vec2();
            ui.set_min_size(geometry.content(t.visible.len()));
            for pos in geometry.visible(viewport, t.visible.len()) {
                let r = geometry.cell(pos).translate(origin);
                if !ui.is_rect_visible(r) {
                    continue;
                }
                let idx = t.visible[pos];
                let (response, starting) =
                    pointer::item(ui, r, ui.id().with(("file", id, &t.rows[idx].path)), t, idx);
                if let Some(m) = &marquee {
                    m.hit(t, r, pos);
                }
                if t.rows[idx].dir {
                    if local_column {
                        pointer::column_target(&response, &t.rows[idx].path);
                    } else {
                        pointer::target(&response, &t.rows[idx].path);
                    }
                }
                if response.clicked()
                    || ((response.secondary_clicked() || starting) && !t.selected.contains(&idx))
                {
                    let m = ui.input(|i| i.modifiers);
                    t.select(pos, m.ctrl, m.shift);
                }
                if starting {
                    *drag = Some((id, t.paths()));
                }
                if response.double_clicked()
                    || (local_column
                        && t.rows[idx].dir
                        && response.clicked()
                        && ui.input(|i| i.modifiers.is_none()))
                {
                    action = Some(Action::Open(t.rows[idx].path.clone()));
                }
                if response.secondary_clicked() {
                    action = Some(Action::Context(
                        response.interact_pointer_pos().unwrap_or(r.center()),
                    ));
                }
                paint(
                    ui,
                    &t.rows[idx],
                    r,
                    t.layout,
                    t.selected.contains(&idx),
                    response.hovered(),
                    &terms,
                );
                if marquee.is_none() && drag.is_none() {
                    response.on_hover_text(&t.rows[idx].name);
                }
            }
            if let Some(m) = marquee {
                m.paint(ui, t.selected.len());
            }
        });
    let horizontal = mode == 3;
    t.position.scroll = pointer::offset(
        ui,
        output.inner_rect,
        if horizontal {
            output.state.offset.x
        } else {
            output.state.offset.y
        },
        horizontal,
        drag.is_some(),
    );
    action
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "local fixture containing a tagged song over 4 MiB and untagged FLAC"]
    fn music_tiles() {
        let Some(dir) = std::env::var_os("ORBIT_TILE_TEST") else {
            return;
        };
        let ctx = Context::default();
        crate::view::theme(&ctx);
        let rows = crate::model::list(Path::new(&dir)).unwrap();
        let tagged = rows.iter().find(|r| r.name == "Blue Hour.mp3").unwrap();
        let bare = rows.iter().find(|r| r.name == "Untitled.flac").unwrap();
        assert!(tagged.len > 4 * 1024 * 1024);
        assert!(crate::music::thumbnail(&bare.path).is_none());
        let start = std::time::Instant::now();
        let texture = loop {
            if let Some(tex) = crate::thumbs::get(&ctx, tagged) {
                break tex;
            }
            assert!(start.elapsed() < std::time::Duration::from_secs(8));
            std::thread::sleep(std::time::Duration::from_millis(70));
        };
        assert!(texture.size().iter().all(|n| *n > 0 && *n <= 192));
        for mode in 1..=4 {
            let out = ctx.run(Default::default(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    paint(
                        ui,
                        tagged,
                        Rect::from_min_size(pos2(20., 20.), vec2(120., 149.)),
                        mode,
                        false,
                        false,
                        &[],
                    );
                });
            });
            let meshes = ctx.tessellate(out.shapes, out.pixels_per_point);
            assert_eq!(meshes.iter().any(|m|matches!(&m.primitive,egui::epaint::Primitive::Mesh(mesh) if mesh.texture_id==texture.id())),matches!(mode,2|4));
        }
        assert_eq!(crate::thumbs::get(&ctx, tagged).unwrap().id(), texture.id());
    }
    #[test]
    fn large_folders_have_bounded_visible_ranges_and_no_missing_cells() {
        for mode in 1..=4 {
            for tile in [80., 120., 180.] {
                let space = vec2(740., 510.);
                let grid = Geometry::new(mode, space, tile);
                let content = grid.content(100_000);
                for i in [0, 1, 7, 975, 51000, 99999] {
                    let item = grid.cell(i);
                    let viewport = Rect::from_center_size(item.center(), space);
                    let range = grid.visible(viewport, 100_000);
                    assert!(range.len() < 128);
                    assert!(range.contains(&i));
                    assert!(item.right() <= content.x + 0.1 && item.bottom() <= content.y + 0.1);
                    assert!(!item.intersects(grid.cell(i + grid.lanes)));
                    assert!(!item.intersects(grid.cell(i + 1)));
                }
            }
        }
    }

    fn render(
        ctx: &Context,
        t: &mut Tab,
        events: Vec<egui::Event>,
    ) -> (egui::FullOutput, Option<Action>) {
        let raw = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(550., 410.))),
            events,
            ..Default::default()
        };
        let mut action = None;
        let output = ctx.run(raw, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                action = listing(ui, t, &mut None, 7);
            });
        });
        (output, action)
    }
    #[test]
    fn secondary_click_selects_the_visible_sorted_row_in_every_layout() {
        for mode in 1..=4 {
            let ctx = Context::default();
            theme(&ctx);
            let mut t = Tab::new(PathBuf::from(r"C:\demo"));
            t.layout = mode;
            for name in ["Zed", "Alpha", "Bravo"] {
                std::sync::Arc::make_mut(&mut t.rows).push(FileRow {
                    availability: crate::cloud::State::Local,
                    path: t.at.join(name),
                    name: name.into(),
                    lower: name.to_lowercase(),
                    dir: true,
                    len: 0,
                    date: String::new(),
                    kind: "Folder".into(),
                    modified: 0,
                });
            }
            t.filter();
            assert_eq!(t.visible[0], 1);
            render(&ctx, &mut t, vec![]);
            let out = render(&ctx, &mut t, vec![]).0;
            let pos = out
                .shapes
                .iter()
                .find_map(|s| match &s.shape {
                    egui::Shape::Text(txt) if txt.galley.text() == "Alpha" => {
                        Some(Rect::from_min_size(txt.pos, txt.galley.size()).center())
                    }
                    _ => None,
                })
                .expect("visible row");
            for pressed in [true, false] {
                let events = vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        pressed,
                        button: egui::PointerButton::Secondary,
                        modifiers: Default::default(),
                    },
                ];
                let (_, action) = render(&ctx, &mut t, events);
                if !pressed {
                    assert!(matches!(action, Some(Action::Context(_))), "layout {mode}");
                }
            }
            assert_eq!(t.paths(), vec![t.at.join("Alpha")]);
        }
    }
}
