// SPDX-License-Identifier: MPL-2.0
//! Selection-bound file menu. Invalidate the popup if the listing changes underneath it.
use super::*;
use egui::{vec2, Align2, Color32, FontId, Pos2, Sense, Stroke, Ui};
use view::{accent, floating, ink, muted, symbol};

#[path = "background.rs"]
mod background;
pub(crate) use background::system_dir;
pub(super) use background::{FolderOp, TerminalKind};
#[path = "app_flyout.rs"]
mod app_flyout;
#[path = "more_menu.rs"]
mod more_menu;
pub(super) struct Menu {
    apps: Option<app_flyout::Flyout>,
    more: Option<more_menu::More>,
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
            .rect_filled(r, 10., accent().gamma_multiply(0.14));
        ui.painter().rect_stroke(
            r,
            10.,
            (1., accent().gamma_multiply(0.32)),
            egui::StrokeKind::Inside,
        );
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
    let enabled = !matches!(action, Action::Paste) || shell::has_files();
    let template = if let Action::Document(t) = &action {
        Some(*t)
    } else {
        None
    };
    let clicked = floating::row(
        ui,
        if template.is_some() { "template" } else { g },
        name,
        key,
        enabled,
    );
    if let Some(t) = template {
        let at = ui.min_rect().left_bottom() + vec2(20., -floating::row_height(ui) * 0.5);
        let [r, g, b] = t.2;
        ui.painter().rect_filled(
            egui::Rect::from_center_size(at, vec2(16., 18.)),
            3.,
            Color32::from_rgb(r, g, b),
        );
        ui.painter().text(
            at,
            Align2::CENTER_CENTER,
            t.3,
            FontId::proportional(11.),
            Color32::WHITE,
        );
    }
    if clicked {
        *chosen = Some(action)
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
fn contents(
    ui: &mut Ui,
    d: &Details,
    locked: bool,
    custom: &crate::personalization::customize::Custom,
    cloud: bool,
    show_apps: bool,
) -> Option<Action> {
    use Action::*;
    let single = d.paths.len() == 1;
    let folder = single && d.folders == 1;
    let mut chosen = None;
    ui.spacing_mut().item_spacing = vec2(0., 0.);
    let tools = [
        (
            "folder",
            "New folder",
            "New folder · Ctrl+Shift+N",
            Folder,
            !locked,
        ),
        ("cut", "Cut", "Cut · Ctrl+X", Cut, true),
        ("copy", "Copy", "Copy · Ctrl+C", Copy, true),
        ("rename", "Rename", "Rename · F2", Rename, single && !locked),
        ("delete", "Recycle", "Recycle · Del", Recycle, !locked),
    ];
    let order: Vec<_> = crate::personalization::customize::visible(&custom.tools)
        .map(|n| &tools[n - 1])
        .collect();
    let actions: Vec<_> = order
        .iter()
        .take(4)
        .map(|&&(g, n, f, _, e)| (g, n, f, e))
        .collect();
    if let Some(i) = floating::strip(ui, 356., &actions) {
        chosen = Some(order[i].3.clone())
    }
    let height = ui.ctx().screen_rect().height()
        - if actions.is_empty() {
            28.
        } else if floating::compact(ui) {
            93.
        } else {
            104.
        };
    floating::frame(ui.ctx()).show(ui, |ui| {
        ui.set_width(338.);
        // Use the available viewport height before scrolling a constrained Area.
        ui.set_max_height(height);
        egui::ScrollArea::vertical()
            .id_salt(("file-commands", &d.paths))
            .max_height(height.max(120.))
            .auto_shrink([false, true])
            .show(ui, |ui| {
                let title = if single {
                    d.paths[0]
                        .file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned()
                } else {
                    format!("{} items selected", d.paths.len())
                };
                let detail = if folder {
                    "Folder".to_owned()
                } else {
                    let kind = if single {
                        d.kind.clone()
                    } else {
                        format!("{} folders", d.folders)
                    };
                    format!(
                        "{kind} · {}",
                        crate::model::bytes(d.total.min(u64::MAX as u128) as u64)
                    )
                };
                floating::header(
                    ui,
                    if folder {
                        "folder"
                    } else if single {
                        "file"
                    } else {
                        "multi"
                    },
                    &title,
                    &detail,
                );
                if single {
                    command(
                        ui,
                        "\u{e8e5}",
                        if !folder && crate::archive::supported(&d.paths[0]) {
                            "Browse and extract…"
                        } else {
                            "Open"
                        },
                        "Enter",
                        if !folder && crate::archive::supported(&d.paths[0]) {
                            BrowseArchive(d.paths[0].clone())
                        } else {
                            Open(d.paths[0].clone())
                        },
                        &mut chosen,
                    );
                }
                for id in crate::personalization::customize::visible(&custom.items) {
                    match id {
                        1 if single && !folder => {
                            let top = ui.cursor().top();
                            if show_apps {
                                highlight(
                                    ui,
                                    egui::Rect::from_min_size(
                                        ui.cursor().min,
                                        vec2(ui.available_width(), floating::row_height(ui)),
                                    ),
                                    true,
                                );
                            }
                            command(
                                ui,
                                "\u{e74c}",
                                "Open with",
                                "❯",
                                SuggestedApps(top),
                                &mut chosen,
                            );
                            if show_apps && matches!(chosen, Some(SuggestedApps(_))) {
                                chosen = None;
                            }
                        }
                        2 if d.folders == 0 && crate::printing::supported(&d.paths) => {
                            command(
                                ui,
                                "\u{e749}",
                                "Print…",
                                "",
                                PrintPreview(d.paths.clone()),
                                &mut chosen,
                            );
                        }
                        3 if single && !folder && shell::can_run_admin(&d.paths[0]) => {
                            command(
                                ui,
                                "\u{ea18}",
                                "Run as administrator",
                                "",
                                RunAdmin(d.paths[0].clone()),
                                &mut chosen,
                            );
                        }
                        4 if single
                            && !folder
                            && !locked
                            && crate::disks::image_type(&d.paths[0]).is_some() =>
                        {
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
                        5 if cloud && !locked => {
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
                        }
                        6 => {
                            command(
                                ui,
                                "\u{e7b8}",
                                "Create archive…",
                                "",
                                CreateZip,
                                &mut chosen,
                            );
                        }
                        7 if folder => {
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
                                "\u{e8a7}",
                                "Open in background tab",
                                "Ctrl+Shift+Enter",
                                BackgroundTab,
                                &mut chosen,
                            );
                        }
                        8 if folder => {
                            command(
                                ui,
                                "\u{e89f}",
                                "Open in split pane",
                                "",
                                OpenSplit,
                                &mut chosen,
                            );
                        }
                        9 if folder => {
                            command(
                                ui,
                                "\u{e721}",
                                "Search in this folder",
                                "",
                                SearchFolder,
                                &mut chosen,
                            );
                        }
                        10 if folder => {
                            command(
                                ui,
                                "\u{e718}",
                                "Add to favorites",
                                "",
                                PinFolder,
                                &mut chosen,
                            );
                        }
                        11 => {
                            command(
                                ui,
                                "\u{e77f}",
                                "Paste into current folder",
                                "Ctrl+V",
                                Paste,
                                &mut chosen,
                            );
                        }
                        12 => {
                            command(
                                ui,
                                "\u{e71b}",
                                if single { "Copy path" } else { "Copy paths" },
                                "",
                                CopyPath,
                                &mut chosen,
                            );
                        }
                        13 => {
                            command(
                                ui,
                                "\u{e7b8}",
                                "Add to shelf",
                                "Ctrl+Shift+A",
                                Stage,
                                &mut chosen,
                            );
                        }
                        14 if !single && !locked => {
                            command(
                                ui,
                                "\u{e8ac}",
                                "Batch rename",
                                "Ctrl+Shift+R",
                                Batch,
                                &mut chosen,
                            );
                        }
                        15 if single => {
                            command(
                                ui,
                                "\u{e838}",
                                "Show in File Explorer",
                                "",
                                Reveal,
                                &mut chosen,
                            );
                        }
                        _ => {}
                    }
                }
                for &&(g, n, _, ref op, enabled) in order.iter().skip(4) {
                    let hint = match op {
                        Folder => "Ctrl+Shift+N",
                        Cut => "Ctrl+X",
                        Copy => "Ctrl+C",
                        Rename => "F2",
                        _ => "Del",
                    };
                    if floating::row(ui, g, n, hint, enabled) {
                        chosen = Some(op.clone())
                    }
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
                if !locked {
                    command(ui, "\u{e712}", "More options", "", ShellMenu, &mut chosen);
                }
            });
    });
    chosen
}
impl App {
    #[cfg(feature = "capture")]
    pub(crate) fn preview_apps(&mut self, ctx: &Context) {
        if let Some(menu) = &mut self.context {
            menu.apps = Some(app_flyout::Flyout::new(
                menu.paths[0].clone(),
                ctx,
                self.tx.clone(),
                true,
                96.,
            ));
        }
    }
    #[cfg(feature = "capture")]
    pub(crate) fn preview_more(&mut self) {
        if let Some(menu) = &mut self.context {
            menu.more = Some(more_menu::More::new(shell::more::sample()));
        }
    }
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
                more: None,
                apps: None,
                page: None,
                pos,
                tab,
                revision: t.revision,
                paths: t.paths(),
            });
        }
    }
    pub(super) fn context_ui(&mut self, ctx: &Context) {
        let Some(mut menu) = self.context.take() else {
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
        let left = ctx.screen_rect().width() >= 676.
            && origin.x > ctx.screen_rect().right() - 676.
            && origin.x >= 320.;
        if menu.page.is_some() {
            origin.x = origin.x.min(ctx.screen_rect().right() - 356.);
            if left && expanded {
                origin.x -= 320.;
            }
        }
        let parent_width = 360.;
        let side = app_flyout::width(ctx);
        let on_left =
            origin.x + parent_width + side > ctx.screen_rect().right() && origin.x >= side;
        if menu.apps.is_some() {
            if on_left {
                origin.x -= side;
            }
            origin.x = origin
                .x
                .min(ctx.screen_rect().right() - parent_width - side)
                .max(0.);
        }
        let area = egui::Area::new(id)
            .order(egui::Order::Foreground)
            .sense(Sense::hover())
            .fixed_pos(origin)
            .constrain_to(ctx.screen_rect().shrink(5.))
            .constrain(true);
        let frame = floating::frame(ctx);
        if let Some(more) = &mut menu.more {
            if self.busy || self.transferring() {
                return;
            }
            match more.show(ctx, area, frame) {
                more_menu::Outcome::Close => return,
                more_menu::Outcome::Root => menu.more = None,
                more_menu::Outcome::Stay => {}
            }
            self.context = Some(menu);
            return;
        }
        let response = egui::Modal::new(id)
            .area(area)
            .frame(egui::Frame::NONE)
            .backdrop_color(Color32::TRANSPARENT)
            .show(ctx, |ui| {
                if let Some(page) = menu.page {
                    let locked = self.transferring() || self.busy;
                    let undo = self.folder_undo();
                    ui.spacing_mut().item_spacing = vec2(2., 0.);
                    ui.set_width(if expanded { 676. } else { 356. });
                    let root = background::Page::Root;
                    let pages = if left { [page, root] } else { [root, page] };
                    ui.horizontal_top(|ui| {
                        let mut result = None;
                        for p in pages.into_iter().take(if expanded { 2 } else { 1 }) {
                            let reply = ui
                                .vertical(|ui| {
                                    let render = |ui: &mut Ui| {
                                        background::contents(
                                            ui,
                                            p,
                                            t,
                                            undo,
                                            locked,
                                            &self.personal.custom.background,
                                        )
                                    };
                                    if p == root {
                                        render(ui)
                                    } else {
                                        frame.show(ui, render).inner
                                    }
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
                    let expanded = menu.apps.is_some();
                    let main = |ui: &mut Ui| {
                        ui.vertical(|ui| {
                            contents(
                                ui,
                                &Details::new(t),
                                self.transferring() || self.busy,
                                &self.personal.custom,
                                cloud,
                                expanded,
                            )
                        })
                        .inner
                    };
                    if let Some(apps) = &mut menu.apps {
                        ui.spacing_mut().item_spacing = vec2(4., 0.);
                        ui.set_width(parent_width + side);
                        ui.horizontal_top(|ui| {
                            let (a, b) = if on_left {
                                (apps.draw(ui, frame), main(ui))
                            } else {
                                (main(ui), apps.draw(ui, frame))
                            };
                            a.or(b)
                        })
                        .inner
                    } else {
                        main(ui)
                    }
                }
            });
        if ctx.input(|i| i.key_pressed(Key::Tab)) {
            return;
        }
        let back = ctx.input(|i| i.key_pressed(Key::ArrowLeft) || i.key_pressed(Key::Escape));
        if expanded && back {
            menu.page = Some(background::Page::Root);
            self.context = Some(menu);
            return;
        }
        if menu.apps.is_some() && back {
            menu.apps = None;
            self.context = Some(menu);
            return;
        }
        let shortcut = ctx.input(|i| {
            if menu.apps.is_some(){return None;}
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
            if matches!(action, Action::Paste)
                && (self.busy || self.transferring() || !shell::has_files())
            {
                return;
            }
            if let Action::SuggestedApps(top) = action {
                if menu.apps.is_none() {
                    menu.apps = Some(app_flyout::Flyout::new(
                        menu.paths[0].clone(),
                        ctx,
                        self.tx.clone(),
                        self.demo,
                        top - response.response.rect.top(),
                    ));
                }
                self.context = Some(menu);
            } else if let Action::ChooseHandler(index) = action {
                if !self.demo {
                    if let Some(apps) = menu.apps {
                        apps.choose(index);
                    }
                }
            } else if matches!(action, Action::ShellMenu) {
                menu.apps = None;
                if self.demo {
                    return;
                }
                let folder = if menu.paths.len() == 1
                    && t.rows.iter().any(|r| r.path == menu.paths[0] && r.dir)
                {
                    menu.paths[0].clone()
                } else {
                    t.at.clone()
                };
                menu.more = Some(more_menu::More::new(shell::more::start(
                    menu.paths.clone(),
                    folder,
                    ctx.clone(),
                    self.tx.clone(),
                )));
                self.context = Some(menu);
            } else if let Action::Here(FolderOp::Page(page)) = action {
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
            Action::BackgroundTab => {
                self.notice = format!("Opened {} in a background tab", model::label(&path));
                self.tabs.push(Tab::new(path));
            }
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
        for _ in 0..14 {
            frame(&mut a, &ctx, vec![]);
        }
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
            for text in ["New folder", "Cut", "Copy", "Rename"] {
                let p = locate(&out, text);
                assert!(p.x > last);
                last = p.x;
            }
            assert!(locate(&out, "Recycle").y > locate(&out, "Cut").y);
            locate(&out, "Search in this folder");
            let pos = locate(&out, "Properties");
            click(&mut a, &ctx, pos, egui::PointerButton::Primary);
            assert!(a.context.is_none());
            assert_eq!(a.details.as_ref().unwrap().folders, 1);
        }
    }
    #[test]
    fn personalized_actions_are_filtered_and_ordered() {
        let (ctx, mut a) = setup();
        a.personal.custom.items.swap(6, 12);
        a.personal.custom.items[5] = -6;
        a.personal.custom.tools = [-1, -2, -3, -4, -5];
        a.tabs[0].select(0, false, false);
        a.open_menu(egui::pos2(848., 528.));
        for _ in 0..3 {
            frame(&mut a, &ctx, vec![]);
        }
        let out = frame(&mut a, &ctx, vec![]);
        assert!(locate(&out, "Add to shelf").y < locate(&out, "Open in new tab").y);
        locate(&out, "More options");
        assert!(!out.shapes.iter().any(|sh|matches!(&sh.shape,egui::Shape::Text(t) if matches!(t.galley.text(),"Create archive…"|"Recycle"))));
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
    fn pdf_print_menu_at_bottom_edge() {
        let (ctx, mut a) = setup();
        std::sync::Arc::make_mut(&mut a.tabs[0].rows)[1].path =
            PathBuf::from(r"C:\Example\CCNA.pdf");
        a.tabs[0].select(1, false, false);
        a.open_menu(egui::pos2(847., 528.));
        for _ in 0..3 {
            frame(&mut a, &ctx, vec![]);
        }
        let out = frame(&mut a, &ctx, vec![]);
        locate(&out, "Print…");
        locate(&out, "More options");
    }
    #[test]
    fn file_menu_exposes_the_app_chooser_at_the_bottom_edge() {
        let (ctx, mut a) = setup();
        a.tabs[0].select(1, false, false);
        a.open_menu(egui::pos2(847., 528.));
        for _ in 0..3 {
            frame(&mut a, &ctx, vec![]);
        }
        let pos = locate(&frame(&mut a, &ctx, vec![]), "Open with");
        frame(&mut a, &ctx, vec![Event::PointerMoved(pos)]);
        for _ in 0..18 {
            frame(&mut a, &ctx, vec![]);
        }
        let out = frame(&mut a, &ctx, vec![]);
        locate(&out, "Choose another app");
        locate(&out, "More options");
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
    fn keyboard_context_and_typeahead_keep_selection() {
        let (ctx, mut app) = setup();
        app.tabs[0].select(1, false, false);
        let key = |key, modifiers| Event::Key {
            key,
            modifiers,
            physical_key: None,
            pressed: true,
            repeat: false,
        };
        let modifiers = egui::Modifiers::SHIFT;
        let _ = ctx.run(
            egui::RawInput {
                modifiers,
                events: vec![key(Key::F10, modifiers)],
                screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, vec2(850., 530.))),
                ..Default::default()
            },
            |ctx| app.draw(ctx),
        );
        assert_eq!(app.context.as_ref().unwrap().paths, app.tabs[0].paths());
        for _ in 0..3 {
            frame(&mut app, &ctx, vec![]);
        }
        frame(&mut app, &ctx, vec![Event::Text("prop".into())]);
        frame(&mut app, &ctx, vec![key(Key::Enter, egui::Modifiers::NONE)]);
        assert!(app.context.is_none());
        assert_eq!(app.details.unwrap().total, 11);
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
