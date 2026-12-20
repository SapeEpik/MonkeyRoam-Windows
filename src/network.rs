// SPDX-License-Identifier: MPL-2.0
//! User-saved SMB references. Validation and persistence are deliberately
//! offline. Credentials stay in the Windows connection dialog.
#[path = "connect.rs"]
mod connect;
use super::{bytes, state, App, Nav};
use connect::{Connect, Next};
use eframe::egui::{self, Context, RichText};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

const MAX_LOCATIONS: usize = 64;
const MAX_FILE: u64 = 1024 * 1024;
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Location {
    name: String,
    path: PathBuf,
}

fn invalid(message: &str) -> io::Error {
    io::Error::other(message)
}

fn plain_text(s: &str) -> bool {
    !s.is_empty()
        && s.trim() == s
        && !s.ends_with('.')
        && !s
            .chars()
            .any(|c| c.is_control() || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))
        && !s.contains(['@', ':', '?', '*', '"', '<', '>', '|', '/', '=', ';'])
        && !s.to_ascii_lowercase().contains("%40")
}

fn safe_component(s: &str) -> bool {
    plain_text(s) && browsable_component(s)
}

fn browsable_component(s: &str) -> bool {
    if s.is_empty()
        || s.ends_with(['.', ' '])
        || s.encode_utf16().count() > 255
        || s.contains([':', '?', '*', '"', '<', '>', '|', '/'])
        || s.chars()
            .any(|c| c.is_control() || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))
    {
        return false;
    }
    if s.split([';', '&']).any(|part| {
        part.split_once('=').is_some_and(|(key, _)| {
            matches!(
                key.trim().to_ascii_lowercase().as_str(),
                "username"
                    | "user"
                    | "password"
                    | "passwd"
                    | "pwd"
                    | "token"
                    | "access_token"
                    | "apikey"
                    | "api_key"
                    | "secret"
            )
        })
    }) {
        return false;
    }
    let name = s
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_ascii_uppercase();
    !matches!(
        name.as_str(),
        "CON" | "AUX" | "PRN" | "NUL" | "CONIN$" | "CONOUT$"
    ) && !["COM", "LPT"].iter().any(|prefix| {
        name.strip_prefix(prefix).is_some_and(|suffix| {
            matches!(
                suffix,
                "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
            )
        })
    })
}

pub(super) fn valid_unc(path: &Path) -> bool {
    validate_unc(path, safe_component)
}

// An existing share can contain ordinary filenames such as "Q1; Q2" or
// "Marketing @ Paris". Host and share restrictions stay identical.
pub(super) fn valid_browse_unc(path: &Path) -> bool {
    validate_unc(path, browsable_component)
}

fn validate_unc(path: &Path, component: fn(&str) -> bool) -> bool {
    let Some(input) = path.to_str() else {
        return false;
    };
    if input.encode_utf16().count() > 32766 {
        return false;
    }
    let Some(tail) = input.strip_prefix(r"\\") else {
        return false;
    };
    let mut parts = tail.strip_suffix('\\').unwrap_or(tail).split('\\');
    let (Some(host), Some(share)) = (parts.next(), parts.next()) else {
        return false;
    };
    if host.encode_utf16().count() > 253
        || !host.split('.').all(|segment| {
            !segment.is_empty()
                && segment.encode_utf16().count() <= 63
                && !segment.starts_with('-')
                && !segment.ends_with('-')
                && segment
                    .chars()
                    .all(|c| c.is_alphanumeric() || matches!(c, '-' | '_'))
        })
    {
        return false;
    }
    safe_component(share)
        && share.encode_utf16().count() <= 80
        && !share.contains(['+', ',', '[', ']'])
        && !["IPC$", "pipe", "DavWWWRoot"]
            .iter()
            .any(|name| share.eq_ignore_ascii_case(name))
        && parts.all(component)
}

