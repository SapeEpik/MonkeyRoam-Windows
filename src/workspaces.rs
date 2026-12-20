// SPDX-License-Identifier: MPL-2.0
//! User-named snapshots of navigation state. Never persist pending transfers,
//! selections, search results or file data in a workspace.
use crate::{
    egui,
    model::{state, Nav, Tab, HOME},
    App,
};
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::{self, Read, Write};
use std::path::{Component, Path, PathBuf, Prefix};

const MAX_BYTES: u64 = 4 * 1024 * 1024;
#[derive(Clone, Serialize, Deserialize, PartialEq, Debug)]
struct Layout {
    name: String,
    tabs: Vec<PathBuf>,
    panes: Vec<usize>,
    active: usize,
    preview: bool,
}

fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name == name.trim()
        && name.chars().count() <= 64
        && !name.chars().any(char::is_control)
}
fn valid_location(path: &Path) -> bool {
    if path == Path::new(HOME) {
        return true;
    }
    let Some(text) = path.to_str() else {
        return false;
    };
    if text.chars().any(char::is_control) || !path.is_absolute() {
        return false;
    }
    let mut parts = path.components();
    let Some(Component::Prefix(prefix)) = parts.next() else {
        return false;
    };
    match prefix.kind() {
        Prefix::Disk(_) => (),
        Prefix::UNC(server, share) if !server.is_empty() && !share.is_empty() => (),
        _ => return false,
    }
    parts.all(|part| match part {
        Component::Normal(s) => !s.to_string_lossy().contains(':'),
        Component::RootDir => true,
        _ => false,
    })
}
fn invalid(reason: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, reason)
}

impl Layout {
    fn capture(app: &App, name: &str) -> Self {
        Self {
            name: name.trim().to_owned(),
            tabs: app.tabs.iter().map(|t| t.at.clone()).collect(),
            panes: app.panes.clone(),
            active: app.active,
            preview: app.preview,
        }
    }
    fn validate(&self) -> io::Result<()> {
        if !valid_name(&self.name) {
            return Err(invalid("Choose a workspace name of 1–64 characters."));
        }
        if !(1..=256).contains(&self.tabs.len()) || !self.tabs.iter().all(|p| valid_location(p)) {
            return Err(invalid(
                "A workspace needs 1–256 regular folder or Home tabs.",
            ));
        }
        if !(1..=2).contains(&self.panes.len())
            || self.active >= self.panes.len()
            || self.panes.iter().any(|&i| i >= self.tabs.len())
            || self.panes.windows(2).any(|p| p[0] == p[1])
        {
            return Err(invalid("Invalid saved pane configuration."));
        }
        Ok(())
    }
    fn reopen(&self, app: &mut App, ctx: &egui::Context) -> io::Result<()> {
        self.validate()?;
        // Never block the UI probing a disconnected share. List visible panes
        // independently. The normal tab loader handles the remaining tabs.
        app.unlink_panes();
        app.tabs = self.tabs.iter().cloned().map(Tab::new).collect();
        app.panes = self.panes.clone();
        app.active = self.active;
        app.preview = self.preview;
        app.viewed = None;
        app.schedule_preview(0);
        app.drag = None;
        app.focus = None;
        for &idx in &self.panes {
            app.go(idx, self.tabs[idx].clone(), Nav::Initial, ctx);
        }
        Ok(())
    }
}

fn validate(items: &[Layout]) -> io::Result<()> {
    let mut names = std::collections::HashSet::new();
    for layout in items {
        layout.validate()?;
        if !names.insert(layout.name.to_lowercase()) {
            return Err(invalid("A workspace already has that name."));
        }
    }
    Ok(())
}
fn load(path: &Path) -> io::Result<Vec<Layout>> {
    let file = match fs::File::open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e),
    };
    let mut data = Vec::new();
    file.take(MAX_BYTES + 1).read_to_end(&mut data)?;
    if data.len() as u64 > MAX_BYTES {
        return Err(invalid("Workspace file too large."));
    }
    let items: Vec<Layout> = serde_json::from_slice(&data)?;
    validate(&items)?;
    Ok(items)
}
fn save(path: &Path, old: &[Layout], items: &[Layout]) -> io::Result<()> {
    validate(items)?;
    let data = serde_json::to_vec_pretty(items)?;
    if data.len() as u64 > MAX_BYTES {
        return Err(invalid("Workspace file too large."));
    }
    let dir = path
        .parent()
        .ok_or_else(|| invalid("Local settings directory unavailable."))?;
    fs::create_dir_all(dir)?;
    let lock = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(path.with_extension("lock"))?;
    lock.try_lock()
        .map_err(|_| invalid("Workspaces are busy. Reopen this panel."))?;
    if load(path)? != old {
        return Err(invalid(
            "Workspaces changed in another window. Reopen this panel.",
        ));
    }
    let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
    let mut out = fs::File::create_new(&tmp)?;
    let write = (|| {
        out.write_all(&data)?;
        out.sync_all()?;
        drop(out);
        fs::rename(&tmp, path)
    })();
    if write.is_err() {
        let _ = fs::remove_file(tmp);
    }
    write
}

