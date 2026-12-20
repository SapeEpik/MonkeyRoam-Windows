// SPDX-License-Identifier: MPL-2.0
use super::*;
#[path = "bin_events.rs"]
mod events;
use bin_shell::{Entry, Request, Snapshot, Task};
use egui::{vec2, Color32 as C, RichText, Ui};
use std::collections::BTreeSet;

#[derive(Default)]
pub(super) struct Bin {
    tab: TabState,
    rows: Vec<Entry>,
    visible: Vec<usize>,
    selected: BTreeSet<usize>,
    anchor: Option<usize>,
    filter: String,
    sort: usize,
    descending: bool,
    review: Option<Request>,
    pending: Option<Receiver<Result<Snapshot, String>>>,
    needs_refresh: bool,
    listener: Option<events::Listener>,
    signature: Option<(i64, i64)>,
    probe: Option<Receiver<Option<(i64, i64)>>>,
    checked: Option<Instant>,
    message: String,
    last_action: String,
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
    pub fn active(&self) -> bool {
        self.tab == TabState::Active
    }
    pub fn has_tab(&self) -> bool {
        self.tab != TabState::Closed
    }
    pub fn park(&mut self) {
        if self.active() && !self.writing && !self.reviewing() {
            self.listener = None;
            self.tab = TabState::Background;
        }
    }
    pub fn close(&mut self) {
        if !self.writing && !self.reviewing() {
            *self = Self::default();
        }
    }
    pub fn refresh(&mut self, ctx: &Context, demo: bool) {
        if demo {
            return;
        }
        self.last_action.clear();
        self.needs_refresh = self.reviewing() || self.pending.is_some();
        if !self.needs_refresh {
            self.start(ctx, None);
        }
    }
    pub fn invalidate(&mut self) {
        self.needs_refresh = self.has_tab();
    }
    fn observe(&mut self, signature: (i64, i64)) {
        if self
            .signature
            .replace(signature)
            .is_some_and(|old| old != signature)
        {
            self.invalidate();
        }
    }
    fn watch(&mut self, ctx: &Context) {
        if self
            .listener
            .get_or_insert_with(|| events::Listener::start(ctx))
            .take()
        {
            self.invalidate();
        }
        let interval = std::time::Duration::from_secs(3);
        if let Some(rx) = &self.probe {
            match rx.try_recv() {
                Ok(Some(s)) => self.observe(s),
                Err(mpsc::TryRecvError::Empty) => {
                    ctx.request_repaint_after(interval);
                    return;
                }
                _ => {}
            }
            self.probe = None;
        }
        let wait = self.checked.map_or(std::time::Duration::ZERO, |t| {
            interval.saturating_sub(t.elapsed())
        });
        if !wait.is_zero() {
            ctx.request_repaint_after(wait);
            return;
        }
        self.checked = Some(Instant::now());
        let (tx, rx) = mpsc::channel();
        self.probe = Some(rx);
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            use windows::{
                core::PCWSTR,
                Win32::UI::Shell::{SHQueryRecycleBinW, SHQUERYRBINFO},
            };
            let mut info = SHQUERYRBINFO {
                cbSize: std::mem::size_of::<SHQUERYRBINFO>() as u32,
                ..Default::default()
            };
            let result = unsafe { SHQueryRecycleBinW(PCWSTR::null(), &mut info) }
                .ok()
                .map(|_| (info.i64NumItems, info.i64Size));
            let _ = tx.send(result);
            ctx.request_repaint();
        });
    }
    pub fn show(&mut self, ctx: &Context, demo: bool) {
        if self.has_tab() {
            if !self.active() {
                self.tab = TabState::Active;
                self.refresh(ctx, demo);
            }
            return;
        }
        *self = Self {
            tab: TabState::Active,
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
        if self.writing {
            self.selected.clear();
            self.anchor = None;
        }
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
            let was_writing = std::mem::take(&mut self.writing);
            // A refresh may reorder entries. Never transfer a selection to a
            // different item at the same row or with the same original name.
            let selected: std::collections::HashSet<_> = self
                .selected
                .iter()
                .map(|&i| self.rows[i].clone())
                .collect();
            match result {
                Ok(data) => {
                    self.rows = data.entries;
                    if was_writing {
                        self.last_action = data.message;
                    }
                    self.message.clone_from(&self.last_action);
                }
                Err(e) => {
                    if was_writing {
                        self.last_action.clone_from(&e);
                    }
                    self.rows.clear();
                    self.message = e;
                }
            }
            self.rebuild();
            if !selected.is_empty() {
                self.selected.extend(
                    self.visible
                        .iter()
                        .copied()
                        .filter(|&i| selected.contains(&self.rows[i])),
                );
            }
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
        if !demo {
            self.watch(&ctx);
            if self.needs_refresh && self.pending.is_none() && !self.reviewing() {
                // Shell notifications also follow our own restore/delete actions.
                // Keep the outcome visible through this automatic refresh.
                self.needs_refresh = false;
                self.start(&ctx, None);
            }
        }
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
                crate::progress::busy(ui);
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
                            ui.set_width(290.);
                            view::floating::header(ui, "delete", &values[0], "Recycle Bin");
                            if view::floating::row(ui, "restore", "Restore", "", can_change) {
                                task = Some(Task::Restore);
                                ui.close_menu();
                            }
                            if view::floating::row(
                                ui,
                                "delete",
                                "Delete permanently…",
                                "",
                                can_change,
                            ) {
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
            self.refresh(&ctx, demo)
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
    fn refresh_survives_pending_load_and_external_changes() {
        let ctx = Context::default();
        let mut bin = Bin::default();
        bin.show(&ctx, true);
        let (tx, rx) = mpsc::channel();
        bin.pending = Some(rx);
        bin.refresh(&ctx, false);
        tx.send(Ok(Snapshot {
            entries: vec![],
            message: String::new(),
        }))
        .unwrap();
        bin.poll();
        assert!(bin.needs_refresh && bin.pending.is_none());
        bin.needs_refresh = false;
        bin.observe((1, 10));
        bin.observe((1, 10));
        assert!(!bin.needs_refresh);
        bin.observe((1, 11));
        assert!(bin.needs_refresh);
        bin.close();
        assert!(!bin.needs_refresh);
    }
    #[test]
    fn refresh_tracks_the_original_item_even_with_duplicate_names() {
        let mut bin = Bin::default();
        bin.show(&Context::default(), true);
        let original = bin.rows[1].clone();
        let mut other = original.clone();
        other.id = vec![99];
        let (tx, rx) = std::sync::mpsc::channel();
        bin.pending = Some(rx);
        tx.send(Ok(Snapshot {
            entries: vec![original, other],
            message: String::new(),
        }))
        .unwrap();
        bin.poll();
        assert_eq!(bin.selected, BTreeSet::from([0]));
        bin.ask(Task::Delete);
        bin.close();
        assert!(bin.active() && bin.reviewing());
    }
    #[test]
    fn bin_tab_switches_without_changing_folder_tabs() {
        let ctx = Context::default();
        view::theme(&ctx);
        let mut a = App::start(&ctx, vec![HOME.into()], true);
        a.act(Action::OpenBin, &ctx);
        a.bin.filter = "Launch".into();
        a.bin.rebuild();
        a.bin.select(0, false, false);
        a.act(Action::OpenBin, &ctx);
        let frame = |a: &mut App, events| {
            ctx.run(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        vec2(1250., 800.),
                    )),
                    events,
                    ..Default::default()
                },
                |ctx| a.draw(ctx),
            )
        };
        let click = |a: &mut App, title: &str, button| {
            frame(a, vec![]);
            let out = frame(a, vec![]);
            let pos = out
                .shapes
                .iter()
                .filter_map(|s| match &s.shape {
                    egui::Shape::Text(t) if t.galley.text() == title && t.pos.y < 92. => {
                        Some(t.pos + t.galley.size() * 0.5)
                    }
                    _ => None,
                })
                .min_by(|p, q| p.y.total_cmp(&q.y))
                .expect("tab title");
            for pressed in [true, false] {
                frame(
                    a,
                    vec![
                        egui::Event::PointerMoved(pos),
                        egui::Event::PointerButton {
                            pos,
                            button,
                            pressed,
                            modifiers: Default::default(),
                        },
                    ],
                );
            }
        };
        use egui::PointerButton::{Middle, Primary};
        click(&mut a, "Home", Primary);
        assert!(a.bin.has_tab() && !a.bin.active());
        a.open_personalization();
        a.personal.ascii_bars = false;
        click(&mut a, "Recycle Bin", Primary);
        assert!(a.bin.active() && a.parked_settings.is_some());
        assert_eq!(a.bin.filter, "Launch");
        assert_eq!(a.bin.selected, BTreeSet::from([1]));
        click(&mut a, "Settings", Primary);
        assert!(a.appearance.is_some() && !a.personal.ascii_bars);
        click(&mut a, "Recycle Bin", Middle);
        assert!(!a.bin.has_tab() && a.appearance.is_some());
        assert_eq!(a.tabs.len(), 1);
        assert!(a.tabs[0].home());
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
        assert!(a.bin.active() && !a.bin.reviewing() && !a.bin.writing);
        assert_eq!(a.bin.rows.len(), 7);
    }
}