fn validate(entries: &[Location]) -> io::Result<()> {
    if entries.len() > MAX_LOCATIONS {
        return Err(invalid("Save up to 64 locations."));
    }
    let (mut names, mut paths) = (HashSet::new(), HashSet::new());
    for entry in entries {
        if !plain_text(&entry.name) || entry.name.contains('\\') || entry.name.chars().count() > 64
        {
            return Err(invalid("Use a short name (1–64 characters) without credentials, separators or control characters."));
        }
        if !valid_unc(&entry.path) {
            return Err(invalid(
                r"Enter \\server\share or a subfolder. Do not include credentials or a URL.",
            ));
        }
        if !names.insert(entry.name.to_uppercase()) {
            return Err(invalid("That location name already exists."));
        }
        if !paths.insert(
            entry
                .path
                .to_string_lossy()
                .trim_end_matches('\\')
                .to_uppercase(),
        ) {
            return Err(invalid("That folder is already saved."));
        }
    }
    Ok(())
}

fn read_local(file: &Path) -> io::Result<Option<Vec<u8>>> {
    if !file.is_absolute() {
        return Err(invalid("Local application storage is unavailable."));
    }
    let f = match fs::File::open(file) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        other => other?,
    };
    let mut raw = vec![];
    f.take(MAX_FILE + 1).read_to_end(&mut raw)?;
    if raw.len() as u64 > MAX_FILE {
        return Err(invalid("The locations file exceeds 1 MiB."));
    }
    Ok(Some(raw))
}

#[derive(Default)]
pub(super) struct Network {
    pub(super) open: bool,
    connection: Connect,
    pub(crate) remote: crate::remote::Remote,
    file: Option<PathBuf>,
    original: Option<Vec<u8>>,
    items: Vec<Location>,
    editing: Option<usize>,
    name: String,
    path: String,
    error: String,
    blocked: bool,
}
impl Network {
    pub(super) fn new(demo: bool) -> Self {
        let mut net = Self {
            remote: crate::remote::Remote::new(demo),
            file: (!demo).then(|| state().with_file_name("network.json")),
            ..Default::default()
        };
        net.reload();
        #[cfg(feature = "capture")]
        if demo && std::env::args().any(|s| s == "--network") {
            net.items = [
                ("Studio", r"\\atlas.invalid\Design"),
                ("Project archive", r"\\vault.invalid\Projects"),
                ("Photography", r"\\atlas.invalid\Media\Photos"),
            ]
            .into_iter()
            .map(|(name, path)| Location {
                name: name.into(),
                path: path.into(),
            })
            .collect();
        }
        net
    }
    pub(super) fn locations(&self) -> impl Iterator<Item = (&str, &Path)> {
        self.items
            .iter()
            .map(|l| (l.name.as_str(), l.path.as_path()))
    }
    fn reset(&mut self) {
        self.name.clear();
        self.path.clear();
        self.editing = None;
        if !self.blocked {
            self.error.clear();
        }
    }
    fn reload(&mut self) {
        self.blocked = false;
        self.reset();
        let Some(path) = &self.file else {
            return;
        };
        let read = read_local(path).and_then(|raw| {
            let items = match &raw {
                None => vec![],
                Some(b) => serde_json::from_slice::<Vec<Location>>(b)
                    .map_err(|_| invalid("Invalid locations file."))?,
            };
            validate(&items)?;
            Ok((raw, items))
        });
        match read {
            Ok((raw, items)) => {
                self.original = raw;
                self.items = items;
            }
            Err(e) => {
                self.blocked = true;
                self.items.clear();
                self.original = None;
                self.error = format!("Locations disabled. {e}");
            }
        }
    }
    fn save(&mut self, items: Vec<Location>) -> io::Result<()> {
        if self.blocked {
            return Err(invalid("Repair the locations file and reopen this window."));
        }
        validate(&items)?;
        if let Some(path) = &self.file {
            let raw = serde_json::to_vec_pretty(&items)?;
            if raw.len() as u64 > MAX_FILE {
                return Err(invalid("The locations file would exceed 1 MiB."));
            }
            fs::create_dir_all(
                path.parent()
                    .ok_or_else(|| invalid("Invalid locations path."))?,
            )?;
            let lock = fs::OpenOptions::new()
                .create(true)
                .truncate(false)
                .write(true)
                .open(path.with_extension("lock"))?;
            lock.try_lock()
                .map_err(|_| invalid("Locations are being saved by another window. Try again."))?;
            if read_local(path)? != self.original {
                return Err(invalid(
                    "Locations changed in another window. Close and reopen to reload.",
                ));
            }
            static NEXT: AtomicU64 = AtomicU64::new(0);
            let tmp = path.with_extension(format!(
                "{}-{}.tmp",
                std::process::id(),
                NEXT.fetch_add(1, Relaxed)
            ));
            let mut output = fs::File::create_new(&tmp)?;
            let result = output.write_all(&raw).and_then(|_| output.sync_all());
            drop(output);
            if let Err(e) = result.and_then(|_| fs::rename(&tmp, path)) {
                let _ = fs::remove_file(tmp);
                return Err(e);
            }
            self.original = Some(raw);
        }
        self.items = items;
        self.reset();
        Ok(())
    }
    fn submit(&mut self) -> io::Result<()> {
        let mut items = self.items.clone();
        let mut item = Location {
            name: self.name.trim().to_owned(),
            path: self.path.clone().into(),
        };
        validate(std::slice::from_ref(&item))?;
        item.path = self.path.trim_end_matches('\\').into();
        if let Some(i) = self.editing {
            items[i] = item;
        } else {
            items.push(item);
        }
        self.save(items)
    }
    fn forget(&mut self, i: usize) -> io::Result<()> {
        let mut items = self.items.clone();
        items.remove(i);
        self.save(items)
    }
}