#[derive(Default)]
pub(super) struct Workspaces {
    pub(super) open: bool,
    layouts: Vec<Layout>,
    draft: String,
    error: String,
    read_only: bool,
    confirm: Option<Edit>,
}
#[derive(Clone, Copy)]
enum Edit {
    Update(usize),
    Remove(usize),
}

impl App {
    pub(super) fn open_workspaces(&mut self) {
        if self.dialog.is_some() {
            return;
        }
        let mut ws = Workspaces {
            open: true,
            ..Default::default()
        };
        if self.demo {
            ws.layouts = self.workspaces.layouts.clone();
        } else {
            let path = state().with_file_name("workspaces.json");
            let result = if path.is_absolute() {
                load(&path)
            } else {
                Err(invalid("LOCALAPPDATA is unavailable."))
            };
            match result {
                Ok(items) => ws.layouts = items,
                Err(e) => {
                    ws.error = format!("Cannot load saved workspaces. {e}");
                    ws.read_only = true;
                }
            }
        }
        self.workspaces = ws;
    }

    pub(super) fn workspaces_ui(&mut self, ctx: &egui::Context) {
        if !self.workspaces.open || self.dialog.is_some() {
            return;
        }
        let mut ws = std::mem::take(&mut self.workspaces);
        let mut open = None;
        let mut save_as = false;
        let mut edit = None;
        let response=egui::Modal::new(egui::Id::new("workspace-library")).show(ctx,|ui|{
            ui.set_width(480.);
            ui.heading("Workspaces");
            ui.label("Save all tabs, the split layout, active pane and preview. Opening a workspace replaces the current tabs.");
            ui.add_space(8.);
            ui.horizontal(|ui|{
                ui.add(egui::TextEdit::singleline(&mut ws.draft).hint_text("Workspace name").desired_width(315.).char_limit(64));
                save_as=ui.add_enabled(!ws.read_only&&valid_name(ws.draft.trim()),egui::Button::new("Save current")).clicked();
            });
            ui.separator();
            if ws.layouts.is_empty()&&!ws.read_only{ui.weak("No saved workspaces yet.");}
            egui::ScrollArea::vertical().max_height((ctx.screen_rect().height()-300.).clamp(100.,390.)).show(ui,|ui|{
                for (i,w) in ws.layouts.iter().enumerate(){
                    ui.push_id(i,|ui|{
                        ui.horizontal(|ui|{
                            ui.add_sized([220.,24.],egui::Label::new(egui::RichText::new(&w.name).strong()).truncate()).on_hover_text(&w.name);
                            if ui.button("Open").clicked(){open=Some(i);}
                            if ui.button("Update").clicked(){ws.confirm=Some(Edit::Update(i));}
                            if ui.button("Remove").clicked(){ws.confirm=Some(Edit::Remove(i));}
                        });
                        let where_to=w.panes.iter().map(|&idx|crate::model::address(&w.tabs[idx])).collect::<Vec<_>>().join("   |   ");
                        ui.add(egui::Label::new(egui::RichText::new(format!("{} tabs · {}",w.tabs.len(),where_to)).weak()).truncate()).on_hover_text(where_to);
                        ui.separator();
                    });
                }
            });
            if let Some(action)=ws.confirm{
                let (verb,i)=match action{Edit::Update(i)=>("Replace",i),Edit::Remove(i)=>("Remove",i)};
                ui.label(format!("{verb} the saved layout “{}”?",ws.layouts[i].name));
                ui.horizontal(|ui|{
                    if ui.button(verb).clicked(){edit=Some(action);ws.confirm=None;}
                    if ui.button("Cancel").clicked(){ws.confirm=None;}
                });
            }
            if !ws.error.is_empty(){ui.colored_label(ui.visuals().error_fg_color,&ws.error);}
            if ui.button("Close").clicked(){ws.open=false;}
        });
        if response.should_close() {
            ws.open = false;
        }
        if let Some(i) = open {
            match ws.layouts[i].reopen(self, ctx) {
                Ok(()) => ws.open = false,
                Err(e) => ws.error = e.to_string(),
            }
        } else if save_as || edit.is_some() {
            let mut next = ws.layouts.clone();
            match edit {
                Some(Edit::Remove(i)) => {
                    next.remove(i);
                }
                Some(Edit::Update(i)) => next[i] = Layout::capture(self, &ws.layouts[i].name),
                None => next.push(Layout::capture(self, &ws.draft)),
            }
            let result = if self.demo {
                validate(&next)
            } else {
                save(
                    &state().with_file_name("workspaces.json"),
                    &ws.layouts,
                    &next,
                )
            };
            match result {
                Ok(()) => {
                    ws.layouts = next;
                    ws.confirm = None;
                    ws.error.clear();
                    ws.draft.clear();
                }
                Err(e) => ws.error = e.to_string(),
            }
        }
        self.workspaces = ws;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    struct Sandbox(PathBuf);
    impl Sandbox {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!(
                "Orbit-workspaces-{:?}-{}-{}",
                std::thread::current().id(),
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            ));
            fs::create_dir(&path).unwrap();
            Self(path)
        }
    }
    impl Drop for Sandbox {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    fn pair() -> Layout {
        Layout {
            name: "Studio 🌐".into(),
            tabs: vec![
                HOME.into(),
                r"C:\Design".into(),
                r"\\example.invalid\team\東京".into(),
            ],
            panes: vec![2, 1],
            active: 1,
            preview: true,
        }
    }
    #[test]
    fn named_layout_round_trip_update_remove_and_stale_writer() {
        let root = Sandbox::new();
        let path = root.0.join("workspaces.json");
        let initial = vec![pair()];
        save(&path, &[], &initial).unwrap();
        assert_eq!(load(&path).unwrap(), initial);
        let mut changed = initial.clone();
        changed[0].active = 0;
        save(&path, &initial, &changed).unwrap();
        assert!(save(&path, &initial, &[]).is_err());
        assert_eq!(load(&path).unwrap(), changed);
        save(&path, &changed, &[]).unwrap();
        assert!(load(&path).unwrap().is_empty());
    }
    #[test]
    fn corrupt_storage_is_preserved() {
        let root = Sandbox::new();
        let path = root.0.join("workspaces.json");
        fs::write(&path, b"{bad").unwrap();
        assert!(load(&path).is_err());
        assert!(save(&path, &[], &[pair()]).is_err());
        assert_eq!(fs::read(path).unwrap(), b"{bad");
    }
    #[test]
    fn rejects_invalid_layouts_and_duplicate_names() {
        let mut duplicate = pair();
        duplicate.name = duplicate.name.to_lowercase();
        assert!(validate(&[pair(), duplicate]).is_err());
        for panes in [vec![], vec![0, 0], vec![8, 1], vec![0, 1, 2]] {
            assert!(Layout { panes, ..pair() }.validate().is_err());
        }
        assert!(Layout {
            active: 2,
            ..pair()
        }
        .validate()
        .is_err());
        for path in [
            "relative",
            r"\\.\PhysicalDrive0",
            r"C:\file:stream",
            "C:\\a\nb",
        ] {
            assert!(!valid_location(Path::new(path)));
        }
    }
    #[test]
    fn disconnected_pane_preserves_location_and_recovers_on_refresh() {
        let root = Sandbox::new();
        let missing = root.0.join("unavailable");
        let saved = Layout {
            tabs: vec![root.0.clone(), missing.clone(), HOME.into()],
            panes: vec![0, 1],
            ..pair()
        };
        let ctx = egui::Context::default();
        let mut app = App::start(&ctx, vec![HOME.into()], true);
        saved.reopen(&mut app, &ctx).unwrap();
        let settle = |a: &mut App| {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
            while a.tabs.iter().any(|t| t.pending.is_some()) {
                assert!(std::time::Instant::now() < deadline, "listing timed out");
                a.process(&ctx);
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
        };
        settle(&mut app);
        assert!(app.tabs[1].unavailable);
        assert!(!app.tabs[0].unavailable);
        assert_eq!(Layout::capture(&app, &saved.name), saved);
        assert!(!missing.exists());
        fs::create_dir(&missing).unwrap();
        fs::write(missing.join("available.txt"), b"restored").unwrap();
        app.go(1, missing, Nav::Refresh, &ctx);
        settle(&mut app);
        assert!(!app.tabs[1].unavailable);
        assert_eq!(app.tabs[1].rows.len(), 1);
        assert_eq!(Layout::capture(&app, &saved.name), saved);
    }
    #[test]
    fn demo_library_stays_in_memory_and_escape_closes_modal() {
        let ctx = egui::Context::default();
        let mut app = App::start(&ctx, vec![HOME.into()], true);
        app.workspaces.layouts.push(pair());
        app.open_workspaces();
        assert_eq!(app.workspaces.layouts, vec![pair()]);
        let _ = ctx.run(Default::default(), |ctx| app.workspaces_ui(ctx));
        let input = egui::RawInput {
            events: vec![egui::Event::Key {
                key: egui::Key::Escape,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Default::default(),
            }],
            ..Default::default()
        };
        let _ = ctx.run(input, |ctx| app.workspaces_ui(ctx));
        assert!(!app.workspaces.open);
    }
}
