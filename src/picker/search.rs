// SPDX-License-Identifier: MPL-2.0
use super::*;
use crate::{
    index::{Filter, Hit, PickerResults},
    search::Kind,
};

pub(super) struct Search {
    filter: Filter,
    results: PickerResults,
    selected: usize,
    scroll: bool,
    enter: bool,
}
impl Search {
    pub fn new(mode: Mode) -> Self {
        let mut filter = Filter::default();
        match mode {
            Mode::Folder => filter.kind = Kind::Folders,
            Mode::Wallpaper => {
                filter.allowed_extensions = PICTURES.iter().map(|s| s.to_string()).collect()
            }
            Mode::Disk => {
                filter.allowed_extensions = ["iso", "vhd", "vhdx"].map(String::from).into()
            }
            Mode::Application => filter.allowed_extensions = vec!["exe".into()],
            Mode::Compare | Mode::Upload | Mode::Archive => {}
        }
        Self {
            filter,
            results: Default::default(),
            selected: 0,
            scroll: false,
            enter: false,
        }
    }
    pub fn active(&self) -> bool {
        !self.filter.text.trim().is_empty()
    }
    pub fn bar(&mut self, ui: &mut egui::Ui, mode: Mode, at: &Path) {
        let focus = ui.input_mut(|i| i.consume_key(egui::Modifiers::CTRL, egui::Key::P));
        let mut clear = self.active()
            && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
        self.enter = false;
        ui.horizontal(|ui| {
            let (r, _) = ui.allocate_exact_size(egui::vec2(20., 30.), egui::Sense::hover());
            view::symbol(ui, r.center(), "\u{e721}", 16., view::muted());
            let field = ui.add(
                egui::TextEdit::singleline(&mut self.filter.text)
                    .desired_width((ui.available_width() - 68.).max(60.))
                    .char_limit(1024)
                    .hint_text("Search the index  ·  Ctrl+P")
                    .margin(egui::vec2(8., 6.)),
            );
            if focus {
                field.request_focus();
            }
            self.enter = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if field.changed() {
                self.selected = 0;
                self.scroll = true;
            }
            field.on_hover_text(
                "Search indexed locations · drive:d  folder:photos  ext:iso  path:downloads",
            );
            clear |= ui.button("Clear").clicked();
        });
        if clear || (!self.active() && !self.results.status.is_empty()) {
            *self = Self::new(mode);
        }
        if !self.active() {
            return;
        }
        let mut changed = false;
        ui.horizontal_wrapped(|ui| {
            changed |= ui
                .selectable_value(&mut self.filter.scope, None, "All locations")
                .changed();
            changed |= ui
                .selectable_value(&mut self.filter.scope, Some(at.to_owned()), "This folder")
                .changed();
            if mode != Mode::Folder {
                ui.separator();
                for kind in [Kind::All, Kind::Files, Kind::Folders] {
                    changed |= ui
                        .selectable_value(&mut self.filter.kind, kind, kind.label())
                        .changed();
                }
            }
        });
        if changed {
            self.selected = 0;
            self.scroll = true;
        }
        self.results.update(ui.ctx(), &self.filter);
        if !self.results.hits.is_empty() {
            let last = self.results.hits.len() - 1;
            self.selected = self.selected.min(last);
            if ui.input(|i| i.key_pressed(egui::Key::ArrowDown)) {
                self.selected = (self.selected + 1).min(last);
                self.scroll = true;
            }
            if ui.input(|i| i.key_pressed(egui::Key::ArrowUp)) {
                self.selected = self.selected.saturating_sub(1);
                self.scroll = true;
            }
        }
    }
    pub fn list(&mut self, ui: &mut egui::Ui) -> Option<Hit> {
        if !self.results.status.is_empty() {
            ui.weak(&self.results.status);
        }
        let hits = &self.results.hits;
        if hits.is_empty() {
            if self.results.status.is_empty() {
                ui.weak("No indexed matches. Try another name or scope.");
            }
            return None;
        }
        let mut opened = self.enter.then(|| hits[self.selected].clone());
        let mut area = egui::ScrollArea::vertical().id_salt("picker-search-hits");
        if self.scroll {
            let pitch = 46. + ui.spacing().item_spacing.y;
            area = area.vertical_scroll_offset(
                ((self.selected as f32 + 0.5) * pitch - ui.available_height() / 2.).max(0.),
            );
            self.scroll = false;
        }
        let terms = crate::index::highlight_terms(&self.filter);
        area.show_rows(ui, 46., hits.len(), |ui, range| {
            for n in range {
                let hit = &hits[n];
                let (r, b) = ui.allocate_exact_size(
                    egui::vec2(ui.available_width(), 46.),
                    egui::Sense::click(),
                );
                if b.hovered() || n == self.selected {
                    ui.painter().rect_filled(
                        r,
                        6.,
                        if n == self.selected {
                            ui.visuals().selection.bg_fill
                        } else {
                            ui.visuals().widgets.hovered.bg_fill
                        },
                    );
                }
                let (glyph, tint) = if hit.dir {
                    ("\u{e8b7}", Color32::GOLD)
                } else {
                    ("\u{e8a5}", Color32::LIGHT_BLUE)
                };
                view::symbol(ui, r.left_center() + egui::vec2(17., 0.), glyph, 17., tint);
                let mut text = r;
                text.min.x += 35.;
                let name = hit.path.file_name().unwrap_or_default().to_string_lossy();
                let parent = hit.path.parent().unwrap_or(Path::new("")).to_string_lossy();
                b.widget_info(|| {
                    egui::WidgetInfo::selected(
                        egui::WidgetType::SelectableLabel,
                        true,
                        n == self.selected,
                        hit.path.display().to_string(),
                    )
                });
                view::match_caption(
                    ui,
                    egui::Rect::from_min_max(text.min, egui::pos2(text.right(), r.center().y + 1.)),
                    &name,
                    &terms,
                );
                view::bin_caption(
                    ui,
                    egui::Rect::from_min_max(egui::pos2(text.left(), r.center().y), text.max),
                    &parent,
                    false,
                );
                if b.on_hover_text(hit.path.display().to_string()).clicked() {
                    opened = Some(hit.clone());
                }
            }
        });
        opened
    }
}