impl App {
    pub(super) fn open_network(&mut self) {
        if self.network.open {
            return;
        }
        self.network.reload();
        self.network.open = true;
        if self.network.items.is_empty() && !self.network.blocked {
            self.open_add_network();
        }
    }
    pub(super) fn open_add_network(&mut self) {
        if !self.network.open {
            self.network.reload();
        }
        self.network.reset();
        self.network.open = true;
        self.network.remote.reset();
        self.network.connection.show_new();
        #[cfg(feature = "capture")]
        if self.demo && std::env::args().any(|a| a == "--sftp") {
            self.network.connection.protocol = crate::remote::Protocol::Sftp;
        }
    }
    fn connection_ui(&mut self, ctx: &Context) {
        let net = &mut self.network;
        let mut connection = std::mem::take(&mut net.connection);
        if let Some(result) = connection.poll() {
            match result {
                Ok(()) => {
                    // The Windows map dialog can select a different path.
                    // Never guess or bookmark its selection.
                    let path = (!connection.native_dialog).then(|| PathBuf::from(&net.path));
                    let saved = if path.is_some() && !net.name.trim().is_empty() {
                        net.submit()
                    } else {
                        Ok(())
                    };
                    net.reset();
                    net.open = false;
                    if let Some(path) = path {
                        self.go(self.panes[self.active], path, Nav::Open, ctx);
                    }
                    self.notice = match saved {
                        Ok(()) => "Windows connected the network location.".into(),
                        Err(e) => format!("Connected, but the shortcut was not saved. {e}"),
                    };
                    super::send(self.tx.clone(), ctx.clone(), || {
                        super::Msg::Drives(super::shell::drives())
                    });
                    return;
                }
                Err(e) => net.error = e,
            }
        }
        let action = connection.render(ctx, net, &self.drives, self.graphite);
        net.connection = connection;
        match action {
            Some(Next::Manage) | Some(Next::Close) => {
                net.reset();
                net.remote.reset();
                net.connection = Connect::default();
                net.open = matches!(action, Some(Next::Manage));
            }
            Some(Next::Save) => {
                if net.name.trim().is_empty() {
                    net.name = net
                        .path
                        .trim_end_matches('\\')
                        .rsplit('\\')
                        .next()
                        .unwrap_or_default()
                        .chars()
                        .take(64)
                        .collect();
                }
                match net.submit() {
                    Ok(()) => net.connection = Connect::default(),
                    Err(e) => net.error = e.to_string(),
                }
            }
            Some(Next::Connect(dialog)) => {
                net.error.clear();
                if !dialog && !net.name.trim().is_empty() {
                    let item = Location {
                        name: net.name.trim().to_owned(),
                        path: net.path.clone().into(),
                    };
                    if let Err(e) = validate(&[item]) {
                        net.error = e.to_string();
                        return;
                    }
                }
                if let Err(e) = net.connection.launch(&net.path, dialog, ctx, self.demo) {
                    net.error = e;
                }
            }
            None => {}
        }
    }
    pub(super) fn network_ui(&mut self, ctx: &Context) {
        let net = &mut self.network;
        if !net.open {
            return;
        }
        if net.connection.visible {
            if net.remote.picking(
                ctx,
                &self.tabs[self.panes[self.active]].at,
                &self.favorites.pins,
                &self.drives,
            ) {
                return;
            }
            self.connection_ui(ctx);
            return;
        }
        let mut add = false;
        let current = &self.tabs[self.panes[self.active]].at;
        let (mut close, mut save, mut edit, mut remove, mut open, mut refresh) =
            (false, false, None, None, None, None);
        let response=egui::Modal::new(egui::Id::new("network-locations")).show(ctx,|ui|{
        ui.set_width((ctx.screen_rect().width()-60.).clamp(400.,710.));
        ui.horizontal(|ui|{
            ui.heading("Network locations");
            ui.weak(format!("{} saved",net.items.len()));
            add=ui.button("＋ Add network location").clicked();
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center),|ui|{close=ui.button("Close").clicked();});
        });
        ui.label("Use trusted SMB shares. Windows handles sign-in. The app checks saved locations in the background.");
        ui.add_enabled_ui(!net.blocked,|ui|{
            ui.horizontal(|ui|{
                ui.add(egui::TextEdit::singleline(&mut net.name).hint_text("Location name").desired_width(170.).char_limit(64));
                ui.add(egui::TextEdit::singleline(&mut net.path).hint_text(r"\\server\share\folder").desired_width(f32::INFINITY));
            });
            ui.horizontal_wrapped(|ui|{
                save=ui.button(if net.editing.is_some(){"Save changes"}else{"Add location"}).clicked();
                if ui.add_enabled(valid_unc(current),egui::Button::new("Use current folder")).clicked(){
                    net.path=current.display().to_string();
                    if net.name.is_empty(){
                        net.name=net.path.trim_end_matches('\\').rsplit('\\').next().unwrap_or_default().chars().take(64).collect();
                    }
                }
                if ui.button(if net.editing.is_some(){"Cancel edit"}else{"Clear"}).clicked(){net.reset();}
                ui.weak("Forget removes only the saved shortcut.");
            });
        });
        if !net.error.is_empty(){
            ui.add(egui::Label::new(RichText::new(&net.error).color(ui.visuals().error_fg_color)).truncate()).on_hover_text(&net.error);
        }
        ui.separator();
        if net.items.is_empty()&&!net.blocked{
            ui.weak("Add a name and a UNC path. Never paste passwords or access tokens.");
        }
        egui::ScrollArea::vertical().max_height((ctx.screen_rect().height()-248.).clamp(100.,390.)).show(ui,|ui|{
            for (i,item) in net.items.iter().enumerate(){
                let probe=self.probes.state(&item.path);
                ui.horizontal(|ui|{
                    ui.add_sized([185.,20.],egui::Label::new(RichText::new(&item.name).strong()).truncate()).on_hover_text(&item.name);
                    ui.label(probe.label());
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center),|ui|{
                        if ui.button("Forget").clicked(){remove=Some(i);}
                        if ui.button("Edit").clicked(){edit=Some(i);}
                        if ui.add_enabled(probe.retryable(),egui::Button::new("Refresh")).clicked(){refresh=Some(item.path.clone());}
                        if ui.button("Open").clicked(){open=Some(item.path.clone());}
                    });
                });
                let path=item.path.display().to_string();
                let capacity=probe.capacity().map(|(free,total)|format!("{} free of {}    ·    ",bytes(free),bytes(total))).unwrap_or_default();
                ui.add(egui::Label::new(RichText::new(format!("{capacity}{path}")).weak()).truncate()).on_hover_text(path);
                ui.separator();
            }
        });
    });
        if close || response.should_close() || open.is_some() {
            net.open = false;
            net.reset();
            if let Some(folder) = open {
                self.go(self.panes[self.active], folder, Nav::Open, ctx);
            }
            return;
        }
        if add {
            self.open_add_network();
            return;
        }
        if let Some(path) = refresh {
            self.probes.retry(&path);
            ctx.request_repaint();
        }
        if let Some(i) = edit {
            net.editing = Some(i);
            net.name.clone_from(&net.items[i].name);
            net.path = net.items[i].path.display().to_string();
            net.error.clear();
        }
        let change = if save {
            net.submit()
        } else if let Some(i) = remove {
            net.forget(i)
        } else {
            return;
        };
        if let Err(e) = change {
            net.error = e.to_string();
        }
        ctx.request_repaint();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    struct Fixture(PathBuf);
    impl Fixture {
        fn new() -> Self {
            static NEXT: AtomicU64 = AtomicU64::new(0);
            let id = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let dir = std::env::temp_dir().join(format!(
                "Orbit-SMB-{}-{id}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Relaxed)
            ));
            fs::create_dir(&dir).unwrap();
            Self(dir)
        }
        fn prefs(&self) -> Network {
            let mut n = Network {
                file: Some(self.0.join("network.json")),
                ..Default::default()
            };
            n.reload();
            n
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            fs::remove_dir_all(&self.0).unwrap();
        }
    }
    fn location(name: &str, path: &str) -> Location {
        Location {
            name: name.into(),
            path: path.into(),
        }
    }
    #[test]
    fn existing_subfolders_may_contain_punctuation_without_relaxing_host_rules() {
        for path in [
            r"\\localhost\C$\Notes @ work",
            r"\\server\Team\Q1; Q2",
            r"\\server\Team\Project=2027",
            r"\\server\Team\%40%",
        ] {
            assert!(valid_browse_unc(Path::new(path)), "{path}");
            assert!(!valid_unc(Path::new(path)), "{path}");
        }
        for path in [
            r"\\account@host\Docs\plain",
            r"\\host\Docs\..\other",
            r"\\host\Docs\password=example",
            r"\\host\Docs\user=test;pwd=example",
            r"\\host\Docs\file:stream",
            r"\\host\Docs\NUL.txt",
            r"\\host\Docs\..",
            r"\\?\UNC\host\Docs",
            r"\\host@SSL\DavWWWRoot",
        ] {
            assert!(!valid_browse_unc(Path::new(path)), "{path}");
        }
    }
    #[test]
    fn unc_accepts_windows_shares_and_separates_folder_rules() {
        for path in [
            r"\\localhost\C$\folder",
            r"\\atlas-1.example.invalid\Studio Projects\",
            r"\\192.0.2.1\Movies$\Family + Friends [2024]",
            r"\\sérver\照片\Zürich, 東京",
            r"\\NAS_2\My Share",
            r"\\fe80--1.ipv6-literal.net\Share",
        ] {
            assert!(valid_unc(Path::new(path)), "{path}");
        }
    }
    #[test]
    fn unc_rejects_malformed_names_device_names_credentials_and_protocols() {
        for path in [
            r"C:\Folder",
            r"\\",
            r"\\host",
            r"\\host\",
            r"\\host\\empty",
            r"\\host\share\..",
            r"\\host\share\.",
            r"\\host\share\\child",
            r"\\host\share/A",
            r"\\host\share\NUL.txt",
            r"\\host\share\file:stream",
            r"\\host\share\trailing.",
            r"\\host\share\trailing ",
            r"\\?\UNC\host\share",
            r"\\.\pipe\name",
            r"\\h\ipc$",
            r"\\host\secret?password=example",
            r"\\name@h\share",
            r"\\user:pass@host\share",
            r"\\host@SSL\DavWWWRoot",
            r"\\host\DavWWWRoot",
            r"\\host\share\password=value",
            r"\\host\share\user%40domain",
            r"\\host\bad+share",
            r"\\host\share\*.pdf",
            r"smb://host/share",
            r"\\host:445\share",
            "\\\\host\\bad\npath",
        ] {
            assert!(!valid_unc(Path::new(path)), "{path}");
        }
        assert!(!valid_unc(Path::new(&format!(
            r"\\host\{}",
            "s".repeat(81)
        ))));
    }
    #[test]
    fn duplicates_and_invalid_names_rejected_without_writing() {
        let world = Fixture::new();
        let mut n = world.prefs();
        let item = location("Design", r"\\atlas.invalid\Design");
        for (name, p) in [
            ("design", r"\\b.invalid\Other"),
            ("Artwork", r"\\ATLAS.invalid\design\"),
            (" ", r"\\b.invalid\Other"),
            ("acct@test", r"\\b.invalid\Other"),
            ("pw=something", r"\\b.invalid\Other"),
            ("bad\nname", r"\\b.invalid\Other"),
        ] {
            assert!(n.save(vec![item.clone(), location(name, p)]).is_err());
        }
        assert!(n.locations().next().is_none());
        assert!(!n.file.unwrap().exists());
    }
    #[test]
    fn saving_editing_and_forgetting_are_offline() {
        let world = Fixture::new();
        let mut n = world.prefs();
        n.name = "Photos".into();
        n.path = r"\\atlas.invalid\写真\".into();
        n.submit().unwrap();
        let mut again = world.prefs();
        assert_eq!(
            again.locations().next(),
            Some(("Photos", Path::new(r"\\atlas.invalid\写真")))
        );
        again.editing = Some(0);
        again.name = "Studio".into();
        again.path = r"\\atlas.invalid\Studio".into();
        again.submit().unwrap();
        assert_eq!(
            world.prefs().items,
            vec![location("Studio", r"\\atlas.invalid\Studio")]
        );
        again.forget(0).unwrap();
        assert_eq!(world.prefs().locations().count(), 0);
    }
    #[test]
    fn stale_windows_and_corrupt_or_unexpected_preferences_cannot_overwrite() {
        let world = Fixture::new();
        let mut n = world.prefs();
        let mut stale = world.prefs();
        n.save(vec![location("Studio", r"\\atlas.invalid\Studio")])
            .unwrap();
        assert!(stale.save(vec![]).is_err());
        assert_eq!(world.prefs().items, n.items);
        let path = n.file.unwrap();
        for data in [
            "broken",
            r#"[{"name":"Lab","path":"\\\\host\\lab","password":"example"}]"#,
            r#"[{"name":"Lab","path":"\\\\name@host\\lab"}]"#,
        ] {
            fs::write(&path, data).unwrap();
            let mut bad = world.prefs();
            assert!(bad.blocked && bad.items.is_empty());
            assert!(bad.save(vec![]).is_err());
            assert_eq!(fs::read_to_string(&path).unwrap(), data);
            assert!(!bad.error.contains("example"));
        }
    }
    #[test]
    fn shortcut_opens_locations_through_main_action_router() {
        let ctx = Context::default();
        crate::view::theme(&ctx);
        let mut app = App::start(&ctx, vec![crate::HOME.into()], true);
        let modifiers = egui::Modifiers {
            ctrl: true,
            shift: true,
            ..Default::default()
        };
        let input = egui::RawInput {
            modifiers,
            events: vec![egui::Event::Key {
                key: egui::Key::M,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers,
            }],
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(850., 530.),
            )),
            ..Default::default()
        };
        let _ = ctx.run(input, |ctx| app.draw(ctx));
        assert!(app.network.open);
        assert!(ctx
            .memory(|m| m.area_rect(egui::Id::new("network-locations")))
            .is_some());
    }

    #[test]
    fn network_modal_fits_small_windows_and_drops_unsaved_edits_on_escape() {
        let ctx = Context::default();
        let mut app = App::start(&ctx, vec![crate::HOME.into()], true);
        app.network.items = (0..12)
            .map(|i| {
                location(
                    &format!("Folder {i}"),
                    &format!(r"\\atlas.invalid\Library\{i}"),
                )
            })
            .collect();
        app.open_network();
        app.network.name = "Draft".into();
        app.network.path = r"\\b.invalid\Share".into();
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(850., 530.));
        let mut input = egui::RawInput {
            screen_rect: Some(screen),
            ..Default::default()
        };
        for _ in 0..3 {
            let _ = ctx.run(input.clone(), |ctx| app.network_ui(ctx));
        }
        let rect = ctx
            .memory(|m| m.area_rect(egui::Id::new("network-locations")))
            .unwrap();
        assert!(screen.contains_rect(rect), "{rect:?}");
        input.events.push(egui::Event::Key {
            key: egui::Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Default::default(),
        });
        let _ = ctx.run(input, |ctx| app.network_ui(ctx));
        assert!(!app.network.open && app.network.path.is_empty() && app.network.name.is_empty());
        assert_eq!(app.network.locations().count(), 12);
    }
}
