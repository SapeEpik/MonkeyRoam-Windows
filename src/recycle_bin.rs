// SPDX-License-Identifier: MPL-2.0
use super::*;
use bin_shell::{Entry, Request, Snapshot, Task};
use egui::{vec2, Color32 as C, RichText, Ui};
use std::collections::BTreeSet;

#[derive(Default)]
pub(super) struct Bin {
    pub open: bool,
    rows: Vec<Entry>,
    visible: Vec<usize>,
    selected: BTreeSet<usize>,
    anchor: Option<usize>,
    filter: String,
    sort: usize,
    descending: bool,
    review: Option<Request>,
    pending: Option<Receiver<Result<Snapshot, String>>>,
    message: String,
    pub writing: bool,
}
fn date(value: u64) -> String {
    if value == 0 {
        return "—".into();
    }
    chrono::DateTime::from_timestamp((value / 10_000_000) as i64 - 11644473600, 0)
        .map(|d| {
            d.with_timezone(&chrono::Local)
                .format("%Y-%m-%d  %H:%M")
                .to_string()
        })
        .unwrap_or_default()
}
impl Bin {
    pub fn reviewing(&self) -> bool {
        self.review.is_some()
    }
    pub fn show(&mut self, ctx: &Context, demo: bool) {
        *self = Self {
            open: true,
            sort: 2,
            descending: true,
            ..Default::default()
        };
        if demo {
            for (i, (name, dir, kind, size)) in [
                ("Sunset study.png", "Pictures", "PNG image", 3600235),
                ("Launch notes.txt", "Documents", "Text document", 3244),
                ("Website backup.zip", "Downloads", "ZIP archive", 19238402),
                ("Concept art", "Pictures", "Folder", 34899735),
                ("Budget.xlsx", "Documents", "Spreadsheet", 618244),
                ("Interview.flac", "Music", "Audio", 27418321),
                ("Brand guide.pdf", "Desktop", "PDF document", 987321),
            ]
            .into_iter()
            .enumerate()
            {
                self.rows.push(Entry {
                    id: vec![i as u8],
                    name: name.into(),
                    parent: format!(r"C:\Studio\{dir}"),
                    deleted: 134105664000000000 - i as u64 * 811000000000,
                    size: Some(size),
                    kind: kind.into(),
                });
            }
            self.rebuild();
            self.selected.insert(1);
        } else {
            self.start(ctx, None);
        }
    }
    fn start(&mut self, ctx: &Context, request: Option<Request>) {
        if self.pending.is_some() {
            return;
        }
        self.writing = request.is_some();
        let (tx, rx) = std::sync::mpsc::channel();
        self.pending = Some(rx);
        self.message.clear();
        self.selected.clear();
        self.anchor = None;
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(bin_shell::run(request));
            ctx.request_repaint();
        });
    }
    fn poll(&mut self) {
        if let Some(rx) = &self.pending {
            let result = match rx.try_recv() {
                Ok(result) => result,
                Err(mpsc::TryRecvError::Empty) => return,
                Err(_) => Err("Operation interrupted. Refresh to check the bin.".into()),
            };
            self.pending = None;
            self.writing = false;
            match result {
                Ok(data) => {
                    self.rows = data.entries;
                    self.message = data.message;
                }
                Err(e) => {
                    self.rows.clear();
                    self.message = e;
                }
            }
            self.rebuild();
        }
    }
    fn rebuild(&mut self) {
        let q = self.filter.trim().to_lowercase();
        self.visible = self
            .rows
            .iter()
            .enumerate()
            .filter(|(_, r)| {
                q.is_empty()
                    || [&r.name, &r.parent, &r.kind]
                        .iter()
                        .any(|v| v.to_lowercase().contains(&q))
            })
            .map(|(i, _)| i)
            .collect();
        let rows = &self.rows;
        self.visible.sort_by_cached_key(|&i| {
            let e = &rows[i];
            match self.sort {
                0 => (0, e.name.to_lowercase()),
                1 => (0, e.parent.to_lowercase()),
                2 => (e.deleted, String::new()),
                3 => (e.size.unwrap_or_default(), String::new()),
                _ => (0, e.kind.to_lowercase()),
            }
        });
        if self.descending {
            self.visible.reverse();
        }
        self.anchor = None;
        self.selected.clear();
    }
    fn select(&mut self, pos: usize, ctrl: bool, shift: bool) {
        let id = self.visible[pos];
        if !ctrl {
            self.selected.clear();
        }
        if shift {
            let first = self.anchor.unwrap_or(pos);
            self.selected
                .extend(&self.visible[first.min(pos)..=first.max(pos)]);
        } else {
            if !self.selected.insert(id) {
                self.selected.remove(&id);
            }
            self.anchor = Some(pos);
        }
    }
    fn ask(&mut self, task: Task) {
        if self.pending.is_some() || self.review.is_some() {
            return;
        }
        let targets = if task == Task::Empty {
            self.rows.clone()
        } else {
            self.selected
                .iter()
                .map(|&id| self.rows[id].clone())
                .collect()
        };
        if !targets.is_empty() {
            self.review = Some(Request { task, targets });
        }
    }
    fn confirmation(&mut self, ctx: &Context, demo: bool) {
        let Some(req) = &self.review else { return };
        let n = req.targets.len();
        let (title,action,detail)=match req.task{
        Task::Empty=>("Empty Recycle Bin?","Empty bin","Every listed item across available drives will be permanently deleted, including items hidden by the filter. This cannot be undone."),
        Task::Delete=>("Permanently delete selection?","Delete permanently","These items and any contents will be permanently deleted. This cannot be undone."),
        Task::Restore=>("Restore selection?","Restore","Return items to their original folders. Windows can rename items to avoid overwriting existing files.")};
        let mut accept = false;
        let mut cancel = false;
        let modal = egui::Modal::new("bin-confirm".into()).show(ctx, |ui| {
            ui.set_width(470.);
            ui.heading(title);
            ui.label(detail);
            ui.add_space(6.);
            ui.strong(format!("{n} selected"));
            egui::ScrollArea::vertical()
                .max_height(155.)
                .show_rows(ui, 20., n, |ui, range| {
                    for i in range {
                        let e = &req.targets[i];
                        let text = format!("{}   ·   {}", e.name, e.parent);
                        ui.add(egui::Label::new(&text).truncate())
                            .on_hover_text(text);
                    }
                });
            ui.separator();
            ui.horizontal(|ui| {
                cancel = ui.button("Cancel").clicked();
                accept = ui
                    .button(RichText::new(action).color(if req.task == Task::Restore {
                        view::accent()
                    } else {
                        C::LIGHT_RED
                    }))
                    .clicked();
            });
        });
        if modal.should_close() || cancel {
            self.review = None
        } else if accept {
            let req = self.review.take();
            if demo {
                self.message = "Preview only".into();
            } else {
                self.start(ctx, req);
            }
        }
    }
    pub fn draw(&mut self, ui: &mut Ui, demo: bool, locked: bool) -> Option<Action> {
        let ctx = ui.ctx().clone();
        self.poll();
        let mut leave = false;
        let mut refresh = false;
        let mut task = None;
        let busy = self.pending.is_some();
        let input = self.review.is_none() && !ctx.wants_keyboard_input();
        let can_change = !locked && !busy;
        ui.horizontal(|ui| {
            let (r, _) = ui.allocate_exact_size(vec2(34., 38.), egui::Sense::hover());
            view::symbol(ui, r.center(), "\u{e74d}", 24., view::accent());
            ui.label(RichText::new("Recycle Bin").size(23.).strong());
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                leave = ui
                    .add_enabled(!self.writing, egui::Button::new("Back"))
                    .clicked();
                refresh = ui
                    .add_enabled(!busy, egui::Button::new("Refresh"))
                    .clicked();
                let b = ui.add_sized(
                    [ui.available_width().min(310.), 30.],
                    egui::TextEdit::singleline(&mut self.filter)
                        .hint_text("Filter deleted items…")
                        .margin(vec2(9., 6.)),
                );
                if b.changed() {
                    self.rebuild();
                }
                if ctx.input(|i| i.modifiers.ctrl && i.key_pressed(Key::F)) {
                    b.request_focus();
                }
            });
        });
        ui.add_space(6.);
        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled(
                    !busy && !self.visible.is_empty(),
                    egui::Button::new(
                        if self.selected.len() == self.visible.len() && !self.visible.is_empty() {
                            "Clear selection"
                        } else {
                            "Select all"
                        },
                    ),
                )
                .clicked()
            {
                if self.selected.len() == self.visible.len() {
                    self.selected.clear()
                } else {
                    self.selected = self.visible.iter().copied().collect();
                }
                self.anchor = None;
            }
            let any = can_change && !self.selected.is_empty();
            if ui
                .add_enabled(
                    any,
                    egui::Button::new(RichText::new("Restore").color(view::accent()).strong()),
                )
                .clicked()
            {
                task = Some(Task::Restore);
            }
            if ui
                .add_enabled(any, egui::Button::new("Delete permanently"))
                .clicked()
            {
                task = Some(Task::Delete);
            }
            ui.separator();
            if ui
                .add_enabled(
                    can_change && !self.rows.is_empty(),
                    egui::Button::new(RichText::new("Empty Recycle Bin").color(C::LIGHT_RED)),
                )
                .clicked()
            {
                task = Some(Task::Empty);
            }
            if busy {
                ui.spinner();
                ui.label(if self.writing {
                    "Updating…"
                } else {
                    "Reading…"
                });
            }
        });
        if input && !busy {
            leave |= ctx.input(|i| {
                i.key_pressed(Key::Escape) || i.modifiers.alt && i.key_pressed(Key::ArrowLeft)
            });
            refresh |= ctx.input(|i| i.key_pressed(Key::F5));
            if ctx.input(|i| i.modifiers.ctrl && i.key_pressed(Key::A)) {
                self.selected = self.visible.iter().copied().collect();
            }
            if can_change && ctx.input(|i| i.key_pressed(Key::Delete)) {
                task = Some(Task::Delete);
            }
        }
        if !self.message.is_empty() {
            ui.add(egui::Label::new(&self.message).truncate())
                .on_hover_text(&self.message);
        }
        ui.add_space(6.);
        let w = (ui.available_width() - 14.).max(350.);
        let kind = if w >= 830. { 140. } else { 0. };
        let size = if w >= 550. { 80. } else { 0. };
        let time = if w >= 485. { 137. } else { 0. };
        let rem = w - size - time - kind;
        let widths = [(rem * 0.49).floor(), (rem * 0.51).floor(), time, size, kind];
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 0.;
            for (i, (label, width)) in ["Name", "Original location", "Date deleted", "Size", "Type"]
                .iter()
                .zip(widths)
                .enumerate()
            {
                if width == 0. {
                    continue;
                }
                let arrow = if i != self.sort {
                    ""
                } else if self.descending {
                    " ↓"
                } else {
                    " ↑"
                };
                let (r, b) = ui.allocate_exact_size(vec2(width, 26.), egui::Sense::click());
                let name = format!("{label}{arrow}");
                b.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, &name));
                ui.painter().text(
                    r.left_center() + vec2(if i == 0 { 34. } else { 7. }, 0.),
                    egui::Align2::LEFT_CENTER,
                    name,
                    egui::FontId::proportional(14.),
                    if i == self.sort || b.hovered() {
                        view::accent()
                    } else {
                        view::muted()
                    },
                );
                if b.clicked() {
                    self.descending = if self.sort == i {
                        !self.descending
                    } else {
                        i == 2
                    };
                    self.sort = i;
                    self.rebuild();
                }
            }
        });
        ui.separator();
        let scroll_height = (ui.available_height() - 34.).max(44.);
        if self.visible.is_empty() && !busy {
            ui.vertical_centered(|ui| {
                ui.add_space(22.);
                ui.heading(if !self.rows.is_empty() {
                    "No matches"
                } else if self.message.is_empty()
                    || self.message.starts_with("Restored")
                    || self.message.starts_with("Permanently deleted")
                {
                    "Recycle Bin is empty"
                } else {
                    "Refresh to check the bin"
                });
            });
        } else {
            ui.spacing_mut().item_spacing.y = 2.;
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .max_height(scroll_height)
                .show_rows(ui, 34., self.visible.len(), |ui, range| {
                    for pos in range {
                        let idx = self.visible[pos];
                        let (r, b) = ui.allocate_exact_size(vec2(w, 34.), egui::Sense::click());
                        if !busy
                            && (b.clicked()
                                || b.secondary_clicked() && !self.selected.contains(&idx))
                        {
                            let m = ui.input(|i| i.modifiers);
                            self.select(pos, m.ctrl, m.shift);
                        }
                        let e = &self.rows[idx];
                        let selected = self.selected.contains(&idx);
                        if selected || b.hovered() {
                            ui.painter().rect_filled(
                                r,
                                7.,
                                if selected {
                                    ui.visuals().selection.bg_fill
                                } else {
                                    ui.visuals().widgets.hovered.weak_bg_fill
                                },
                            );
                        }
                        let check = ui.interact(
                            egui::Rect::from_center_size(
                                r.left_center() + vec2(16., 0.),
                                vec2(24., 26.),
                            ),
                            ui.id().with(("check", idx)),
                            egui::Sense::click(),
                        );
                        view::symbol(
                            ui,
                            check.rect.center(),
                            if selected { "\u{e73d}" } else { "\u{e739}" },
                            15.,
                            if selected {
                                view::accent()
                            } else {
                                view::muted()
                            },
                        );
                        let mut x = r.left();
                        let values = [
                            e.name.clone(),
                            e.parent.clone(),
                            date(e.deleted),
                            e.size.map(bytes).unwrap_or_else(|| "—".into()),
                            e.kind.clone(),
                        ];
                        for (i, width) in widths.iter().enumerate() {
                            if *width > 0. {
                                let cell = egui::Rect::from_min_max(
                                    egui::pos2(x + if i == 0 { 34. } else { 7. }, r.top()),
                                    egui::pos2(x + width - 6., r.bottom()),
                                );
                                view::bin_caption(ui, cell, &values[i], i == 0);
                                x += width;
                            }
                        }
                        b.on_hover_text(values.join("\n")).context_menu(|ui| {
                            if ui
                                .add_enabled(can_change, egui::Button::new("Restore"))
                                .clicked()
                            {
                                task = Some(Task::Restore);
                                ui.close_menu();
                            }
                            if ui
                                .add_enabled(can_change, egui::Button::new("Delete permanently…"))
                                .clicked()
                            {
                                task = Some(Task::Delete);
                                ui.close_menu();
                            }
                        });
                        if !busy && check.clicked() {
                            self.select(pos, true, false);
                        }
                    }
                });
        }
        ui.separator();
        ui.label(
            RichText::new(format!(
                "{} of {} items     ·     {} selected",
                self.visible.len(),
                self.rows.len(),
                self.selected.len()
            ))
            .color(view::muted()),
        );
        if let Some(t) = task {
            self.ask(t);
        }
        if refresh && !busy && self.review.is_none() {
            self.show(&ctx, demo)
        }
        self.confirmation(&ctx, demo);
        leave.then_some(Action::Back)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn filter_selection_and_empty_scope() {
        let ctx = Context::default();
        let mut bin = Bin::default();
        bin.show(&ctx, true);
        bin.select(0, false, false);
        bin.select(2, false, true);
        assert_eq!(bin.selected.len(), 3);
        bin.select(1, true, false);
        assert_eq!(bin.selected.len(), 2);
        bin.ask(Task::Restore);
        assert_eq!(bin.review.take().unwrap().targets.len(), 2);
        bin.filter = "launch".into();
        bin.rebuild();
        assert!(bin.selected.is_empty());
        assert_eq!(bin.visible.len(), 1);
        bin.select(0, false, false);
        bin.ask(Task::Delete);
        assert_eq!(
            bin.review.take().unwrap().targets[0].name,
            "Launch notes.txt"
        );
        bin.ask(Task::Empty);
        assert_eq!(bin.review.take().unwrap().targets.len(), 7);
    }
    #[test]
    fn bin_opens_inside_orbit_and_cancel_preserves_items() {
        let ctx = Context::default();
        view::theme(&ctx);
        let mut a = App::start(&ctx, vec![HOME.into()], true);
        a.personal.scene = 3;
        a.act(Action::OpenBin, &ctx);
        let input = |key: Option<Key>| egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                vec2(850., 530.),
            )),
            events: key
                .into_iter()
                .map(|key| egui::Event::Key {
                    key,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: Default::default(),
                })
                .collect(),
            ..Default::default()
        };
        for _ in 0..2 {
            let _ = ctx.run(input(None), |ctx| a.draw(ctx));
        }
        let frame = ctx.run(input(None), |ctx| a.draw(ctx));
        for label in [
            "Restore",
            "Delete permanently",
            "Empty Recycle Bin",
            "Launch notes.txt",
        ] {
            assert!(frame.shapes.iter().any(|s|matches!(&s.shape,egui::Shape::Text(t) if t.galley.text()==label&&s.clip_rect.expand(1.).contains_rect(egui::Rect::from_min_size(t.pos,t.galley.size())))),"{label}");
        }
        let _ = ctx.run(input(Some(Key::Delete)), |ctx| a.draw(ctx));
        assert!(a.bin.reviewing() && a.dialog.is_none());
        let _ = ctx.run(input(None), |ctx| a.draw(ctx));
        let _ = ctx.run(input(Some(Key::Escape)), |ctx| a.draw(ctx));
        assert!(a.bin.open && !a.bin.reviewing() && !a.bin.writing);
        assert_eq!(a.bin.rows.len(), 7);
    }
}