#[test]
fn picker_keyboard_search_and_escape() {
    use egui::{Event, Key, Modifiers};
    let ctx = Context::default();
    crate::view::theme(&ctx);
    let at = std::env::current_dir().unwrap();
    let mut slot = Some(Picker::new(Mode::Disk, Some(&at)));
    let frame = |slot: &mut Option<Picker>, events: Vec<Event>| {
        let mut path = None;
        let _ = ctx.run(
            egui::RawInput {
                events,
                ..Default::default()
            },
            |ctx| {
                path = Picker::show(slot, ctx, &at, &[], &[]);
            },
        );
        path
    };
    let key = |key, modifiers| Event::Key {
        key,
        modifiers,
        physical_key: None,
        pressed: true,
        repeat: false,
    };
    for _ in 0..3 {
        frame(&mut slot, vec![]);
    }
    frame(&mut slot, vec![key(Key::P, Modifiers::CTRL)]);
    frame(&mut slot, vec![Event::Text("sample".into())]);
    assert!(slot.as_ref().unwrap().search.active());
    frame(&mut slot, vec![key(Key::Escape, Modifiers::NONE)]);
    assert!(!slot.as_ref().unwrap().search.active());
    frame(&mut slot, vec![key(Key::P, Modifiers::CTRL)]);
    frame(&mut slot, vec![Event::Text("sample".into())]);
    let search = &mut slot.as_mut().unwrap().search;
    assert!(search.active());
    search.results.hits = ["a", "b"]
        .map(|folder| Hit {
            path: at.join(folder).join("sample.iso"),
            dir: false,
        })
        .into();
    frame(&mut slot, vec![key(Key::ArrowDown, Modifiers::NONE)]);
    let path = frame(&mut slot, vec![key(Key::Enter, Modifiers::NONE)]);
    assert_eq!(path, Some(at.join("b").join("sample.iso")));
    assert!(slot.is_none());
}
