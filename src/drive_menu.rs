// SPDX-License-Identifier: MPL-2.0
//! Location popup shared by Home cards and sidebar drives. Windows controls safe ejection. Hiding an entry affects the current sidebar only.
use super::{egui, network, shell, view, App, Nav, Tab};
use crate::view::floating;
use egui::{vec2, Color32, Context, Key, Pos2, Sense};
use std::collections::HashSet;
use std::path::{Component, Path, PathBuf, Prefix};
use std::process::Command;

#[derive(Default)]
pub(super) struct DriveMenu {
    pub(super) open: bool,
    pub(super) hidden: HashSet<PathBuf>,
    path: PathBuf,
    position: Pos2,
    probe: Option<std::sync::mpsc::Receiver<Option<crate::disks::Actions>>>,
    volume: Option<crate::disks::Actions>,
    favorite: bool,
    more: bool,
    rename: Option<String>,
    error: String,
    focus: bool,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Choice {
    Eject,
    Unmount,
    Open,
    Tab,
    Window,
    Split,
    Pin,
    Copy,
    Paste,
    Explorer,
    Properties,
    Hide,
    Remove,
    Move,
    Rename,
    Terminal,
    CopyItem,
    More,
    Search,
    Manage,
    Windows,
}

// Accept drive-letter paths and validated shares only. In particular, never
// turn a display label, shell URI, device object or relative path into a verb.
pub(super) fn location(p: &Path) -> bool {
    if !p.is_absolute() {
        return false;
    }
    let mut parts = p.components();
    let Some(Component::Prefix(prefix)) = parts.next() else {
        return false;
    };
    match prefix.kind() {
        Prefix::Disk(_) => {
            matches!(parts.next(), Some(Component::RootDir)) && parts.next().is_none()
        }
        Prefix::UNC(..) => network::valid_unc(p),
        _ => false,
    }
}

pub(super) fn folder_location(p: &Path) -> bool {
    if !p.is_absolute() {
        return false;
    }
    match p.components().next() {
        Some(Component::Prefix(prefix)) => match prefix.kind() {
            Prefix::Disk(_) => p.components().skip(1).all(|c| match c {
                Component::RootDir => true,
                Component::Normal(s) => s
                    .to_str()
                    .is_some_and(|s| crate::model::validate_leaf(s).is_ok()),
                _ => false,
            }),
            Prefix::UNC(..) => network::valid_browse_unc(p),
            _ => false,
        },
        _ => false,
    }
}
fn new_window(path: &Path) -> std::io::Result<Command> {
    if !location(path) {
        return Err(std::io::Error::other("Invalid drive location"));
    }
    let mut command = Command::new(std::env::current_exe()?);
    command.arg("--open").arg(path);
    Ok(command)
}

fn shortcut(ctx: &Context) -> Option<Choice> {
    ctx.input(|i| {
        if i.key_pressed(Key::Enter) {
            return Some(if i.modifiers.alt {
                Choice::Properties
            } else if i.modifiers.ctrl {
                Choice::Tab
            } else {
                Choice::Open
            });
        }
        if i.modifiers.ctrl && i.key_pressed(Key::V) {
            return Some(Choice::Paste);
        }
        None
    })
}
struct Target {
    title: String,
    detail: String,
    icon: &'static str,
    pinned: bool,
}
fn contents(
    ui: &mut egui::Ui,
    target: Target,
    can_paste: bool,
    lower: Option<bool>,
    more: bool,
    eject: Option<bool>,
    unmount: Option<bool>,
) -> Option<Choice> {
    use Choice::*;
    let groups: &[&[(Choice, &str, &str, &str)]] = if more {
        &[
            &[(More, "\u{e72b}", "Back", "")],
            &[
                (Search, "\u{e721}", "Search in this folder", ""),
                (Manage, "\u{e713}", "Manage favorites", ""),
                (Windows, "\u{e8a7}", "Windows Properties…", ""),
            ],
        ]
    } else if let Some(lower) = lower {
        &[
            &[
                (Tab, "\u{e8a7}", "Open in new tab", "Ctrl+Click"),
                (Window, "\u{e8a7}", "Open in new window", ""),
                (Split, "\u{e89f}", "Open in split pane", ""),
            ],
            &[
                (Remove, "\u{e718}", "Remove from favorites", "Q"),
                (
                    Move,
                    "\u{e8fd}",
                    if lower {
                        "Move back to favorites"
                    } else {
                        "Move to the list below"
                    },
                    "",
                ),
                (Rename, "\u{e8ac}", "Rename", "F2"),
            ],
            &[
                (Terminal, "\u{e756}", "Open in Terminal", ""),
                (Explorer, "\u{e8b7}", "Open in Windows File Explorer", ""),
                (Paste, "\u{e77f}", "Paste", "Ctrl+V"),
                (CopyItem, "\u{e8c8}", "Copy", "Ctrl+C"),
                (Copy, "\u{e71b}", "Copy path", ""),
                (Properties, "\u{e946}", "Properties", "Alt+Enter"),
            ],
            &[(More, "", "More options", "›")],
        ]
    } else {
        &[
            &[
                (Open, "\u{e8e5}", "Open", "Enter"),
                (Tab, "\u{e8a7}", "Open in new tab", "Ctrl+Click"),
                (Window, "\u{e8a7}", "Open in new window", ""),
                (Split, "\u{e89f}", "Open in split pane", ""),
            ],
            &[
                (Pin, "\u{e718}", "Add to favorites", ""),
                (Copy, "\u{e71b}", "Copy path", ""),
                (Paste, "\u{e77f}", "Paste here…", "Ctrl+V"),
            ],
            &[
                (Explorer, "\u{e8b7}", "Open in File Explorer", ""),
                (Properties, "\u{e946}", "Properties", "Alt+Enter"),
            ],
            &[
                (Eject, "\u{e898}", "Eject…", ""),
                (Unmount, "\u{e898}", "Unmount…", ""),
                (Hide, "\u{e890}", "Hide from sidebar", "This session"),
            ],
        ]
    };
    let tools = if more {
        vec![]
    } else if lower.is_some() {
        vec![
            (CopyItem, "copy", "Copy", "Copy · Ctrl+C", true),
            (Paste, "paste", "Paste", "Paste · Ctrl+V", can_paste),
            (Rename, "rename", "Rename", "Rename · F2", true),
            (Copy, "link", "Copy path", "Copy path", true),
        ]
    } else {
        vec![
            (Copy, "link", "Copy path", "Copy path", true),
            (Paste, "paste", "Paste", "Paste here… · Ctrl+V", can_paste),
            if target.pinned {
                (Remove, "unpin", "Unpin", "Remove from favorites", true)
            } else {
                (Pin, "pin", "Pin", "Add to favorites", true)
            },
            (Properties, "info", "Info", "Properties · Alt+Enter", true),
        ]
    };
    let actions: Vec<_> = tools.iter().map(|&(_, g, n, f, e)| (g, n, f, e)).collect();
    let mut selected = floating::strip(ui, 356., &actions).map(|i| tools[i].0);
    floating::frame(ui.ctx()).show(ui, |ui| {
        ui.set_width(338.);
        floating::header(ui, target.icon, &target.title, &target.detail);
        let mut previous = None;
        for (idx, group) in groups.iter().enumerate() {
            for &(choice, icon, title, tip) in *group {
                if tools.iter().any(|t| t.0 == choice)
                    || (choice == Pin && target.pinned)
                    || (choice == Eject && eject.is_none())
                    || (choice == Unmount && unmount.is_none())
                {
                    continue;
                }
                if previous.is_some_and(|p| p != idx) {
                    let (r, _) =
                        ui.allocate_exact_size(vec2(ui.available_width(), 9.), Sense::hover());
                    ui.painter().hline(
                        r.x_range(),
                        r.center().y,
                        (1., Color32::from_white_alpha(26)),
                    );
                }
                previous = Some(idx);
                let enabled = (choice != Paste || can_paste)
                    && (choice != Eject || eject == Some(true))
                    && (choice != Unmount || unmount == Some(true));
                let g = match choice {
                    Window => "window",
                    Explorer => "explorer",
                    Remove => "unpin",
                    Windows => "info",
                    _ => icon,
                };
                if floating::row(ui, g, title, tip, enabled) {
                    selected = Some(choice)
                }
            }
        }
    });
    selected
}

impl App {
    pub(super) fn show_favorite_menu(&mut self, path: PathBuf, pos: Pos2) {
        if self.dialog.is_some() || !self.favorites.pins.iter().any(|p| p.path == path) {
            return;
        }
        let m = &mut self.drive_menu;
        m.favorite = true;
        m.more = false;
        m.rename = None;
        m.error.clear();
        m.path = path;
        m.position = pos;
        m.open = true;
    }
    fn cloud_location(&self, path: &Path) -> bool {
        self.clouds.iter().any(|r| r.path == path)
    }
    pub(super) fn show_drive_menu(&mut self, path: PathBuf, pos: Pos2) {
        if (!location(&path) && !self.cloud_location(&path)) || self.dialog.is_some() {
            self.drive_menu.open = false;
            return;
        }
        self.drive_menu.volume = None;
        self.drive_menu.probe = None;
        if !self.demo && location(&path) && !path.to_string_lossy().starts_with("\\\\") {
            let (tx, rx) = std::sync::mpsc::channel();
            self.drive_menu.probe = Some(rx);
            let p = path.clone();
            std::thread::spawn(move || {
                let _ = tx.send(crate::disks::probe(&p));
            });
        }
        self.drive_menu.favorite = false;
        self.drive_menu.more = false;
        self.drive_menu.rename = None;
        self.drive_menu.error.clear();
        self.drive_menu.path = path;
        self.drive_menu.position = pos;
        self.drive_menu.open = true;
    }
    pub(super) fn open_drive_tab(&mut self, path: PathBuf, split: bool, ctx: &Context) {
        if !folder_location(&path) {
            self.notice = "Choose a drive or network folder.".into();
            return;
        }
        self.unlink_panes();
        let idx = self.tabs.len();
        self.tabs.push(Tab::new(path));
        if split {
            if self.panes.len() == 1 {
                self.panes.push(idx);
            }
            self.active = 1 - self.active;
        }
        self.show_tab(idx, ctx);
    }
    fn drive_action(&mut self, choice: Choice, path: PathBuf, ctx: &Context) {
        use crate::favorites::Edit;
        let fav = self.drive_menu.favorite;
        if fav {
            let Some(pin) = self.favorites.pins.iter().find(|p| p.path == path) else {
                return;
            };
            match choice {
                Choice::More => {
                    self.drive_menu.more = !self.drive_menu.more;
                    self.drive_menu.open = true;
                    return;
                }
                Choice::Manage => {
                    self.open_favorites();
                    return;
                }
                Choice::Rename => {
                    self.drive_menu.open = true;
                    self.drive_menu.focus = true;
                    self.drive_menu.rename = Some(pin.title.clone());
                    return;
                }
                Choice::Remove | Choice::Move => {
                    let edit = if choice == Choice::Remove {
                        Edit::Remove
                    } else {
                        Edit::Move
                    };
                    self.notice = match self.favorites.edit(&path, edit) {
                        Ok(()) => "Favorites updated".into(),
                        Err(e) => e.to_string(),
                    };
                    return;
                }
                _ => (),
            }
            if !folder_location(&path) {
                self.notice = "Unsupported favorite path.".into();
                return;
            }
        } else if !location(&path) && !self.cloud_location(&path) {
            return;
        }
        // No physical clipboard, shell or file actions from a capture instance.
        if self.demo
            && !matches!(
                choice,
                Choice::Hide | Choice::Properties | Choice::Tab | Choice::Split
            )
        {
            return;
        }
        match choice {
            Choice::Unmount => {
                if !fav && !self.active_operations() {
                    if let Some(crate::disks::Actions {
                        id,
                        unmount: Some(target),
                        ..
                    }) = self.drive_menu.volume.take()
                    {
                        self.show_unmount(path, Some((id, target)));
                    }
                }
            }
            Choice::Eject => {
                if !fav && !self.active_operations() {
                    if let Some(id) = self.drive_menu.volume.take() {
                        self.show_eject(path, id.id);
                    }
                }
            }
            Choice::Open => self.go(self.panes[self.active], path, Nav::Open, ctx),
            Choice::Tab | Choice::Split => self.open_drive_tab(path, choice == Choice::Split, ctx),
            Choice::Window => {
                let command = if fav || self.cloud_location(&path) {
                    std::env::current_exe().map(|exe| {
                        let mut cmd = Command::new(exe);
                        cmd.arg("--favorite").arg(&path);
                        cmd
                    })
                } else {
                    new_window(&path)
                };
                if let Err(e) = command.and_then(|mut cmd| cmd.spawn()) {
                    self.notice = format!("Could not open another MonkeyRoam window. {e}");
                }
            }
            Choice::Pin => self.pin_folder(&path),
            Choice::Copy => {
                self.cut = None;
                ctx.copy_text(path.display().to_string());
                self.notice = "Location copied.".into();
            }
            Choice::Paste => {
                if self.busy || self.dialog.is_some() {
                    return;
                }
                self.clip_read(path, ctx);
            }
            Choice::Explorer => {
                super::send(self.tx.clone(), ctx.clone(), move || {
                    super::Msg::Shell(shell::open(&path))
                });
            }
            Choice::Properties if fav || self.cloud_location(&path) => self.folder_properties(path),
            Choice::Properties => self.drive_properties(path),
            Choice::Terminal => self.folder_terminal(path, ctx),
            Choice::Windows => self.shell_item(path, true, ctx),
            Choice::CopyItem => {
                self.clip_write(vec![path], false, ctx);
            }
            Choice::Search => self.search_folder(&path),
            Choice::Remove | Choice::Move | Choice::Rename | Choice::More | Choice::Manage => (),
            Choice::Hide => {
                self.drive_menu.hidden.insert(path);
                self.notice = "Hidden from the sidebar for this session.".into();
            }
        }
    }
    pub(super) fn drive_menu_ui(&mut self, ctx: &Context) {
        if !self.drive_menu.open {
            return;
        }
        if (!self.demo && ctx.input(|i| !i.focused)) || self.dialog.is_some() {
            self.drive_menu.open = false;
            return;
        }
        if let Some(rx) = &self.drive_menu.probe {
            match rx.try_recv() {
                Ok(id) => {
                    self.drive_menu.volume = id;
                    self.drive_menu.probe = None;
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => self.drive_menu.probe = None,
                Err(_) => ctx.request_repaint_after(std::time::Duration::from_millis(60)),
            }
        }
        if self.drive_menu.more
            && ctx.input(|i| i.key_pressed(Key::Escape) || i.key_pressed(Key::ArrowLeft))
        {
            self.drive_menu.more = false;
            return;
        }
        let lower = if self.drive_menu.favorite {
            let Some(pin) = self
                .favorites
                .pins
                .iter()
                .find(|p| p.path == self.drive_menu.path)
            else {
                self.drive_menu.open = false;
                return;
            };
            Some(pin.lower)
        } else {
            None
        };
        if let Some(mut name) = self.drive_menu.rename.take() {
            let mut save = false;
            let mut cancel = false;
            let response = egui::Modal::new("rename-favorite".into()).show(ctx, |ui| {
                ui.set_width(360.);
                ui.heading("Rename favorite");
                ui.weak("Only the label changes. The folder stays where it is.");
                ui.add(egui::Label::new(self.drive_menu.path.display().to_string()).truncate());
                let field = ui.add(
                    egui::TextEdit::singleline(&mut name)
                        .desired_width(350.)
                        .char_limit(80),
                );
                if std::mem::take(&mut self.drive_menu.focus) {
                    field.request_focus();
                }
                if !self.drive_menu.error.is_empty() {
                    ui.colored_label(view::accent(), &self.drive_menu.error);
                }
                ui.horizontal(|ui| {
                    save = ui.button("Save").clicked() || ctx.input(|i| i.key_pressed(Key::Enter));
                    cancel = ui.button("Cancel").clicked();
                });
            });
            if cancel || response.should_close() {
                self.drive_menu.open = false;
                return;
            }
            if save {
                match self
                    .favorites
                    .edit(&self.drive_menu.path, crate::favorites::Edit::Rename(&name))
                {
                    Ok(()) => {
                        self.drive_menu.open = false;
                        self.notice = "Favorite renamed".into();
                        return;
                    }
                    Err(e) => self.drive_menu.error = e.to_string(),
                }
            }
            self.drive_menu.rename = Some(name);
            return;
        }
        let id = egui::Id::new((
            "orbit-drive-menu",
            self.drive_menu.favorite,
            self.drive_menu.more,
        ));
        let popup = egui::Area::new(id)
            .order(egui::Order::Foreground)
            .sense(Sense::hover())
            .fixed_pos(self.drive_menu.position)
            .constrain_to(ctx.screen_rect().shrink(8.))
            .constrain(true);
        let p = &self.drive_menu.path;
        let pin = self.favorites.pins.iter().find(|f| f.path == *p);
        let mut target = Target {
            icon: "folder",
            title: pin.map_or_else(
                || {
                    p.file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned()
                },
                |f| f.title.clone(),
            ),
            detail: p.display().to_string(),
            pinned: pin.is_some(),
        };
        if lower.is_none() {
            if let Some((_, net, local, name)) = self.drives.iter().find(|d| d.0 == *p) {
                target.title = format!(
                    "{} ({})",
                    name,
                    p.display().to_string().trim_end_matches('\\')
                );
                target.icon = if *net { "network" } else { "drive" };
                if let Some((free, total)) = if *net {
                    self.probes.state(p).capacity()
                } else {
                    *local
                } {
                    target.detail = format!(
                        "{} free of {}",
                        crate::model::bytes(free),
                        crate::model::bytes(total)
                    )
                }
            } else if self.cloud_location(p) {
                target.icon = "cloud"
            }
        }
        let can_paste = !self.busy && (self.demo || shell::has_files());
        let response = egui::Modal::new(id)
            .area(popup)
            .frame(egui::Frame::NONE)
            .backdrop_color(Color32::TRANSPARENT)
            .show(ctx, |ui| {
                contents(
                    ui,
                    target,
                    can_paste,
                    lower,
                    self.drive_menu.more,
                    self.drive_menu
                        .volume
                        .as_ref()
                        .filter(|a| a.eject)
                        .map(|_| !self.active_operations()),
                    self.drive_menu
                        .volume
                        .as_ref()
                        .and_then(|a| a.unmount.as_ref())
                        .map(|_| !self.active_operations()),
                )
            });
        if response.should_close() || ctx.input(|i| i.key_pressed(Key::Tab)) {
            self.drive_menu.open = false;
            return;
        }
        if let Some(choice) = response
            .inner
            .or_else(|| {
                if lower.is_some() {
                    ctx.input(|i| {
                        if i.modifiers.is_none() && i.key_pressed(Key::Q) {
                            Some(Choice::Remove)
                        } else if i.key_pressed(Key::F2) {
                            Some(Choice::Rename)
                        } else if i.modifiers.ctrl && i.key_pressed(Key::C) {
                            Some(Choice::CopyItem)
                        } else {
                            None
                        }
                    })
                } else {
                    None
                }
            })
            .or_else(|| shortcut(ctx))
        {
            self.drive_menu.open = false;
            if choice == Choice::Paste && !can_paste {
                return;
            }
            if choice == Choice::Remove && !self.drive_menu.favorite {
                if let Err(e) = self
                    .favorites
                    .edit(&self.drive_menu.path, crate::favorites::Edit::Remove)
                {
                    self.notice = e.to_string()
                }
                return;
            }
            self.drive_action(choice, self.drive_menu.path.clone(), ctx);
            ctx.request_repaint();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn frame(a: &mut App, ctx: &Context, events: Vec<egui::Event>) -> egui::FullOutput {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, vec2(850., 530.))),
            events,
            ..Default::default()
        };
        ctx.run(input, |ctx| a.drive_menu_ui(ctx))
    }
    #[test]
    fn right_click_sidebar_and_home_card_target_same_drive() {
        for label in ["Local Disk (C:)", "Local Disk  (C:)"] {
            let ctx = Context::default();
            view::theme(&ctx);
            let mut a = App::start(&ctx, vec![crate::model::HOME.into()], true);
            let mut draw = |events| {
                ctx.run(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            Pos2::ZERO,
                            vec2(1600., 1100.),
                        )),
                        events,
                        ..Default::default()
                    },
                    |ctx| a.draw(ctx),
                )
            };
            draw(vec![]);
            let out = draw(vec![]);
            let pos = out
                .shapes
                .iter()
                .find_map(|s| match &s.shape {
                    egui::Shape::Text(t) if t.galley.text() == label => {
                        Some(t.pos + t.galley.size() * 0.5)
                    }
                    _ => None,
                })
                .unwrap_or_else(|| panic!("missing {label}"));
            for pressed in [true, false] {
                draw(vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Secondary,
                        pressed,
                        modifiers: Default::default(),
                    },
                ]);
            }
            draw(vec![]);
            let out = draw(vec![]);
            let pos = out
                .shapes
                .iter()
                .find_map(|s| match &s.shape {
                    egui::Shape::Text(t) if t.galley.text() == "Info" => {
                        Some(t.pos + t.galley.size() * 0.5)
                    }
                    _ => None,
                })
                .unwrap();
            for pressed in [true, false] {
                draw(vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: Default::default(),
                    },
                ]);
            }
            draw(vec![]);
            let dialog = draw(vec![]);
            for field in [
                "Drive Properties",
                "Windows Properties…",
                "Capacity",
                "Free",
                "Used",
                "Where the space goes",
            ] {
                assert!(
                    dialog
                        .shapes
                        .iter()
                        .any(|s| matches!(&s.shape,egui::Shape::Text(t) if t.galley.text()==field)),
                    "{label}: {field}"
                );
            }
            assert!(!a.drive_menu.open && a.details.is_some(), "{label}");
            assert_eq!(a.drive_menu.path, Path::new(r"C:\"));
            assert!(a.tabs[0].home() && a.jobs.is_empty());
            assert!(out
                .shapes
                .iter()
                .any(|s| matches!(&s.shape,egui::Shape::Text(t) if t.galley.text()=="Info")));
        }
    }
    #[test]
    fn favorite_right_click_targets_tile_and_sidebar() {
        for sidebar in [true, false] {
            let ctx = Context::default();
            view::theme(&ctx);
            let mut a = App::start(&ctx, vec![crate::model::HOME.into()], true);
            let path = a.favorites.pins[0].path.clone();
            let label = a.favorites.pins[0].title.clone();
            let mut draw = |events| {
                ctx.run(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            Pos2::ZERO,
                            vec2(1600., 1100.),
                        )),
                        events,
                        ..Default::default()
                    },
                    |ctx| a.draw(ctx),
                )
            };
            draw(vec![]);
            let out = draw(vec![]);
            let pos = out
                .shapes
                .iter()
                .find_map(|s| match &s.shape {
                    egui::Shape::Text(t)
                        if t.galley.text() == label && (t.pos.x < 235.) == sidebar =>
                    {
                        Some(t.pos + t.galley.size() * 0.5)
                    }
                    _ => None,
                })
                .unwrap();
            let click = |pos, button, pressed| {
                vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button,
                        pressed,
                        modifiers: Default::default(),
                    },
                ]
            };
            for pressed in [true, false] {
                draw(click(pos, egui::PointerButton::Secondary, pressed));
            }
            draw(vec![]);
            let out = draw(vec![]);
            let target = out
                .shapes
                .iter()
                .find_map(|s| match &s.shape {
                    egui::Shape::Text(t) if t.galley.text() == "Properties" => {
                        Some(t.pos + t.galley.size() * 0.5)
                    }
                    _ => None,
                })
                .expect("favorite properties command");
            for pressed in [true, false] {
                draw(click(target, egui::PointerButton::Primary, pressed));
            }
            draw(vec![]);
            let out = draw(vec![]);
            assert!(out.shapes.iter().any(|s|matches!(&s.shape,egui::Shape::Text(t) if t.galley.text()==format!("{}  ·  Properties",crate::model::label(&path)))));
            assert!(a.tabs[0].home() && a.details.is_some() && !a.drive_menu.open);
        }
    }
    #[test]
    fn favorite_popup_fits_and_moves_back() {
        let ctx = Context::default();
        view::theme(&ctx);
        let mut a = App::start(&ctx, vec![crate::model::HOME.into()], true);
        let path = a.favorites.pins[0].path.clone();
        for lower in [false, true] {
            a.show_favorite_menu(path.clone(), egui::pos2(849., 529.));
            for _ in 0..3 {
                frame(&mut a, &ctx, vec![]);
            }
            let out = frame(&mut a, &ctx, vec![]);
            for title in [
                "Open in new tab",
                "Open in new window",
                "Open in split pane",
                "Remove from favorites",
                "Rename",
                "Open in Terminal",
                "Open in Windows File Explorer",
                "Paste",
                "Copy",
                "Copy path",
                "Properties",
                "More options",
            ] {
                locate(&out, title);
            }
            let pos = locate(
                &out,
                if lower {
                    "Move back to favorites"
                } else {
                    "Move to the list below"
                },
            );
            for pressed in [true, false] {
                frame(
                    &mut a,
                    &ctx,
                    vec![
                        egui::Event::PointerMoved(pos),
                        egui::Event::PointerButton {
                            pos,
                            button: egui::PointerButton::Primary,
                            pressed,
                            modifiers: Default::default(),
                        },
                    ],
                );
            }
            assert_eq!(
                a.favorites
                    .pins
                    .iter()
                    .find(|p| p.path == path)
                    .unwrap()
                    .lower,
                !lower
            );
        }
    }
    fn popup() -> (App, Context, egui::FullOutput) {
        let ctx = Context::default();
        view::theme(&ctx);
        let mut a = App::start(&ctx, vec![crate::model::HOME.into()], true);
        a.show_drive_menu(PathBuf::from(r"Z:\"), egui::pos2(848., 528.));
        for _ in 0..3 {
            frame(&mut a, &ctx, vec![]);
        }
        let out = frame(&mut a, &ctx, vec![]);
        (a, ctx, out)
    }
    fn locate(out: &egui::FullOutput, text: &str) -> Pos2 {
        out.shapes
            .iter()
            .find_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.galley.text() == text => {
                    let r = egui::Rect::from_min_size(t.pos, t.galley.size());
                    assert!(s.clip_rect.expand(1.).contains_rect(r), "{text} clipped");
                    assert!(
                        r.left() >= 0. && r.top() >= 0. && r.right() <= 850. && r.bottom() <= 530.,
                        "{text} outside screen"
                    );
                    Some(r.center())
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("missing {text}"))
    }
    #[test]
    fn eject_is_visible_for_capable_drives() {
        let (mut a, ctx, _) = popup();
        a.drive_menu.volume = Some(crate::disks::Actions {
            id: vec![0; 64],
            eject: true,
            unmount: Some(crate::disks::Target::Letter),
        });
        for _ in 0..3 {
            frame(&mut a, &ctx, vec![]);
        }
        let out = frame(&mut a, &ctx, vec![]);
        locate(&out, "Eject…");
        locate(&out, "Unmount…");
        locate(&out, "Info");
    }
    #[test]
    fn drive_popup_fits_and_hide_is_session_only() {
        let (mut a, ctx, out) = popup();
        for entry in [
            "Open",
            "Open in new tab",
            "Open in new window",
            "Open in split pane",
            "Pin",
            "Copy path",
            "Paste",
            "Open in File Explorer",
            "Info",
        ] {
            locate(&out, entry);
        }
        let pos = locate(&out, "Hide from sidebar");
        for pressed in [true, false] {
            frame(
                &mut a,
                &ctx,
                vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: Default::default(),
                    },
                ],
            );
        }
        assert!(!a.drive_menu.open);
        assert!(a.drive_menu.hidden.contains(Path::new(r"Z:\")));
        assert!(DriveMenu::default().hidden.is_empty());
        assert_eq!(a.tabs.len(), 1);
        assert!(a.jobs.is_empty());
    }
    #[test]
    fn escape_dismisses_drive_without_side_effects() {
        let (mut a, ctx, _) = popup();
        frame(
            &mut a,
            &ctx,
            vec![egui::Event::Key {
                key: Key::Escape,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Default::default(),
            }],
        );
        assert!(!a.drive_menu.open && a.drive_menu.hidden.is_empty());
        assert_eq!(a.tabs.len(), 1);
        assert!(a.jobs.is_empty() && a.dialog.is_none());
    }
    #[test]
    fn window_arguments_are_separate_and_reject_non_locations() {
        for value in [r"Z:\", r"\\example.invalid\test\Music & Audio"] {
            let command = new_window(Path::new(value)).unwrap();
            assert_eq!(command.get_args().collect::<Vec<_>>(), ["--open", value]);
        }
        for value in [
            "",
            "relative",
            r"Z:foo",
            r"Z:\foo.exe",
            r"\\.\PhysicalDrive0",
            r"\\server\share\..\a",
            r"\\user@server\share",
            "https://example.invalid",
        ] {
            assert!(new_window(Path::new(value)).is_err(), "{value}");
        }
    }
}
