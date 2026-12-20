// SPDX-License-Identifier: MPL-2.0
#![cfg_attr(not(test), windows_subsystem = "windows")]
mod access;
mod archive;
mod batch;
mod bin_shell;
mod browse;
#[cfg(test)]
mod clipboard_tests;
mod cloud;
mod commands;
mod compare;
mod deployment;
mod desktop;
mod details;
mod disks;
mod document;
mod drive_menu;
mod favorites;
mod folder_views;
mod index;
mod jobs;
mod journal;
mod live;
mod media;
mod metadata;
mod music;
mod network;
mod pdf;
mod personalization;
mod picker;
mod player;
mod preview;
mod probes;
mod recycle_bin;
mod remote;
mod share_actions;
mod share_plan;
mod shares;
mod templates;
mod thumbs;
mod trust;
mod typeahead;
mod wallpaper;
#[cfg(test)]
use preview::preview;
use preview::Preview;
mod properties;
#[cfg(test)]
mod scaling_tests;
mod search;
mod shelf;
mod transfer;
#[cfg(test)]
mod transfer_tests;
mod windows_drag;
#[cfg(test)]
mod windows_tests;
mod workspaces;
use jobs::Job;
use std::{sync::Arc, time::Instant};
use transfer::{Control, Mode, Policy, Report};
mod frost;
mod model;
mod shell;
mod signing;
#[cfg(test)]
mod tests;
mod updater;
mod view;
use eframe::egui::{self, Context, Event, Key};
use model::*;
use std::{
    fs,
    path::{Path, PathBuf},
    sync::mpsc::{self, Receiver, Sender},
    thread,
};

enum Msg {
    DiskResult(Result<String, String>),
    Shell(Result<(), String>),
    Snapshot(u64, std::io::Result<Option<Vec<FileRow>>>),
    Listed(u64, PathBuf, Nav, Result<Vec<FileRow>, String>),
    Clouds(Vec<cloud::Root>),
    Drives(Vec<shell::Drive>),
    Viewed(u64, Result<Preview, String>, preview::Info),
    Finished(u64, Report),
    Reversed(u64, Result<String, String>),
    Done(Result<(), String>, Vec<PathBuf>),
}
#[derive(Clone)]
enum Action {
    Mount(Option<PathBuf>),
    Unmount(PathBuf),
    OpenBin,
    CloudAvailability(bool),
    EditAddress,
    FocusMode,
    FindFromHome(String),
    CommandsFromHome(String),
    Personalize,
    ToggleSidebar,
    CreateZip,
    Indexed,
    PermanentDelete,
    Open(PathBuf),
    Folder,
    Rename,
    Recycle,
    Copy,
    Cut,
    Operations,
    Pause(u64),
    Cancel(u64),
    Retry(u64),
    Undo(u64),
    Recover(u64),
    Paste,
    Drop(Vec<PathBuf>),
    IntoFolder(Vec<PathBuf>, PathBuf, Option<Mode>),
    Split,
    Preview,
    QuickLook,
    New,
    Close(usize),
    Tab(usize),
    Back,
    Forward,
    Up,
    Refresh,
    Help,
    Commands,
    Favorites,
    Workspaces,
    Search,
    Context(egui::Pos2),
    Background(egui::Pos2),
    Here(properties::FolderOp),
    Document(templates::Template),
    Properties,
    CopyPath,
    Reveal,
    OpenTab,
    OpenSplit,
    PinFolder,
    SearchFolder,
    FavoriteMenu(PathBuf, egui::Pos2),
    DriveMenu(PathBuf, egui::Pos2),
    DriveTab(PathBuf),
    ResetDrives,
    Network,
    AddNetwork,
    RetryListing,
    StopListing,
    DismissRetry,
    Shelf,
    Stage,
    Compare,
    LinkPanes,
    Batch,
}
enum Change {
    Cloud(Vec<PathBuf>, bool),
    CheckingDelete(Receiver<Result<metadata::permanent::Plan, String>>),
    Permanent(metadata::permanent::Plan),
    Create(PathBuf),
    Document(PathBuf, templates::Template, String),
    Rename(PathBuf),
    Recycle(Vec<PathBuf>),
    Undo(u64),
    Dismiss(u64),
    Transfer(Vec<PathBuf>, PathBuf, Mode, Policy),
}
impl Change {
    fn execute(self, name: &str) -> Result<(), String> {
        match self {
            Self::CheckingDelete(_) => Err("Wait for the selection check.".into()),
            Self::Permanent(plan) => plan.execute(),
            Self::Document(parent, template, dest) => template.create(&parent, name, &dest),
            Self::Create(parent) => {
                fs::create_dir(target(&parent, name)?).map_err(|e| e.to_string())
            }
            Self::Rename(from) => {
                let dest = target(from.parent().ok_or("Missing parent")?, name)?;
                // MoveFileW never replaces a destination created after validation.
                use std::os::windows::ffi::OsStrExt;
                use windows::{core::PCWSTR, Win32::Storage::FileSystem::MoveFileW};
                let wide = |p: &Path| p.as_os_str().encode_wide().chain([0]).collect::<Vec<_>>();
                let (a, b) = (wide(&from), wide(&dest));
                unsafe { MoveFileW(PCWSTR(a.as_ptr()), PCWSTR(b.as_ptr())) }
                    .map_err(|e| e.to_string())
            }
            Self::Recycle(files) => shell::recycle(&files),
            Self::Cloud(files, keep) => cloud::set_availability(&files, keep),
            Self::Undo(_) | Self::Dismiss(_) | Self::Transfer(..) => {
                Err("Transfers must be queued.".into())
            }
        }
    }
}
struct Dialog {
    title: String,
    detail: String,
    edit: Option<String>,
    op: Option<Change>,
    first: bool,
}
struct App {
    archive: archive::Panel,
    finder: index::Finder,
    disks: disks::Panel,
    drive_letters: u32,
    drive_menu: drive_menu::DriveMenu,
    drive_tree: view::drive_tree::Tree,
    extra_window: bool,
    network: network::Network,
    probes: probes::Probes,
    listings: browse::Listings,
    network_scan: Instant,
    shelf: shelf::Shelf,
    compare: compare::Compare,
    batch: batch::Batch,
    tabs: Vec<Tab>,
    panes: Vec<usize>,
    active: usize,
    serial: u64,
    scanned: Instant,
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
    favorites: favorites::Favorites,
    workspaces: workspaces::Workspaces,
    search: search::Search,
    commands: commands::Palette,
    context: Option<properties::Menu>,
    details: Option<properties::Details>,
    clouds: Vec<cloud::Root>,
    cloud_tree: view::drive_tree::Tree,
    drives: Vec<shell::Drive>,
    dialog: Option<Dialog>,
    jobs: Vec<Job>,
    task_progress: shell::TaskProgress,
    store: Option<journal::Store>,
    workers: u64,
    personal: personalization::Settings,
    wallpaper: wallpaper::Wallpaper,
    release_route: String,
    appearance: Option<personalization::Editor>,
    folder_views: folder_views::FolderViews,
    settings_dirty: bool,
    system_contrast: bool,
    frost: frost::Frost,
    contrast_checked: Option<Instant>,
    graphite: bool,
    recovering: Option<u64>,
    job_id: u64,
    operations: bool,
    cut: Option<(u32, Vec<PathBuf>)>,
    busy: bool,
    notice: String,
    preview: bool,
    preview_home: bool,
    viewed: Option<(PathBuf, u64)>,
    stamp: u64,
    look: preview::Look,
    text: String,
    drag: Option<(usize, Vec<PathBuf>)>,
    bridge: windows_drag::Bridge,
    bin: recycle_bin::Bin,
    pc_collapsed: bool,
    focus_mode: bool,
    focus: Option<Key>,
    demo: bool,
    frames: usize,
}
fn send(tx: Sender<Msg>, ctx: Context, f: impl FnOnce() -> Msg + Send + 'static) {
    thread::spawn(move || {
        let _ = tx.send(f());
        ctx.request_repaint();
    });
}
impl App {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let ctx = &cc.egui_ctx;
        view::theme(ctx);
        let demo = cfg!(feature = "capture") && std::env::args().any(|a| a == "--capture");

