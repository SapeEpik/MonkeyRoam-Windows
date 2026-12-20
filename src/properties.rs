// SPDX-License-Identifier: MPL-2.0
//! Selection-bound file menu. Invalidate the popup if the listing changes underneath it.
use super::*;
use egui::{vec2, Align2, Color32, FontId, Pos2, Sense, Stroke, Ui};
use view::{accent, ink, muted, symbol};

#[path = "background.rs"]
mod background;
pub(super) use background::FolderOp;
pub(super) struct Menu {
    page: Option<background::Page>,
    pos: Pos2,
    tab: usize,
    revision: u64,
    paths: Vec<PathBuf>,
}
#[path = "inspector.rs"]
mod inspector;
pub(super) struct Details {
    inspector: inspector::Inspector,
    paths: Vec<PathBuf>,
    folders: usize,
    total: u128,
    kind: String,
    modified: String,
}

impl Details {
    pub(crate) fn publishing(&self) -> bool {
        self.inspector.publishing()
    }
    fn new(tab: &Tab) -> Self {
        let first = &tab.rows[*tab.selected.first().unwrap()];
        let folders = tab.selected.iter().filter(|&&i| tab.rows[i].dir).count();
        let total = tab
            .selected
            .iter()
            .map(|&i| &tab.rows[i])
            .filter(|r| !r.dir)
            .map(|r| r.len as u128)
            .sum();
        Self {
            inspector: Default::default(),
            paths: tab.paths(),
            folders,
            total,
            kind: first.kind.clone(),
            modified: first.date.clone(),
        }
    }
    fn text(&self) -> String {
        self.paths
            .iter()
            .map(|p| p.to_string_lossy())
            .collect::<Vec<_>>()
            .join("\r\n")
    }
}