        let entry = std::env::args_os().skip(1).collect::<Vec<_>>();
        let extra = entry.len() == 2
            && ((entry[0] == "--open" && drive_menu::location(Path::new(&entry[1])))
                || (entry[0] == "--favorite" && drive_menu::folder_location(Path::new(&entry[1]))));
        let paths = if extra {
            vec![PathBuf::from(&entry[1])]
        } else if demo || !journal::restore_tabs_on_startup() {
            vec![HOME.into()]
        } else {
            restore(&fs::read_to_string(state()).unwrap_or_default())
        };
        let mut app = Self::start(ctx, paths, demo);
        app.extra_window = extra;
        if !demo {
            app.open_history(state().with_file_name("history-v3"));
            if !extra {
                match entry.first().and_then(|s| s.to_str()) {
                    Some("--index-search") => app.finder.show(false),
                    Some("--index-locations") => {
                        app.finder.show(false);
                        app.finder.manage();
                    }
                    _ => {
                        app.finder.resume();
                        if entry.is_empty() || entry[0] == "--after-update" {
                            app.show_version_notes();
                        }
                    }
                }
            }
        }
        if demo && std::env::args().any(|a| a == "--bin") {
            app.bin.show(ctx, true);
        }
        if demo && std::env::args().any(|a| a == "--graphite") {
            app.graphite = true;
        }
        if demo {
            app.personal.scene = if std::env::args().any(|a| a == "--ember") {
                1
            } else if std::env::args().any(|a| a == "--aurora") {
                2
            } else {
                0
            };
        }
        view::apply_palette(ctx, app.graphite);
        #[cfg(feature = "capture")]
        if demo && std::env::args().any(|a| a == "--personalize") {
            app.open_personalization();
            if std::env::args().any(|a| a == "--about") {
                app.about_page();
            } else if std::env::args().any(|a| a == "--shortcuts") {
                app.shortcuts_page();
            }
        } else if demo && std::env::args().any(|a| a == "--favorite-menu") {
            if let Some(pin) = app.favorites.pins.get(1) {
                app.show_favorite_menu(pin.path.clone(), egui::pos2(139., 164.));
            }
        } else if demo && std::env::args().any(|a| a == "--zip") {
            app.archive.sample();
        } else if demo && std::env::args().any(|a| a == "--locations") {
            app.finder.sample_locations();
        } else if demo && std::env::args().any(|a| a == "--indexed") {
            app.finder.sample();
        }
        #[cfg(feature = "capture")]
        if demo && std::env::args().any(|a| a == "--tree") {
            app.drive_tree.toggle(Path::new(r"D:\"), ctx, true);
            app.tabs.push(Tab::new(PathBuf::from(r"D:\")));
            app.tabs.push(Tab::new(PathBuf::from(r"D:\Documents")));
        }
        #[cfg(feature = "capture")]
        if demo && std::env::args().any(|a| a == "--drive-properties") {
            app.drive_properties(PathBuf::from(r"C:\"));
        }
        #[cfg(feature = "capture")]
        if demo && std::env::args().any(|a| a == "--network") {
            app.probes.sample();
            if std::env::args().any(|a| a == "--drive-menu") {
                app.show_drive_menu(PathBuf::from("C:\\"), egui::pos2(148., 318.));
            }
        }
        #[cfg(feature = "capture")]
        if demo && std::env::args().any(|a| a == "--home-cloud") {
            app.clouds = vec![
                cloud::Root {
                    name: "OneDrive".into(),
                    path: r"C:\Studio\OneDrive".into(),
                },
                cloud::Root {
                    name: "Proton Drive".into(),
                    path: r"D:\Proton Drive".into(),
                },
            ];
        }
        #[cfg(feature = "capture")]
        if demo && std::env::args().any(|a| a == "--folder" || a == "--cloud") {
            let at = if std::env::args().any(|a| a == "--cloud") {
                PathBuf::from(r"C:\Studio\OneDrive")
            } else {
                PathBuf::from(r"C:\Studio\Music")
            };
            let rows = [
                ("Playlists", "Folder", 108003218),
                ("Studio sessions", "Folder", 0),
                ("Evening light.mp4", "MP4", 4404019),
                ("Ocean mix.flac", "FLAC", 28604019),
                ("Session notes.txt", "TXT", 1542),
                ("Tracklist.csv", "CSV", 8231),
            ]
            .into_iter()
            .map(|(name, kind, len)| FileRow {
                availability: crate::cloud::State::Local,
                path: at.join(name),
                name: name.into(),
                lower: name.to_lowercase(),
                dir: kind == "Folder",
                len,
                modified: 0,
                date: match name {
                    "Playlists" => "2022-11-21  09:14",
                    "Studio sessions" => "2026-06-15  12:10",
                    _ => "2026-12-18  19:45",
                }
                .into(),
                kind: kind.into(),
            })
            .collect();
            app.tabs[0].arrive(at.clone(), Nav::Initial, rows);
            if std::env::args().any(|a| a == "--cloud") {
                app.clouds = vec![
                    cloud::Root {
                        name: "OneDrive".into(),
                        path: at.clone(),
                    },
                    cloud::Root {
                        name: "Proton Drive".into(),
                        path: r"D:\Proton Drive".into(),
                    },
                ];
                for (i, row) in Arc::make_mut(&mut app.tabs[0].rows).iter_mut().enumerate() {
                    row.availability = match i {
                        2 | 3 => cloud::State::Online,
                        4 => cloud::State::Pinned,
                        _ => cloud::State::Local,
                    };
                }
            }
            if std::env::args().any(|a| a == "--preview-info") {
                let idx = app.tabs[0]
                    .rows
                    .iter()
                    .position(|r| r.kind == "TXT")
                    .unwrap();
                app.tabs[0].selected.insert(idx);
                app.preview = true;
                app.sync_preview(ctx);
                app.look.sample_info();
            }
            if std::env::args().any(|a| a == "--unmount") {
                app.show_unmount(r"C:\Studio\Archive.iso".into(), None);
            }
            if std::env::args().any(|a| a == "--mount") {
                app.show_mount(Some(r"C:\Studio\Archive.iso".into()));
            }
            if std::env::args().any(|a| a == "--grid") {
                app.tabs[0].layout = 2;
                if let Some(dir) = std::env::var_os("ORBIT_CAPTURE_MEDIA") {
                    let path = PathBuf::from(dir);
                    let mut entries = Arc::unwrap_or_clone(std::mem::take(&mut app.tabs[0].rows));
                    entries.retain(|r| r.kind != "MP4");
                    entries.extend(list(&path).unwrap());
                    app.tabs[0].arrive(path, Nav::Initial, entries);
                    if let Some(i) = app.tabs[0]
                        .rows
                        .iter()
                        .position(|r| matches!(r.name.as_str(), "clip.mp4" | "Orbit.mp3"))
                    {
                        app.tabs[0].selected.insert(i);
                    }
                }
            }
        }
        #[cfg(feature = "capture")]
        if demo && std::env::args().any(|a| a == "--cloud-menu") {
            app.tabs[0].select(0, false, false);
            app.open_menu(egui::pos2(358., 125.));
        }
        if demo && std::env::args().any(|a| matches!(a.as_str(), "--add-network" | "--sftp")) {
            app.open_add_network();
        }
        #[cfg(feature = "capture")]
        if demo && std::env::args().any(|a| a == "--quick-look") && !app.tabs[0].visible.is_empty()
        {
            let idx = app.tabs[0]
                .rows
                .iter()
                .position(|r| r.kind == "CSV")
                .unwrap();
            app.tabs[0].selected.insert(idx);
            app.look.open = true;
            app.sync_preview(ctx);
            app.look.sample();
            if std::env::args().any(|a| a == "--quick-image") {
                let pic = image::load_from_memory(include_bytes!("../assets/Horizon.png"))
                    .unwrap()
                    .thumbnail(819, 460)
                    .to_rgba8();
                app.look.texture = Some(ctx.load_texture(
                    "sample",
                    egui::ColorImage::from_rgba_unmultiplied(
                        [pic.width() as usize, pic.height() as usize],
                        &pic,
                    ),
                    Default::default(),
                ));
                let row = &mut Arc::make_mut(&mut app.tabs[0].rows)[idx];
                row.path = PathBuf::from(r"C:\Studio\Horizon.png");
                row.kind = "PNG".into();
                app.viewed.as_mut().unwrap().0 = row.path.clone();
                app.look.details = std::env::args().any(|a| a == "--details");
            }
            ctx.set_embed_viewports(true);
        }
        #[cfg(feature = "capture")]
        if demo && std::env::args().any(|a| a == "--properties") && !app.tabs[0].visible.is_empty()
        {
            let pos = if std::env::args().any(|a| a == "--file") {
                2
            } else {
                0
            };
            app.tabs[0].select(pos, false, false);
            app.act(Action::Properties, ctx);
        }
        #[cfg(feature = "capture")]
        if demo && std::env::args().any(|a| a == "--background") {
            app.background_menu(egui::pos2(916., 246.));
            if std::env::args().any(|a| a == "--templates") {
                app.preview_templates();
            }
        }
        #[cfg(feature = "capture")]
        if demo && std::env::args().any(|a| a == "--menu") && !app.tabs[0].visible.is_empty() {
            app.tabs[0].select(0, false, false);
            app.act(Action::Context(egui::pos2(360., 195.)), ctx);
        }
        #[cfg(feature = "capture")]
        if demo && std::env::args().any(|a| a == "--commands") {
            app.commands.show();
        }
        #[cfg(feature = "capture")]
        if demo && std::env::args().any(|a| a == "--operations") {
            app.jobs = jobs::sample_jobs();
            app.operations = true;
            return app;
        }
        app
    }
    fn start(ctx: &Context, paths: Vec<PathBuf>, demo: bool) -> Self {
        let (tx, rx) = mpsc::channel();
        let mut app = Self {
            archive: Default::default(),
            finder: Default::default(),
            disks: Default::default(),
            drive_letters: disks::letters(),
            drive_menu: Default::default(),
            drive_tree: Default::default(),
            extra_window: false,
            network: network::Network::new(demo),
            probes: Default::default(),
            listings: Default::default(),
            network_scan: Instant::now(),
            shelf: Default::default(),
            compare: Default::default(),
            batch: Default::default(),
            tabs: paths.iter().cloned().map(Tab::new).collect(),
            panes: vec![0],
            active: 0,
            serial: 0,
            scanned: Instant::now(),
            tx,
            rx,
            favorites: favorites::Favorites::new(demo),
            workspaces: Default::default(),
            search: Default::default(),
            commands: Default::default(),
            context: None,
            details: None,
            clouds: vec![],
            cloud_tree: Default::default(),
            drives: vec![],
            dialog: None,
            jobs: vec![],
            task_progress: Default::default(),
            store: None,
            workers: 2,
            personal: Default::default(),
            wallpaper: Default::default(),
            release_route: String::new(),
            appearance: None,
            folder_views: Default::default(),
            settings_dirty: false,
            system_contrast: false,
            frost: Default::default(),
            contrast_checked: None,
            graphite: false,
            recovering: None,
            job_id: 0,
            operations: false,
            cut: None,
            busy: false,
            notice: String::new(),
            preview: true,
            preview_home: false,
            viewed: None,
            stamp: 0,
            look: Default::default(),
            text: String::new(),
            drag: None,
            bridge: Default::default(),
            bin: Default::default(),
            pc_collapsed: false,
            focus_mode: false,
            focus: None,
            demo,
            frames: 0,
        };
        if demo {
            app.drives = vec![
                (
                    "C:\\".into(),
                    false,
                    Some((184 << 30, 512 << 30)),
                    "Local Disk".into(),
                ),
                (
                    "D:\\".into(),
                    false,
                    Some((691 << 30, 1024 << 30)),
                    "Studio".into(),
                ),
                ("Z:\\".into(), true, None, "Network".into()),
            ]
        } else {
            send(app.tx.clone(), ctx.clone(), || {
                Msg::Clouds(cloud::discover())
            });
            send(app.tx.clone(), ctx.clone(), || Msg::Drives(shell::drives()));
        }
        app.go(0, paths[0].clone(), Nav::Initial, ctx);
        app
    }
    fn go(&mut self, i: usize, p: PathBuf, nav: Nav, ctx: &Context) {
        self.notice.clear();
        self.serial += 1;
        let id = self.serial;
        let t = &mut self.tabs[i];
        t.locate = None;
        t.request = None;
        t.retry = None;
        t.scan = None;
        t.pending = Some(id);
        if p == Path::new(HOME) {
            t.arrive(p.clone(), nav, vec![]);
            self.sync_navigation(i, &p, nav, ctx);
            return;
        }
        let p = if p.is_absolute() {
            p
        } else if !t.home() {
            t.at.join(p)
        } else {
            self.notice = "Enter an absolute path.".into();
            t.pending = None;
            return;
        };
        if browse::remote(&p, &self.drives) {
            if let Some(std::path::Component::Prefix(prefix)) = p.components().next() {
                if matches!(
                    prefix.kind(),
                    std::path::Prefix::UNC(..) | std::path::Prefix::VerbatimUNC(..)
                ) && !network::valid_browse_unc(&p)
                {
                    t.pending = None;
                    t.address = address(&t.at);
                    if nav == Nav::Initial {
                        t.mark_unavailable();
                    }
                    self.notice = "Use a Windows share path without embedded credentials.".into();
                    return;
                }
            }
            self.start_remote(i, p, nav, false, ctx);
            return;
        }
        let hidden = t.desktop_hidden;
        send(self.tx.clone(), ctx.clone(), move || {
            let r = desktop::listing(&p, hidden).map_err(|e| e.to_string());
            Msg::Listed(id, p, nav, r)
        })
    }
    fn process(&mut self, ctx: &Context) {
        while let Ok(m) = self.rx.try_recv() {
            match m {
                Msg::Snapshot(id, rows) => self.snapshot(id, rows),
                Msg::DiskResult(r) => {
                    self.busy = false;
                    self.notice = r.unwrap_or_else(|e| format!("Disk action failed. {e}"));
                    send(
                        self.tx.clone(),
                        ctx.clone(),
                        || Msg::Drives(shell::drives()),
                    );
                }
                Msg::Shell(Err(e)) => self.notice = e,
                Msg::Shell(Ok(())) => {}
                Msg::Clouds(roots) => {
                    self.clouds = roots;
                    self.cloud_tree = Default::default();
                }
                Msg::Drives(d) => {
                    if !self.demo {
                        self.finder.drives(&d);
                    }
                    self.drives = d;
                    self.drive_tree = Default::default();
                }
                Msg::Listed(id, p, nav, r) => {
                    if let Some(i) = self.tabs.iter().position(|t| {
                        t.pending == Some(id) || t.request.as_ref().is_some_and(|req| req.id == id)
                    }) {
                        let t = &mut self.tabs[i];
                        let request = t.request.take();
                        if request.as_ref().is_some_and(|req| req.automatic) {
                            if !self.panes.contains(&i)
                                || self.network.open
                                || self.drive_menu.open
                                || self.compare.open
                                || self.workspaces.open
                                || self.shelf.open
                                || self.search.open
                                || self.favorites.visible
                                || self.commands.open
                                || self.busy
                                || self.context.is_some()
                                || self.details.is_some()
                                || self.batch.open
                                || self.dialog.is_some()
                                || self.drag.is_some()
                                || self.transferring()
                            {
                                continue;
                            }
                            let t = &mut self.tabs[i];
                            match r {
                                Ok(rows) => {
                                    if rows != *t.rows {
                                        let edit = t.address.clone();
                                        t.arrive(p, Nav::Refresh, rows);
                                        t.address = edit;
                                    }
                                }
                                Err(e) => {
                                    t.mark_unavailable();
                                    t.retry = Some((p, nav));
                                    self.notice = format!("Network folder unavailable · {e}");
                                    self.unlink_panes();
                                }
                            }
                            continue;
                        }
                        match r {
                            Ok(rows) => {
                                if nav != Nav::Refresh && self.personal.remember {
                                    (t.sort, t.reverse) = self.folder_views.sorting(&p);
                                }
                                t.arrive(p.clone(), nav, rows);
                                if let Some(layout) = self.personal.folder_layout {
                                    (t.layout, t.tile_size) = layout;
                                }

                                if let Some(path) = t.locate.take() {
                                    if let Some(pos) =
                                        t.visible.iter().position(|&i| t.rows[i].path == path)
                                    {
                                        t.select(pos, false, false);
                                        t.jump.reveal = true;
                                    } else {
                                        self.notice =
                                            "Search result moved or no longer available.".into();
                                    }
                                }
                                self.sync_navigation(i, &p, nav, ctx);
                            }
                            Err(e) => {
                                t.pending = None;
                                if request.is_some() {
                                    t.retry = Some((p.clone(), nav));
                                }
                                if matches!(nav, Nav::Initial | Nav::Refresh) {
                                    t.mark_unavailable();
                                }
                                t.address = address(&t.at);
                                self.sync_failed(id);
                                if matches!(nav, Nav::Initial | Nav::Refresh)
                                    && self.panes.contains(&i)
                                {
                                    self.unlink_panes();
                                }
                                self.notice = format!("{} · {e}", p.display())
                            }
                        }
                    }
                }
                Msg::Viewed(id, r, info) => self.finish_preview(ctx, id, r, info),
                Msg::Reversed(id, outcome) => {
                    self.busy = false;
                    match outcome {
                        Ok(note) => {
                            if let Some(j) = self.jobs.iter_mut().find(|j| j.id == id) {
                                j.undone = true;
                            }
                            for i in 0..self.tabs.len() {
                                if self.tabs[i].pending.is_none()
                                    && !self.tabs[i].home()
                                    && !self.tabs[i].unavailable
                                {
                                    self.go(i, self.tabs[i].at.clone(), Nav::Refresh, ctx);
                                }
                            }
                            self.notice = note;
                            self.persist(id);
                        }
                        Err(e) => {
                            self.notice = format!("Undo stopped. Inspect both locations. {e}")
                        }
                    }
                }
                Msg::Finished(id, report) => self.finish(id, report, ctx),
                Msg::Done(r, dirs) => {
                    self.busy = false;
                    for i in 0..self.tabs.len() {
                        if dirs.contains(&self.tabs[i].at) && self.tabs[i].pending.is_none() {
                            self.go(i, self.tabs[i].at.clone(), Nav::Refresh, ctx)
                        }
                    }
                    self.notice = r.err().unwrap_or_else(|| "File operation completed".into())
                }
            }
        }
        self.pump(ctx);
        self.sync_preview(ctx);
    }
    fn show_tab(&mut self, i: usize, ctx: &Context) {
        if let Some(slot) = self.panes.iter().position(|&n| n == i) {
            self.active = slot
        } else {
            self.unlink_panes();
            self.panes[self.active] = i
        }
        let t = &self.tabs[i];
        if t.revision == 0 && !t.unavailable && !t.home() && t.pending.is_none() {
            self.go(i, t.at.clone(), Nav::Initial, ctx)
        }
    }
    fn paste_mode(&self, sequence: u32, files: &[PathBuf]) -> Mode {
        if sequence != 0
            && self
                .cut
                .as_ref()
                .is_some_and(|(seq, cut_paths)| *seq == sequence && cut_paths == files)
        {
            Mode::Move
        } else {
            Mode::Copy
        }
    }
    fn act(&mut self, action: Action, ctx: &Context) {
        use Action::*;
        let i = self.panes[self.active];
        let t = &self.tabs[i];
        let at = t.at.clone();
        if matches!(action, Cut | Batch | Rename | PermanentDelete | Recycle)
            && desktop::shared_selected(t)
        {
            self.notice =
                "Shared desktop items affect all users. Open Public Desktop to change them.".into();
            return;
        }
        match action {
            Mount(path) => self.show_mount(path),
            Unmount(path) => self.show_unmount(path, None),
            Personalize => self.open_personalization(),
            FocusMode => self.focus_mode = !self.focus_mode,
            EditAddress => self.focus = Some(Key::L),
            OpenBin => self.bin.show(ctx, self.demo),
            ToggleSidebar if self.focus_mode => {
                self.focus_mode = false;
                self.personal.sidebar_hidden = false;
            }
            ToggleSidebar => self.personal.sidebar_hidden = !self.personal.sidebar_hidden,
            CreateZip => self.archive.start(t.paths(), true, ctx),
            Indexed => self.finder.show(self.demo),
            FindFromHome(query) => self.finder.launch_query(self.demo, query),
            CommandsFromHome(query) => self.commands.show_query(query),
            FavoriteMenu(p, pos) => self.show_favorite_menu(p, pos),
            DriveMenu(p, pos) => self.show_drive_menu(p, pos),
            DriveTab(p) => self.open_drive_tab(p, false, ctx),
            ResetDrives => self.drive_menu.hidden.clear(),
            Network => self.open_network(),
            AddNetwork => self.open_add_network(),
            RetryListing => self.retry_listing(i, ctx),
            StopListing => self.cancel_listing(i, false),
            DismissRetry => self.tabs[i].retry = None,
            Shelf => self.shelf.open = true,
            Stage => self.stage_selection(),
            Compare => self.open_compare(ctx),
            LinkPanes => self.toggle_sync(),
            Batch => self.open_batch(),
            Commands => self.commands.show(),
            Search => self.open_search(),
            Favorites => self.open_favorites(),
            Workspaces => self.open_workspaces(),
            Undo(id) => self.offer_undo(id),
            Recover(id) => self.recover(id),
            Operations => self.operations = !self.operations,
            Pause(_) | Cancel(_) | Retry(_) => self.job_action(action),
            New => {
                let n = self.tabs.len();
                self.tabs.push(model::Tab::new(if self.personal.new_here {
                    at.clone()
                } else {
                    HOME.into()
                }));
                self.show_tab(n, ctx)
            }
            Tab(n) => self.show_tab(n, ctx),
            Close(n) => {
                self.unlink_panes();
                self.tabs.remove(n);
                self.panes.retain(|&j| j != n);
                for j in &mut self.panes {
                    if *j > n {
                        *j -= 1
                    }
                }
                if self.tabs.is_empty() {
                    self.tabs.push(model::Tab::new(HOME.into()))
                }
                if self.panes.is_empty() {
                    self.panes.push(n.min(self.tabs.len() - 1))
                }
                self.active = self.active.min(self.panes.len() - 1);
                self.show_tab(self.panes[self.active], ctx)
            }
            Split => {
                self.unlink_panes();
                if self.panes.len() > 1 {
                    self.panes = vec![i];
                    self.active = 0
                } else {
                    let n = (0..self.tabs.len()).find(|&n| n != i).unwrap_or_else(|| {
                        self.tabs.push(model::Tab::new(at));
                        self.tabs.len() - 1
                    });
                    self.panes.push(n);
                    self.show_tab(n, ctx)
                }
            }
            Preview => {
                self.preview = !self.preview_visible();
                self.preview_home = self.preview;
            }
            QuickLook => self.look.open = !self.look.open,
            Open(p) => {
                if let Some(row) = t.rows.iter().find(|r| r.path == p && !r.dir) {
                    if archive::is_zip(&row.path) {
                        self.archive.start(vec![p], false, ctx)
                    } else if let Err(e) = shell::open(&row.path) {
                        self.notice = e
                    }
                } else {
                    self.go(i, p, Nav::Open, ctx)
                }
            }
            Back => {
                if let Some(p) = t.back.last() {
                    self.go(i, p.clone(), Nav::Back, ctx)
                }
            }
            Forward => {
                if let Some(p) = t.forward.last() {
                    self.go(i, p.clone(), Nav::Forward, ctx)
                }
            }
            Up => {
                if let Some(p) = at.parent() {
                    self.go(i, p.into(), Nav::Open, ctx)
                }
            }
            Refresh => {
                if t.retry.is_some() {
                    self.retry_listing(i, ctx);
                    return;
                }
                if t.home() {
                    if !self.demo {
                        send(self.tx.clone(), ctx.clone(), || {
                            Msg::Clouds(cloud::discover())
                        });
                    }
                    send(
                        self.tx.clone(),
                        ctx.clone(),
                        || Msg::Drives(shell::drives()),
                    )
                }
                self.go(i, at, Nav::Refresh, ctx)
            }
            Help => self.shortcuts_page(),
            _ if self.busy || t.pending.is_some() || t.home() || t.unavailable => {
                self.notice = "Wait for a folder to open before changing files.".into()
            }
            Background(pos) => self.background_menu(pos),
            Here(op) => self.folder_action(op, ctx),
            Context(pos) => self.open_menu(pos),
            Properties | CopyPath | Reveal | OpenTab | OpenSplit | PinFolder | SearchFolder => {
                self.item_action(action, ctx)
            }
            Copy | Cut => {
                self.cut = None;
                let files = t.paths();
                match shell::copy_paths(&files) {
                    Ok(()) if matches!(action, Cut) => {
                        self.notice = format!("{} cut · Paste in Orbit to move", files.len());
                        self.cut = Some((shell::clipboard_sequence(), files));
                    }
                    Ok(()) => self.notice = format!("{} copied to clipboard", files.len()),
                    Err(e) => self.notice = e,
                }
            }
            Paste => match shell::paste_paths() {
                Ok(v) => {
                    let mode = self.paste_mode(shell::clipboard_sequence(), &v);
                    self.offer(v, at, mode, Policy::Fail);
                }
                Err(e) => self.notice = e,
            },
            IntoFolder(v, dest, mode) => {
                if v.iter()
                    .any(|p| dest.starts_with(p) || p.parent() == Some(&dest))
                {
                    self.notice = "Choose a different destination folder.".into();
                } else {
                    self.offer(v, dest, mode.unwrap_or(Mode::Copy), Policy::Fail);
                    if mode.is_none() {
                        if let Some(d) = &mut self.dialog {
                            d.title = "Choose a transfer action".into();
                        }
                    }
                }
            }
            Drop(v) => self.offer(v, at, Mode::Copy, Policy::Fail),
            _ if self.transferring() => {
                self.notice = "Finish or cancel transfers before other file changes.".into()
            }
            CloudAvailability(keep) => {
                let files = t.paths();
                if self.demo || !cloud::eligible(&self.clouds, &files) || self.busy {
                    return;
                }
                let title = if keep {
                    "Always keep on this device?"
                } else {
                    "Free up space?"
                };
                let detail=format!("{} selected in {}\n{}\n\n{} This applies to folder contents too. Your sync provider processes the request.",files.len(),at.display(),files.iter().take(5).map(|p|label(p)).collect::<Vec<_>>().join("\n"),if keep{"Download and keep local copies."}else{"Make synced items online-only. Internet access may be required to open them again."});
                self.dialog = Some(Dialog {
                    title: title.into(),
                    detail,
                    edit: None,
                    op: Some(Change::Cloud(files, keep)),
                    first: true,
                });
            }
            PermanentDelete => {
                if self.demo || t.selected.is_empty() {
                    return;
                }
                self.dialog = Some(metadata::permanent::review(t, ctx));
                self.tabs[i].sizes = Default::default();
            }
            op => {
                let files = t.paths();
                let (title, detail, edit, op) = match op {
 Document(template)=>(template.0,format!("{}  ·  .{}",at.display(),template.1),Some(format!("New {}",template.0)),Change::Document(at,template,String::new())),
 Folder=>("New folder",at.display().to_string(),Some(String::new()),Change::Create(at)),
 Rename if files.len()==1=>("Rename",label(&files[0]),Some(label(&files[0])),Change::Rename(files[0].clone())),
 Recycle if !files.is_empty()=>("Move to Recycle Bin?",format!("{} selected in {}\n{}\n\nSome drives cannot recycle files. Deletion may be permanent.",files.len(),at.display(),files.iter().take(6).map(|p|label(p)).collect::<Vec<_>>().join("\n")),None,Change::Recycle(files)),

 _=>{self.notice="Select the appropriate files first.".into();return}
 };
                self.dialog = Some(Dialog {
                    title: title.into(),
                    detail,
                    edit,
                    op: Some(op),
                    first: true,
                })
            }
        }
    }
    fn confirm(&mut self, ctx: &Context) {
        let Some(d) = self.dialog.take() else { return };
        let Some(op) = d.op else { return };
        let dirs = match &op {
            Change::CheckingDelete(_) => return,
            Change::Permanent(plan) => vec![plan.parent.clone()],
            Change::Undo(id) => {
                self.start_undo(*id, ctx);
                return;
            }
            Change::Dismiss(id) => {
                self.dismiss(*id);
                return;
            }
            Change::Transfer(..) => {
                if let Change::Transfer(files, dest, mode, policy) = op {
                    self.enqueue(files, dest, mode, policy, ctx);
                }
                return;
            }
            Change::Create(p) | Change::Document(p, ..) => vec![p.clone()],
            Change::Rename(p) => p.parent().map(PathBuf::from).into_iter().collect(),
            Change::Cloud(v, _) | Change::Recycle(v) => v
                .iter()
                .filter_map(|p| p.parent().map(PathBuf::from))
                .collect(),
        };
        self.busy = true;
        send(self.tx.clone(), ctx.clone(), move || {
            Msg::Done(op.execute(&d.edit.unwrap_or_default()), dirs)
        });
    }
}
impl App {
    fn active_operations(&self) -> bool {
        self.busy
            || self.bin.writing
            || self.transferring()
            || self.archive.busy()
            || self.network.remote.busy()
            || self
                .details
                .as_ref()
                .is_some_and(properties::Details::publishing)
    }
}
impl eframe::App for App {
    fn raw_input_hook(&mut self, ctx: &Context, raw: &mut egui::RawInput) {
        if !self.demo {
            self.bridge.input(ctx, raw)
        }
    }
    fn clear_color(&self, _: &egui::Visuals) -> [f32; 4] {
        [0.; 4]
    }
    fn update(&mut self, ctx: &Context, frame: &mut eframe::Frame) {
        self.process(ctx);
        if !self.demo {
            if self
                .contrast_checked
                .is_none_or(|t| t.elapsed() >= std::time::Duration::from_secs(2))
            {
                let mask = disks::letters();
                if mask != 0 && mask != self.drive_letters {
                    self.drive_letters = mask;
                    send(
                        self.tx.clone(),
                        ctx.clone(),
                        || Msg::Drives(shell::drives()),
                    );
                }
                self.frost.refresh_policy();
            }
            self.frost.sync(
                frame,
                self.personal.frosted
                    && self.personal.glass > 0
                    && !self.personal.contrast
                    && !self.system_contrast,
            );
        }
        let previous = self.workers;
        if self.demo && self.look.open && std::env::args().any(|a| a == "--quick-image") {
            egui::CentralPanel::default()
                .frame(egui::Frame::NONE)
                .show(ctx, |ui| {
                    self.quick_surface(ui, false);
                });
            view::titlebar::window_controls(ctx, "quick-controls");
        } else {
            self.draw(ctx);
        }
        if !self.demo {
            self.windows_drag(ctx, frame);
        }
        self.sync_preview(ctx);
        if !self.demo {
            self.network_tick(ctx);
            self.poll_folders(ctx);
            self.task_progress.update(
                frame,
                self.jobs
                    .iter()
                    .find(|j| j.report.is_none())
                    .map(|j| j.control.as_ref()),
            );
        }
        if self.workers != previous {
            self.save_prefs();
        }
        if self.dialog.is_none() {
            self.recovering = None;
        }
        if !self.demo && self.active_operations() && ctx.input(|i| i.viewport().close_requested()) {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.notice = "Wait for the file operation to finish.".into();
        }
        if self.demo {
            self.frames += 1;
            ctx.request_repaint();
            let quick = self.look.open && std::env::args().any(|a| a == "--quick-look");
            if self.frames
                == if cfg!(feature = "capture") && std::env::var_os("ORBIT_CAPTURE_MEDIA").is_some()
                {
                    90
                } else {
                    8
                }
            {
                ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(Default::default()))
            }
            let shot = ctx.input(|i| {
                i.events.iter().find_map(|e| {
                    if let Event::Screenshot { image, .. } = e {
                        Some(image.clone())
                    } else {
                        None
                    }
                })
            });
            if let Some(image) = shot {
                let rgb: Vec<_> = image.pixels.iter().flat_map(|p| p.to_array()).collect();
                image::save_buffer(
                    if self.bin.open {
                        "Orbit-bin.png"
                    } else if self.appearance.is_some() && std::env::args().any(|a| a == "--about")
                    {
                        "Orbit-settings.png"
                    } else if self.appearance.is_some() {
                        "Orbit-appearance.png"
                    } else if quick {
                        "Orbit-quick-look.png"
                    } else if self.drive_menu.open
                        && std::env::args().any(|a| a == "--favorite-menu")
                    {
                        "Orbit-favorite-menu.png"
                    } else if std::env::args().any(|a| a == "--cloud") {
                        if self.context.is_some() {
                            "Orbit-cloud-menu.png"
                        } else {
                            "Orbit-cloud.png"
                        }
                    } else if self.archive.open {
                        "Orbit-archive.png"
                    } else if self.finder.open && std::env::args().any(|a| a == "--locations") {
                        "Orbit-locations.png"
                    } else if self.finder.open {
                        "Orbit-indexed.png"
                    } else if self.network.open {
                        if std::env::args().any(|a| a == "--sftp") {
                            "Orbit-sftp.png"
                        } else {
                            "Orbit-add-network.png"
                        }
                    } else if std::env::args().any(|a| a == "--grid") {
                        "Orbit-folder-views.png"
                    } else if self.drive_menu.open {
                        "Orbit-drive-menu.png"
                    } else if std::env::args().any(|a| a == "--review-share") {
                        "Orbit-review-share.png"
                    } else if std::env::args().any(|a| a == "--advanced") {
                        "Orbit-advanced.png"
                    } else if std::env::args().any(|a| a == "--sharing") {
                        "Orbit-sharing.png"
                    } else if std::env::args().any(|a| a == "--security") {
                        "Orbit-security.png"
                    } else if std::env::args().any(|a| a == "--drive-properties") {
                        "Orbit-drive-properties.png"
                    } else if std::env::args().any(|a| a == "--network") {
                        "Orbit-network.png"
                    } else if self.details.is_some() {
                        if std::env::args().any(|a| a == "--scanning") {
                            "Orbit-scanning.png"
                        } else {
                            "Orbit-properties.png"
                        }
                    } else if std::env::args().any(|a| a == "--background") {
                        if std::env::args().any(|a| a == "--templates") {
                            "Orbit-templates.png"
                        } else {
                            "Orbit-background.png"
                        }
                    } else if self.context.is_some() {
                        "Orbit-menu.png"
                    } else if self.commands.open {
                        "Orbit-commands.png"
                    } else if self.graphite && !self.tabs[0].home() {
                        "Orbit-graphite-folder.png"
                    } else if self.graphite && self.operations {
                        "Orbit-graphite-operations.png"
                    } else if self.graphite {
                        "Orbit-graphite.png"
                    } else if self.operations {
                        "Orbit-operations.png"
                    } else {
                        "Orbit-preview.png"
                    },
                    &rgb,
                    image.width() as u32,
                    image.height() as u32,
                    image::ColorType::Rgba8,
                )
                .unwrap();
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
    }

    fn on_exit(&mut self, _: Option<&eframe::glow::Context>) {
        if self.demo || self.extra_window {
            return;
        }
        if self.settings_dirty && self.appearance.is_none() {
            self.save_prefs();
        }
        let _ = save_tabs(&state(), &self.tabs);
    }
}
fn launch_size(work: [f32; 2]) -> [f32; 2] {
    let target = [2858. / 1.5_f32, 1774. / 1.5_f32];
    std::array::from_fn(|i| target[i].min((work[i] - 32.).max([850., 530.][i])))
}
fn initial_window() -> [f32; 2] {
    use windows::Win32::{
        Foundation::RECT,
        UI::{HiDpi::GetDpiForSystem, WindowsAndMessaging::*},
    };
    let mut rect = RECT::default();
    unsafe {
        if SystemParametersInfoW(
            SPI_GETWORKAREA,
            0,
            Some(std::ptr::from_mut(&mut rect).cast()),
            Default::default(),
        )
        .is_err()
        {
            return if std::env::args().any(|a| a == "--quick-image") {
                [960., 680.]
            } else {
                [1220., 780.]
            };
        }
        let scale = GetDpiForSystem().max(96) as f32 / 96.;
        launch_size([
            (rect.right - rect.left) as f32 / scale,
            (rect.bottom - rect.top) as f32 / scale,
        ])
    }
}
#[test]
fn measured_startup_fits_display() {
    assert_eq!(
        launch_size([2560., 1400.]).map(|v| (v * 1.5).round() as i32),
        [2858, 1774]
    );
    assert_eq!(launch_size([1280., 720.]), [1248., 688.]);
}
fn installed() -> bool {
    static INSTALLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *INSTALLED.get_or_init(|| {
        deployment::exe().is_ok_and(|p| std::env::current_exe().is_ok_and(|exe| exe == p))
    })
}
fn uninstall() -> Result<(), String> {
    use deployment::*;
    if !installed() {
        return Err("Only the installed copy can be removed here.".into());
    }
    if !ask("Remove Orbit and its Start menu shortcut? Finish transfers, disable indexer startup and close Orbit and its tray indexer first. Preferences, backups and certificate trust will be kept. To remove Orbit-managed trust first, cancel and use Settings → About and updates → Manage trust.",true){return Ok(())}
    let app = exe()?;
    let shortcut = link()?;
    let mut paths = vec![app.clone()];
    if shortcut.is_file() && owns_shortcut(&app, &shortcut) {
        paths.push(shortcut);
    }
    shell::recycle(&paths)?;
    if app.exists() {
        return Err("Close running copies of Orbit and try again.".into());
    }
    unregister(KEY)?;
    let _ = std::fs::remove_dir(app.parent().unwrap());
    Ok(())
}
fn owns_shortcut(app: &std::path::Path, link: &std::path::Path) -> bool {
    use windows::{
        core::{Interface, PCWSTR},
        Win32::{System::Com::*, UI::Shell::*},
    };
    unsafe {
        if CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_err() {
            return false;
        }
        let result = (|| -> windows::core::Result<bool> {
            let obj: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
            let saved: IPersistFile = obj.cast()?;
            saved.Load(PCWSTR(deployment::wide(link).as_ptr()), STGM_READ)?;
            let mut buf = [0u16; 32768];
            obj.GetPath(&mut buf, std::ptr::null_mut(), SLGP_RAWPATH.0 as u32)?;
            Ok(std::path::Path::new(&String::from_utf16_lossy(
                buf.split(|c| *c == 0).next().unwrap_or_default(),
            )) == app)
        })();
        CoUninitialize();
        result.unwrap_or(false)
    }
}
fn main() -> eframe::Result {
    if trust::handle_request() {
        return Ok(());
    }
    if std::env::args_os()
        .nth(1)
        .is_some_and(|s| s == "--uninstall")
    {
        if let Err(e) = uninstall() {
            deployment::ask(&e, false);
            std::process::exit(1)
        }
        return Ok(());
    }
    if std::env::args_os()
        .nth(1)
        .is_some_and(|s| s == "--after-update")
    {
        if let Some(pid) = std::env::args_os()
            .nth(2)
            .and_then(|s| s.to_str()?.parse().ok())
        {
            updater::wait_for_exit(pid);
            index::worker::restart_for_update();
        }
    }
    if std::env::args_os()
        .nth(1)
        .is_some_and(|s| s == "--enable-index-startup")
    {
        if index::startup::enable().is_err() {
            std::process::exit(1)
        }
        return Ok(());
    }
    if std::env::args_os()
        .nth(1)
        .is_some_and(|s| s == "--index-worker")
    {
        index::worker::main();
        return Ok(());
    }
    let icon =
        eframe::icon_data::from_png_bytes(include_bytes!("../Orbit.ico")).unwrap_or_default();
    let viewport = egui::ViewportBuilder::default()
        .with_icon(icon)
        .with_decorations(false)
        .with_transparent(true)
        .with_inner_size(
            if cfg!(feature = "capture") && std::env::args().any(|a| a == "--personalize") {
                if std::env::args().any(|a| a == "--narrow") {
                    [850., 600.]
                } else {
                    [1460., 930.]
                }
            } else if cfg!(feature = "capture") && std::env::args().any(|a| a == "--home-cloud") {
                [1500., 1010.]
            } else if cfg!(feature = "capture") && std::env::args().any(|a| a == "--capture") {
                if std::env::args().any(|a| a == "--quick-image") {
                    [960., 680.]
                } else {
                    [1220., 780.]
                }
            } else {
                initial_window()
            },
        )
        .with_min_inner_size([850., 530.])
        .with_drag_and_drop(true);
    eframe::run_native(
        "Orbit",
        eframe::NativeOptions {
            viewport,
            centered: true,
            ..Default::default()
        },
        Box::new(|cc| Ok(Box::new(App::new(cc)))),
    )
}