fn highlight(ui: &Ui, r: egui::Rect, hover: bool) {
    if hover {
        ui.painter()
            .rect_filled(r, 6., Color32::from_white_alpha(20));
    }
}
fn command(
    ui: &mut Ui,
    g: &str,
    name: &str,
    key: &str,
    action: Action,
    chosen: &mut Option<Action>,
) {
    let (r, response) = ui.allocate_exact_size(vec2(ui.available_width(), 32.), Sense::click());
    highlight(ui, r, response.hovered());
    if let Action::Document(template) = &action {
        let [red, green, blue] = template.2;
        let at = r.left_center() + vec2(17., 0.);
        let badge = egui::Rect::from_center_size(at, vec2(15., 17.));
        ui.painter()
            .rect_filled(badge, 2., Color32::from_rgb(red, green, blue));
        ui.painter().text(
            at,
            Align2::CENTER_CENTER,
            template.3,
            FontId::proportional(11.),
            Color32::WHITE,
        );
    } else if matches!(g, "\u{e8da}" | "\u{e756}") {
        let at = r.left_center() + vec2(17., 0.);
        let pen = Stroke::new(
            1.35_f32,
            if response.hovered() {
                accent()
            } else {
                muted()
            },
        );
        let outline = egui::Rect::from_center_size(at, vec2(13., 10.5));
        ui.painter()
            .rect_stroke(outline, 1.5, pen, egui::StrokeKind::Middle);
        let line = |x, y, u, v| {
            ui.painter()
                .line_segment([at + vec2(x, y), at + vec2(u, v)], pen);
        };
        if g == "\u{e756}" {
            line(-3.8, -2.5, -1., 0.);
            line(-1., 0., -3.8, 2.5);
            line(0., 2.4, 4., 2.4);
        } else {
            line(-6., -2., 6., -2.);
            ui.painter().rect_stroke(
                egui::Rect::from_center_size(at + vec2(0., 1.5), vec2(7., 3.)),
                0.5,
                pen,
                egui::StrokeKind::Middle,
            );
        }
    } else {
        symbol(
            ui,
            r.left_center() + vec2(17., 0.),
            g,
            15.,
            if response.hovered() {
                accent()
            } else {
                muted()
            },
        );
    }
    ui.painter().text(
        r.left_center() + vec2(39., 0.),
        Align2::LEFT_CENTER,
        name,
        FontId::proportional(14.5),
        ink(),
    );
    if matches!(key, "❯" | "✓") {
        symbol(
            ui,
            r.right_center() - vec2(13., 0.),
            if key == "✓" { "\u{e73e}" } else { "\u{e76c}" },
            12.,
            muted(),
        );
    } else {
        ui.painter().text(
            r.right_center() - vec2(10., 0.),
            Align2::RIGHT_CENTER,
            key,
            FontId::proportional(12.),
            muted(),
        );
    }
    let expand = key == "❯" && response.hovered() && !ui.input(|i| i.pointer.any_down());
    if response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .clicked()
        || expand
    {
        *chosen = Some(action);
    }
}
fn divider(ui: &mut Ui) {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 9.), Sense::hover());
    ui.painter().hline(
        r.x_range(),
        r.center().y,
        Stroke::new(1_f32, Color32::from_white_alpha(23)),
    );
}
fn contents(ui: &mut Ui, d: &Details, locked: bool, zip: bool, cloud: bool) -> Option<Action> {
    use Action::*;
    let single = d.paths.len() == 1;
    let folder = single && d.folders == 1;
    let mut chosen = None;
    ui.spacing_mut().item_spacing = vec2(0., 0.);
    ui.set_width(310.);
    ui.horizontal(|ui| {
        for (glyph, title, op, enabled) in [
            ("\u{e8f4}", "New folder", Folder, !locked),
            ("\u{e8c6}", "Cut", Cut, true),
            ("\u{e8c8}", "Copy", Copy, true),
            ("\u{e8ac}", "Rename", Rename, single && !locked),
            ("\u{e74d}", "Recycle", Recycle, !locked),
        ] {
            let (r, response) = ui.allocate_exact_size(
                vec2(62., 53.),
                if enabled {
                    Sense::click()
                } else {
                    Sense::hover()
                },
            );
            let hover = enabled && response.hovered();
            highlight(ui, r, hover);
            let tint = if !enabled {
                muted().gamma_multiply(0.45)
            } else if hover {
                accent()
            } else {
                ink()
            };
            symbol(ui, r.center_top() + vec2(0., 15.), glyph, 17., tint);
            ui.painter().text(
                r.center_bottom() - vec2(0., 7.),
                Align2::CENTER_BOTTOM,
                title,
                FontId::proportional(11.5),
                tint,
            );
            if enabled
                && response
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .clicked()
            {
                chosen = Some(op);
            }
        }
    });
    divider(ui);
    if single {
        command(
            ui,
            "\u{e8e5}",
            "Open",
            "Enter",
            Open(d.paths[0].clone()),
            &mut chosen,
        );
    }
    if single && !folder && !locked && crate::disks::image_type(&d.paths[0]).is_some() {
        command(
            ui,
            "\u{eda2}",
            "Mount read-only…",
            "",
            Mount(Some(d.paths[0].clone())),
            &mut chosen,
        );
        command(
            ui,
            "\u{e898}",
            "Unmount image…",
            "",
            Unmount(d.paths[0].clone()),
            &mut chosen,
        );
    }
    if cloud && !locked {
        divider(ui);
        command(
            ui,
            "\u{eda2}",
            "Always keep on this device",
            "",
            CloudAvailability(true),
            &mut chosen,
        );
        command(
            ui,
            "\u{e753}",
            "Free up space",
            "",
            CloudAvailability(false),
            &mut chosen,
        );
        divider(ui);
    }
    if zip {
        command(ui, "\u{e7b8}", "Create ZIP…", "", CreateZip, &mut chosen);
    }
    if folder {
        command(
            ui,
            "\u{e8a7}",
            "Open in new tab",
            "Ctrl+Enter",
            OpenTab,
            &mut chosen,
        );
        command(
            ui,
            "\u{e89f}",
            "Open in split pane",
            "",
            OpenSplit,
            &mut chosen,
        );
        divider(ui);
        command(
            ui,
            "\u{e721}",
            "Search in this folder",
            "",
            SearchFolder,
            &mut chosen,
        );
        command(
            ui,
            "\u{e718}",
            "Add to favorites",
            "",
            PinFolder,
            &mut chosen,
        );
        divider(ui);
    }
    command(
        ui,
        "\u{e77f}",
        "Paste into current folder",
        "Ctrl+V",
        Paste,
        &mut chosen,
    );
    command(
        ui,
        "\u{e71b}",
        if single { "Copy path" } else { "Copy paths" },
        "",
        CopyPath,
        &mut chosen,
    );
    command(
        ui,
        "\u{e7b8}",
        "Add to shelf",
        "Ctrl+Shift+A",
        Stage,
        &mut chosen,
    );
    if !single && !locked {
        command(
            ui,
            "\u{e8ac}",
            "Batch rename",
            "Ctrl+Shift+R",
            Batch,
            &mut chosen,
        );
    }
    if single {
        command(
            ui,
            "\u{e838}",
            "Show in File Explorer",
            "",
            Reveal,
            &mut chosen,
        );
    }
    divider(ui);
    command(
        ui,
        "\u{e946}",
        "Properties",
        "Alt+Enter",
        Properties,
        &mut chosen,
    );
    chosen
}
impl App {
    #[cfg(feature = "capture")]
    pub(crate) fn preview_templates(&mut self) {
        if let Some(menu) = &mut self.context {
            menu.page = Some(background::Page::New)
        }
    }
    pub(super) fn open_menu(&mut self, pos: Pos2) {
        let tab = self.panes[self.active];
        let t = &self.tabs[tab];
        if !t.selected.is_empty() {
            self.context = Some(Menu {
                page: None,
                pos,
                tab,
                revision: t.revision,
                paths: t.paths(),
            });
        }
    }
    pub(super) fn context_ui(&mut self, ctx: &Context) {
        let Some(menu) = self.context.take() else {
            return;
        };
        if self.panes[self.active] != menu.tab || (!self.demo && ctx.input(|i| !i.focused)) {
            return;
        }
        let t = &self.tabs[menu.tab];
        if t.revision != menu.revision || t.paths() != menu.paths || t.pending.is_some() {
            return;
        }
        let id = egui::Id::new("orbit-item-menu");
        let expanded = matches!(menu.page,Some(page) if !matches!(page,background::Page::Root));
        let mut origin = menu.pos;
        let left = ctx.screen_rect().width() >= 576.
            && origin.x > ctx.screen_rect().right() - 576.
            && origin.x >= 320.;
        if menu.page.is_some() {
            origin.x = origin.x.min(ctx.screen_rect().right() - 256.);
            if left && expanded {
                origin.x -= 320.;
            }
        }
        let area = egui::Area::new(id)
            .order(egui::Order::Foreground)
            .sense(Sense::hover())
            .fixed_pos(origin)
            .constrain(true);
        let fill = crate::view::horizon::chrome(248);
        let frame = egui::Frame::popup(&ctx.style())
            .fill(fill)
            .corner_radius(13)
            .inner_margin(8)
            .stroke(Stroke::new(1_f32, Color32::from_white_alpha(32)));
        let response = egui::Modal::new(id)
            .area(area)
            .frame(if menu.page.is_some() {
                egui::Frame::NONE
            } else {
                frame
            })
            .backdrop_color(Color32::TRANSPARENT)
            .show(ctx, |ui| {
                if let Some(page) = menu.page {
                    let locked = self.transferring() || self.busy;
                    let undo = self.folder_undo();
                    ui.spacing_mut().item_spacing = vec2(2., 0.);
                    ui.set_width(if expanded { 576. } else { 256. });
                    let root = background::Page::Root;
                    let pages = if left { [page, root] } else { [root, page] };
                    ui.horizontal_top(|ui| {
                        let mut result = None;
                        for p in pages.into_iter().take(if expanded { 2 } else { 1 }) {
                            let reply = frame
                                .show(ui, |ui| {
                                    ui.vertical(|ui| background::contents(ui, p, t, undo, locked))
                                        .inner
                                })
                                .inner;
                            if reply.is_some() {
                                result = reply
                            }
                        }
                        result
                    })
                    .inner
                } else {
                    let cloud = cloud::eligible(&self.clouds, &menu.paths);
                    let draw = |ui: &mut Ui| {
                        contents(
                            ui,
                            &Details::new(t),
                            self.transferring() || self.busy,
                            self.personal.zip_menu,
                            cloud,
                        )
                    };
                    if cloud {
                        ui.set_width(325.);
                        ui.set_max_height(ctx.screen_rect().height() - 45.);
                        egui::ScrollArea::vertical()
                            .max_height(ctx.screen_rect().height() - 45.)
                            .show(ui, draw)
                            .inner
                    } else {
                        draw(ui)
                    }
                }
            });
        let shortcut = ctx.input(|i| {
            if menu.page.is_some(){
                if i.modifiers.is_none()&&i.key_pressed(Key::Q){return Some(Action::Here(FolderOp::Pin))}
                if i.modifiers.ctrl&&i.modifiers.shift&&i.key_pressed(Key::N){return Some(Action::Folder)}
                if i.modifiers.alt && i.key_pressed(Key::Enter){return Some(Action::Here(FolderOp::Properties))}
                if i.key_pressed(Key::F5){return Some(Action::Refresh)}
                if i.modifiers.ctrl&&i.key_pressed(Key::Z){return self.folder_undo().map(Action::Undo)}
                if i.events.iter().any(|e|matches!(e,Event::Key{key:Key::V,pressed:false,modifiers,..} if modifiers.ctrl)){return Some(Action::Paste)}
                return None
            }
            if i.modifiers.ctrl && i.modifiers.shift && i.key_pressed(Key::A) {
                return Some(Action::Stage);
            }
            if i.modifiers.ctrl && i.modifiers.shift && i.key_pressed(Key::R) {
                return Some(Action::Batch);
            }
            if !i.key_pressed(Key::Enter) {
                None
            } else if i.modifiers.alt {
                Some(Action::Properties)
            } else if i.modifiers.ctrl {
                Some(Action::OpenTab)
            } else if menu.paths.len() == 1 {
                Some(Action::Open(menu.paths[0].clone()))
            } else {
                None
            }
        });
        if response.should_close() {
            return;
        }
        if let Some(action) = response.inner.or(shortcut) {
            if let Action::Here(FolderOp::Page(page)) = action {
                if menu.page == Some(page) {
                    self.context = Some(menu);
                    return;
                }
                self.context = Some(Menu {
                    page: Some(page),
                    ..menu
                });
            } else {
                self.act(action, ctx);
            }
            ctx.request_repaint();
        } else {
            self.context = Some(menu);
        }
    }
    pub(super) fn item_action(&mut self, op: Action, ctx: &Context) {
        let t = &self.tabs[self.panes[self.active]];
        if t.selected.is_empty() {
            self.notice = "Select a file or folder first.".into();
            return;
        }
        let details = Details::new(t);
        let path = details.paths[0].clone();
        match op {
            Action::Properties => {
                let mut d = details;
                if d.paths.len() == 1 {
                    d.inspector = inspector::Inspector::start(&path, self.demo);
                }
                self.details = Some(d);
            }
            Action::CopyPath => {
                ctx.copy_text(details.text());
                self.cut = None;
                self.notice = "Path copied.".into();
            }
            Action::Reveal if details.paths.len() == 1 => self.shell_item(path, false, ctx),
            _ if details.paths.len() != 1 || details.folders != 1 => {
                self.notice = "Select one folder first.".into()
            }
            Action::SearchFolder => self.search_folder(&path),
            Action::PinFolder => self.pin_folder(&path),
            Action::OpenTab | Action::OpenSplit => {
                let i = self.tabs.len();
                self.tabs.push(Tab::new(path));
                if matches!(op, Action::OpenSplit) {
                    if self.panes.len() == 1 {
                        self.panes.push(i);
                    }
                    self.active = 1 - self.active;
                }
                self.show_tab(i, ctx);
            }
            _ => {}
        }
    }
    pub(super) fn shell_item(&self, path: PathBuf, properties: bool, ctx: &Context) {
        send(self.tx.clone(), ctx.clone(), move || {
            Msg::Shell(shell::item(&path, properties))
        });
    }
    pub(super) fn details_ui(&mut self, ctx: &Context) {
        let Some(d) = self.details.take() else { return };
        let single = d.paths.len() == 1;
        if single {
            self.inspector_ui(ctx, d);
            return;
        }
        let mut close = false;
        let mut native = false;
        let response = egui::Modal::new(egui::Id::new("properties")).show(ctx, |ui| {
            ui.set_width(410.);
            ui.heading("Properties");
            ui.add_space(6.);
            let title = if single {
                label(&d.paths[0])
            } else {
                format!("{} selected items", d.paths.len())
            };
            ui.add(egui::Label::new(egui::RichText::new(title).color(accent()).size(19.)).wrap());
            ui.separator();
            egui::Grid::new("property-fields")
                .spacing(vec2(16., 10.))
                .show(ui, |ui| {
                    let mut field = |key: &str, value: String| {
                        ui.weak(key);
                        ui.vertical(|ui| {
                            ui.set_width(292.);
                            ui.add(egui::Label::new(value.clone()).truncate().selectable(true))
                                .on_hover_text_at_pointer(value);
                        });
                        ui.end_row();
                    };
                    if single {
                        field(
                            "Type",
                            if d.kind.is_empty() {
                                "File".into()
                            } else {
                                d.kind.clone()
                            },
                        );
                        field("Modified", d.modified.clone());
                    } else {
                        field(
                            "Selection",
                            format!("{} files, {} folders", d.paths.len() - d.folders, d.folders),
                        );
                    }
                    if d.folders != d.paths.len() {
                        field(
                            "File size",
                            if d.total >= 1024 && d.total <= u64::MAX as u128 {
                                format!("{}  ({} bytes)", bytes(d.total as u64), d.total)
                            } else {
                                format!("{} bytes", d.total)
                            },
                        );
                    }
                    field(
                        "Location",
                        d.paths[0]
                            .parent()
                            .unwrap_or(Path::new(""))
                            .display()
                            .to_string(),
                    );
                });
            if d.folders > 0 {
                ui.weak("Folder contents are excluded from file size.");
            }
            ui.separator();
            ui.horizontal(|ui| {
                if ui
                    .button(if single { "Copy path" } else { "Copy paths" })
                    .clicked()
                {
                    ctx.copy_text(d.text());
                    self.cut = None;
                }
                if single && ui.button("Windows properties").clicked() {
                    native = true;
                }
                if ui.button("Close").clicked() {
                    close = true;
                }
            });
        });
        if native {
            self.shell_item(d.paths[0].clone(), true, ctx);
        } else if !close && !response.should_close() {
            self.details = Some(d);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn setup() -> (Context, App) {
        let ctx = Context::default();
        view::theme(&ctx);
        let mut a = App::start(&ctx, vec![HOME.into()], true);
        // Exercise the full-width folder pane at the minimum window size.
        a.preview = false;
        let base = PathBuf::from(r"C:\Example");
        let rows = ["Folder A", "Music.txt", "Notes.txt"]
            .into_iter()
            .enumerate()
            .map(|(i, name)| FileRow {
                availability: crate::cloud::State::Local,
                path: base.join(name),
                name: name.into(),
                lower: name.to_lowercase(),
                dir: i == 0,
                len: 10 + i as u64,
                date: "Today".into(),
                modified: 0,
                kind: if i == 0 {
                    "Folder".into()
                } else {
                    "TXT".into()
                },
            })
            .collect();
        a.tabs[0].arrive(base, Nav::Initial, rows);
        (ctx, a)
    }
    fn frame(a: &mut App, ctx: &Context, events: Vec<Event>) -> egui::FullOutput {
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, vec2(850., 530.))),
            events,
            ..Default::default()
        };
        ctx.run(raw, |ctx| a.draw(ctx))
    }
    fn locate(out: &egui::FullOutput, text: &str) -> Pos2 {
        out.shapes
            .iter()
            .rev()
            .find_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.galley.text() == text => {
                    let r = egui::Rect::from_min_size(t.pos, t.galley.size());
                    assert!(
                        s.clip_rect.expand(1.).contains_rect(r),
                        "{text} clipped {r:?}"
                    );
                    assert!(r.right() <= 850. && r.bottom() <= 530. && r.top() >= 0.);
                    Some(r.center())
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("missing {text}"))
    }
    fn click(a: &mut App, ctx: &Context, pos: Pos2, button: egui::PointerButton) {
        for pressed in [true, false] {
            frame(
                a,
                ctx,
                vec![
                    Event::PointerMoved(pos),
                    Event::PointerButton {
                        pos,
                        button,
                        pressed,
                        modifiers: Default::default(),
                    },
                ],
            );
        }
    }
    #[test]
    fn full_list_background_creates_in_folder_not_selected_child() {
        for (command, graphite) in [("Folder", true), ("Text document", false)] {
            let (ctx, mut a) = setup();
            a.set_graphite(&ctx, graphite);
            let parent = a.tabs[0].at.clone();
            for i in 0..80 {
                let name = format!("sample-{i:02}.txt");
                std::sync::Arc::make_mut(&mut a.tabs[0].rows).push(FileRow {
                    availability: crate::cloud::State::Local,
                    path: parent.join(&name),
                    lower: name.clone(),
                    name,
                    dir: false,
                    len: 32,
                    modified: 0,
                    date: String::new(),
                    kind: "TXT".into(),
                });
            }
            a.tabs[0].filter();
            a.tabs[0].select(0, false, false);
            for _ in 0..3 {
                frame(&mut a, &ctx, vec![]);
            }
            let out = frame(&mut a, &ctx, vec![]);
            let row = locate(&out, "Folder A");
            let size = locate(&out, "Size");
            let gutter = egui::pos2(size.x + 38., row.y);
            assert!(gutter.x < 830.);
            click(&mut a, &ctx, gutter, egui::PointerButton::Secondary);
            assert!(a.tabs[0].selected.is_empty());
            for label in ["New", command] {
                for _ in 0..3 {
                    frame(&mut a, &ctx, vec![]);
                }
                let pos = locate(&frame(&mut a, &ctx, vec![]), label);
                click(&mut a, &ctx, pos, egui::PointerButton::Primary);
            }
            match a.dialog.unwrap().op.unwrap() {
                Change::Create(p) if command == "Folder" => assert_eq!(p, parent),
                Change::Document(p, t, _) if command == "Text document" => {
                    assert_eq!(p, parent);
                    assert_eq!(t.1, "txt");
                }
                _ => panic!("incorrect creation target"),
            }
        }
    }
    #[test]
    fn details_header_clicks_keep_sort_ids() {
        let (ctx, mut a) = setup();
        for _ in 0..3 {
            frame(&mut a, &ctx, vec![]);
        }
        for (caption, col) in [("Date modified", 2), ("Type", 3), ("Size", 1), ("Name", 0)] {
            let pos = locate(&frame(&mut a, &ctx, vec![]), caption);
            click(&mut a, &ctx, pos, egui::PointerButton::Primary);
            assert_eq!(a.tabs[0].sort, col);
            assert!(!a.tabs[0].reverse);
            click(&mut a, &ctx, pos, egui::PointerButton::Primary);
            assert!(a.tabs[0].reverse);
        }
    }
    #[test]
    fn new_hover_displays_all_templates_in_bounds() {
        let (ctx, mut a) = setup();
        a.background_menu(egui::pos2(300., 255.));
        for _ in 0..3 {
            frame(&mut a, &ctx, vec![]);
        }
        let new = locate(&frame(&mut a, &ctx, vec![]), "New");
        frame(&mut a, &ctx, vec![Event::PointerMoved(new)]);
        for _ in 0..3 {
            frame(&mut a, &ctx, vec![]);
        }
        let out = frame(&mut a, &ctx, vec![]);
        for t in templates::TYPES {
            locate(&out, t.0);
        }
        let pos = locate(&out, "Shortcut");
        click(&mut a, &ctx, pos, egui::PointerButton::Primary);
        assert!(matches!(a.dialog.unwrap().op,Some(Change::Document(_,t,_)) if t.1=="lnk"));
    }
    #[test]
    fn background_click_in_empty_pane_opens_folder_properties() {
        for layout in 0..5 {
            let (ctx, mut a) = setup();
            a.set_graphite(&ctx, layout % 2 == 0);
            let path = PathBuf::from(r"D:\Reports");
            let mut other = Tab::new(path.clone());
            other.arrive(path.clone(), Nav::Initial, vec![]);
            other.layout = layout;
            a.tabs.push(other);
            a.panes.push(1);
            for _ in 0..3 {
                frame(&mut a, &ctx, vec![]);
            }
            click(
                &mut a,
                &ctx,
                egui::pos2(765., 420.),
                egui::PointerButton::Secondary,
            );
            assert_eq!(a.active, 1);
            for _ in 0..3 {
                frame(&mut a, &ctx, vec![]);
            }
            let out = frame(&mut a, &ctx, vec![]);
            for label in [
                "New",
                "Paste",
                "Undo",
                "View",
                "Sort by",
                "Refresh",
                "Copy path",
                "Open in Windows File Explorer",
                "Open in Terminal",
                "Add to favorites(Q)",
                "More options",
            ] {
                locate(&out, label);
            }
            click(
                &mut a,
                &ctx,
                locate(&out, "Properties"),
                egui::PointerButton::Primary,
            );
            assert_eq!(a.details.as_ref().unwrap().paths, vec![path]);
        }
    }
    #[test]
    fn folder_pages_apply_to_current_tab_and_clear_stale_selection() {
        for (page, option) in [
            ("View", "Grid"),
            ("Sort by", "Size"),
            ("New", "Text document"),
            ("More options", "Open in new tab"),
        ] {
            let (ctx, mut a) = setup();
            a.tabs[0].select(1, false, false);
            for _ in 0..3 {
                frame(&mut a, &ctx, vec![]);
            }
            click(
                &mut a,
                &ctx,
                egui::pos2(710., 448.),
                egui::PointerButton::Secondary,
            );
            assert!(a.tabs[0].selected.is_empty());
            for label in [page, option] {
                for _ in 0..3 {
                    frame(&mut a, &ctx, vec![]);
                }
                let out = frame(&mut a, &ctx, vec![]);
                click(
                    &mut a,
                    &ctx,
                    locate(&out, label),
                    egui::PointerButton::Primary,
                );
            }
            assert!(a.context.is_none());
            match page {
                "View" => assert_eq!(a.tabs[0].layout, 2),
                "Sort by" => assert_eq!(a.tabs[0].sort, 1),
                "New" => assert!(matches!(a.dialog.unwrap().op, Some(Change::Document(..)))),
                _ => assert_eq!(a.tabs[1].at, a.tabs[0].at),
            }
        }
    }
    #[test]
    fn actual_right_click_opens_grouped_commands_and_properties() {
        for graphite in [false, true] {
            let (ctx, mut a) = setup();
            a.set_graphite(&ctx, graphite);
            frame(&mut a, &ctx, vec![]);
            let row = locate(&frame(&mut a, &ctx, vec![]), "Folder A");
            click(&mut a, &ctx, row, egui::PointerButton::Secondary);
            assert!(a.context.is_some());
            frame(&mut a, &ctx, vec![]);
            let out = frame(&mut a, &ctx, vec![]);
            let mut last = 0.;
            for text in ["New folder", "Cut", "Copy", "Rename", "Recycle"] {
                let p = locate(&out, text);
                assert!(p.x > last);
                last = p.x;
            }
            locate(&out, "Search in this folder");
            let pos = locate(&out, "Properties");
            click(&mut a, &ctx, pos, egui::PointerButton::Primary);
            assert!(a.context.is_none());
            assert_eq!(a.details.as_ref().unwrap().folders, 1);
        }
    }
    #[test]
    fn corner_menu_stays_inside_viewport_and_stale_target_is_dismissed() {
        let (ctx, mut a) = setup();
        a.tabs[0].select(0, false, false);
        a.open_menu(egui::pos2(848., 528.));
        for _ in 0..3 {
            frame(&mut a, &ctx, vec![]);
        }
        let out = frame(&mut a, &ctx, vec![]);
        locate(&out, "Alt+Enter");
        locate(&out, "Open in new tab");
        a.tabs[0].revision += 1;
        frame(&mut a, &ctx, vec![]);
        assert!(a.context.is_none());
    }
    #[test]
    fn multiselect_keeps_both_paths_and_omits_folder_actions() {
        let (ctx, mut a) = setup();
        a.tabs[0].selected.extend([0, 1, 2]);
        frame(&mut a, &ctx, vec![]);
        let row = locate(&frame(&mut a, &ctx, vec![]), "Music.txt");
        click(&mut a, &ctx, row, egui::PointerButton::Secondary);
        frame(&mut a, &ctx, vec![]);
        let out = frame(&mut a, &ctx, vec![]);
        locate(&out, "Copy paths");
        assert!(!out.shapes.iter().any(
            |s| matches!(&s.shape,egui::Shape::Text(t) if t.galley.text()=="Open in new tab")
        ));
        let d = Details::new(&a.tabs[0]);
        assert_eq!(d.total, 23);
        assert_eq!(d.folders, 1);
        assert_eq!(d.text().lines().count(), 3);
        click(
            &mut a,
            &ctx,
            locate(&out, "Recycle"),
            egui::PointerButton::Primary,
        );
        assert!(
            matches!(a.dialog.and_then(|d|d.op),Some(Change::Recycle(files)) if files.len()==3)
        );
    }
    #[test]
    fn alt_enter_is_properties_instead_of_open() {
        let (ctx, mut a) = setup();
        a.tabs[0].select(1, false, false);
        let modifiers = egui::Modifiers {
            alt: true,
            ..Default::default()
        };
        let raw = egui::RawInput {
            modifiers,
            events: vec![Event::Key {
                key: Key::Enter,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers,
            }],
            ..Default::default()
        };
        let _ = ctx.run(raw, |ctx| a.draw(ctx));
        assert_eq!(a.details.unwrap().total, 11);
        assert!(a.tabs[0].pending.is_none());
    }
    #[test]
    fn shelf_shortcut_and_checked_copy_use_existing_confirmation() {
        let (ctx, mut a) = setup();
        a.tabs[0].select(0, false, false);
        a.open_menu(egui::pos2(210., 100.));
        let modifiers = egui::Modifiers {
            ctrl: true,
            shift: true,
            ..Default::default()
        };
        let raw = egui::RawInput {
            modifiers,
            events: vec![Event::Key {
                key: Key::A,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers,
            }],
            ..Default::default()
        };
        let _ = ctx.run(raw, |ctx| a.draw(ctx));
        assert_eq!(a.shelf.items.len(), 1);
        assert!(a.context.is_none());
        let target = PathBuf::from(r"C:\New");
        a.tabs[0].arrive(target.clone(), Nav::Open, vec![]);
        a.act(Action::Shelf, &ctx);
        for _ in 0..3 {
            frame(&mut a, &ctx, vec![]);
        }
        let out = frame(&mut a, &ctx, vec![]);
        click(
            &mut a,
            &ctx,
            locate(&out, "Copy 1 here…"),
            egui::PointerButton::Primary,
        );
        assert!(
            matches!(a.dialog.and_then(|d|d.op),Some(Change::Transfer(v,p,Mode::Copy,Policy::Fail)) if v==[PathBuf::from(r"C:\Example\Folder A")] && p==target)
        );
        assert!(a.jobs.is_empty());
    }
    #[test]
    fn folder_opens_in_other_pane_without_replacing_existing_tabs() {
        let (ctx, mut a) = setup();
        a.tabs[0].select(0, false, false);
        a.act(Action::OpenSplit, &ctx);
        assert_eq!(a.panes, [0, 1]);
        assert_eq!(a.active, 1);
        assert_eq!(a.tabs[1].at, Path::new(r"C:\Example\Folder A"));
        a.active = 0;
        a.act(Action::OpenSplit, &ctx);
        assert_eq!(a.panes, [0, 2]);
        assert_eq!(a.tabs.len(), 3);
    }
}
