// SPDX-License-Identifier: MPL-2.0
//! Windows sync roots and metadata-only availability hints.
use std::path::{Path, PathBuf};
use windows::{core::PCWSTR, Win32::Storage::FileSystem::*};

#[derive(Debug, Clone)]
pub(crate) struct Root {
    pub name: String,
    pub path: PathBuf,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum State {
    Online,
    Local,
    Pinned,
}
impl State {
    pub fn hint(self) -> &'static str {
        match self {
            Self::Online => "Online only · opening may download this item",
            Self::Local => "Available on this device",
            Self::Pinned => "Always keep on this device",
        }
    }
}
pub fn state(attrs: u32) -> State {
    if attrs
        & (FILE_ATTRIBUTE_OFFLINE.0
            | FILE_ATTRIBUTE_RECALL_ON_OPEN.0
            | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS.0)
        != 0
    {
        State::Online
    } else if attrs & FILE_ATTRIBUTE_PINNED.0 != 0 {
        State::Pinned
    } else {
        State::Local
    }
}

// Windows can hide Cloud Files attributes from desktop processes.
// Restore the exact previous mode on this thread, even on early return.
#[link(name = "ntdll")]
extern "system" {
    fn RtlSetThreadPlaceholderCompatibilityMode(mode: i8) -> i8;
}
pub(crate) struct PlaceholderView(i8, std::marker::PhantomData<*mut ()>);
impl Drop for PlaceholderView {
    fn drop(&mut self) {
        if self.0 >= 0 {
            unsafe {
                RtlSetThreadPlaceholderCompatibilityMode(self.0);
            }
        }
    }
}
pub(crate) fn expose_placeholders() -> PlaceholderView {
    const EXPOSE: i8 = 2;
    PlaceholderView(
        unsafe { RtlSetThreadPlaceholderCompatibilityMode(EXPOSE) },
        std::marker::PhantomData,
    )
}
// Permit only the Windows cloud reparse tag family, never junctions or symbolic links.
pub fn placeholder(path: &Path) -> bool {
    let _mode = crate::cloud::expose_placeholders();
    let wide = crate::transfer::file_path(path);
    unsafe {
        let mut entry = WIN32_FIND_DATAW::default();
        let Ok(h) = FindFirstFileW(PCWSTR(wide.as_ptr()), &mut entry) else {
            return false;
        };
        let _ = FindClose(h);
        cloud_tag(entry.dwReserved0)
    }
}
pub fn eligible(roots: &[Root], paths: &[PathBuf]) -> bool {
    !paths.is_empty()
        && paths
            .iter()
            .all(|p| p.parent().is_some_and(|parent| contains(roots, parent)))
}

/// Only signal pin intent to the provider. Never remove the local file manually.
pub fn set_availability(paths: &[PathBuf], keep: bool) -> Result<(), String> {
    let _mode = crate::cloud::expose_placeholders();
    use windows::Win32::Storage::CloudFilters::*;
    if paths.is_empty() || paths.iter().any(|p| !placeholder(p)) {
        return Err("Choose cloud placeholders supported by Windows Files On-Demand.".into());
    }
    for (count, path) in paths.iter().enumerate() {
        let wide = crate::transfer::file_path(path);
        let directory = std::fs::symlink_metadata(path)
            .map_err(|e| e.to_string())?
            .is_dir();
        let flags = if directory {
            CF_SET_PIN_FLAG_RECURSE | CF_SET_PIN_FLAG_RECURSE_STOP_ON_ERROR
        } else {
            CF_SET_PIN_FLAG_NONE
        };
        let pin = if keep {
            CF_PIN_STATE_PINNED
        } else {
            CF_PIN_STATE_UNPINNED
        };
        let result = unsafe {
            let handle = CfOpenFileWithOplock(PCWSTR(wide.as_ptr()), CF_OPEN_FILE_FLAG_NONE)
                .map_err(|e| format!("Cloud provider unavailable after {count} requests. {e}"))?;
            let result = CfSetPinState(handle, pin, flags, None);
            CfCloseHandle(handle);
            result
        };
        result.map_err(|e| {
            format!("Provider stopped after {count} requests. Check sync status. {e}")
        })?;
    }
    Ok(())
}
#[test]
fn availability_rejects_regular_files_and_out_of_scope_paths() {
    let roots = [Root {
        name: "Cloud".into(),
        path: r"C:\Sync".into(),
    }];
    assert!(eligible(&roots, &[r"C:\Sync\Docs".into()]));
    assert!(!eligible(&roots, &[r"C:\Sync".into()]));
    assert!(!eligible(
        &roots,
        &[r"C:\Sync\Docs".into(), r"C:\Other".into()]
    ));
    for keep in [true, false] {
        assert!(set_availability(&[PathBuf::from("Cargo.toml")], keep).is_err());
    }
}
fn cloud_tag(tag: u32) -> bool {
    tag & !0xf000 == 0x9000001a
}
fn registered() -> Vec<(String, PathBuf)> {
    use windows::{
        Storage::Provider::StorageProviderSyncRootManager as Manager,
        Win32::System::WinRT::{RoInitialize, RoUninitialize, RO_INIT_MULTITHREADED},
    };
    let mut items = Vec::new();
    unsafe {
        if RoInitialize(RO_INIT_MULTITHREADED).is_err() {
            return items;
        }
    }
    if let Ok(roots) = Manager::GetCurrentSyncRoots() {
        for root in roots {
            let (Ok(id), Ok(path)) = (root.Id(), root.Path().and_then(|d| d.Path())) else {
                continue;
            };
            let id = id.to_string_lossy();
            let provider = id.split('!').next().unwrap_or("").to_string();
            items.push((provider, PathBuf::from(path.to_os_string())));
        }
    }
    unsafe { RoUninitialize() }
    items
}
fn prepare(items: Vec<(String, PathBuf)>) -> Vec<Root> {
    let mut out: Vec<Root> = Vec::new();
    for (id, mut path) in items {
        if !crate::drive_menu::folder_location(&path) {
            continue;
        }
        let key = id.to_ascii_lowercase();
        let leaf = crate::model::label(&path);
        let name = if key.starts_with("protondrive") || key == "proton drive" {
            if let Some(account) = path.ancestors().find(|p| {
                p.parent()
                    .and_then(Path::file_name)
                    .is_some_and(|s| s.eq_ignore_ascii_case("Proton Drive"))
            }) {
                path = account.into();
            }
            "Proton Drive".into()
        } else if key.starts_with("onedrive") {
            if leaf.to_lowercase().starts_with("onedrive") {
                leaf
            } else {
                "OneDrive".into()
            }
        } else if key.starts_with("dropbox") {
            "Dropbox".into()
        } else if key.starts_with("googledrive") || key.starts_with("google drive") {
            "Google Drive".into()
        } else if key.starts_with("icloud") {
            "iCloud Drive".into()
        } else {
            leaf
        };
        if !out
            .iter()
            .any(|r| r.path.as_os_str().eq_ignore_ascii_case(path.as_os_str()))
        {
            out.push(Root { name, path });
        }
    }
    out.sort_by_cached_key(|r| (r.name.to_lowercase(), r.path.clone()));
    let names: Vec<_> = out.iter().map(|r| r.name.clone()).collect();
    for (i, r) in out.iter_mut().enumerate() {
        if names
            .iter()
            .enumerate()
            .any(|(j, n)| i != j && n.eq_ignore_ascii_case(&r.name))
        {
            r.name = format!("{} · {}", r.name, crate::model::label(&r.path));
        }
    }
    out
}
pub fn discover() -> Vec<Root> {
    let mut items = registered();
    for key in ["OneDrive", "OneDriveConsumer", "OneDriveCommercial"] {
        if let Some(path) = std::env::var_os(key)
            .map(PathBuf::from)
            .filter(|p| p.is_absolute() && p.is_dir())
        {
            items.push(("OneDrive".into(), path));
        }
    }
    for key in ["LOCALAPPDATA", "APPDATA"] {
        if let Some(dir) = std::env::var_os(key).map(PathBuf::from) {
            let file = dir.join("Dropbox/info.json");
            if !file.metadata().is_ok_and(|m| m.len() <= 1024 * 1024) {
                continue;
            }
            if let Some(serde_json::Value::Object(accounts)) = std::fs::read(file)
                .ok()
                .and_then(|b| serde_json::from_slice(&b).ok())
            {
                for v in accounts.values() {
                    if let Some(path) = v
                        .get("path")
                        .and_then(|s| s.as_str())
                        .map(PathBuf::from)
                        .filter(|p| p.is_absolute() && p.is_dir())
                    {
                        items.push(("Dropbox".into(), path));
                    }
                }
            }
        }
    }
    prepare(items)
}
pub fn contains(roots: &[Root], path: &Path) -> bool {
    roots.iter().any(|root| {
        path.starts_with(&root.path)
            || path
                .ancestors()
                .any(|p| p.as_os_str().eq_ignore_ascii_case(root.path.as_os_str()))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn discover_this_pc() {
        if std::env::var_os("ORBIT_TEST_CLOUD").is_none() {
            return;
        }
        let raw = registered();
        let roots = discover();
        println!("{} sync roots, {} sidebar entries", raw.len(), roots.len());
        for name in ["OneDrive", "Proton Drive"] {
            let root = roots
                .iter()
                .find(|r| r.name == name)
                .expect("missing expected provider");
            let rows = crate::model::list(&root.path).unwrap();
            let children = crate::view::drive_tree::children(&root.path).unwrap();
            assert!(
                !children.is_empty(),
                "No cloud folders enumerated for {name}"
            );
            if name == "OneDrive" {
                // Windows may expose cloud folders as plain directories to desktop apps.
                assert!(rows
                    .iter()
                    .filter(|row| row.dir)
                    .any(|row| children.contains(&row.path)));
                assert!(rows.iter().any(|r| r.availability == State::Online));
                assert!(rows.iter().any(|r| r.availability == State::Pinned));
            }
            if name == "Proton Drive" {
                let my = children.iter().find(|p| p.ends_with("My files")).unwrap();
                let entries = crate::model::list(my).unwrap();
                assert!(entries.iter().any(|r| r.availability == State::Online));
                assert!(!crate::view::drive_tree::children(my).unwrap().is_empty());
            }
            let local = rows
                .iter()
                .filter(|r| r.availability == State::Local)
                .count();
            let remote = rows
                .iter()
                .filter(|r| r.availability == State::Online)
                .count();
            let pinned = rows.len() - local - remote;
            println!("{name}: {local} local, {remote} online, {pinned} pinned");
            assert!(contains(&roots, &root.path));
        }
    }
    #[test]
    fn provider_grouping_and_scope() {
        let roots = prepare(vec![
            ("OneDrive".into(), r"D:\OneDrive".into()),
            ("OneDrive".into(), r"d:\onedrive".into()),
            (
                "ProtonDrive".into(),
                r"D:\Proton Drive\user\My files".into(),
            ),
            (
                "ProtonDrive".into(),
                r"D:\Proton Drive\user\Other computers\PC".into(),
            ),
            ("Dropbox".into(), r"D:\Data\Research".into()),
            ("unknown".into(), "relative".into()),
        ]);
        assert_eq!(roots.len(), 3);
        assert_eq!(roots[2].name, "Proton Drive");
        assert_eq!(roots[2].path, Path::new(r"D:\Proton Drive\user"));
        assert!(contains(&roots, Path::new(r"d:\ONEDRIVE\Music")));
        assert!(!contains(&roots, Path::new(r"D:\OneDrive copy")));
        assert!(contains(&roots, Path::new(r"D:\Data\Research\Files")));
    }
    #[test]
    fn cloud_sidebar_home_and_target() {
        use crate::egui;
        let ctx = egui::Context::default();
        crate::view::theme(&ctx);
        for sidebar in [true, false] {
            let mut app = crate::App::start(&ctx, vec![crate::model::HOME.into()], true);
            let path = PathBuf::from(r"D:\Cloud\Music");
            app.clouds = vec![Root {
                name: "Proton Drive".into(),
                path: path.clone(),
            }];
            let mut draw = |events| {
                ctx.run(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(1600., 1100.),
                        )),
                        events,
                        ..Default::default()
                    },
                    |ctx| app.draw(ctx),
                )
            };
            draw(vec![]);
            let out = draw(vec![]);
            let pos = out
                .shapes
                .iter()
                .find_map(|s| match &s.shape {
                    egui::Shape::Text(t)
                        if t.galley.text() == "Proton Drive" && (t.pos.x < 235.) == sidebar =>
                    {
                        Some(t.pos + t.galley.size() * 0.5)
                    }
                    _ => None,
                })
                .expect("missing provider");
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
            let popup = draw(vec![]);
            assert!(popup.shapes.iter().any(|s|matches!(&s.shape,egui::Shape::Text(t) if t.galley.text()==path.display().to_string())));
            assert!(app.drive_menu.open && app.tabs[0].home());
        }
    }
    #[test]
    fn separate_accounts_and_invalid_roots() {
        let roots = prepare(vec![
            ("ProtonDrive".into(), r"C:\Proton Drive\A\My files".into()),
            ("ProtonDrive".into(), r"C:\Proton Drive\B\My files".into()),
            ("Other".into(), r"\\.\PhysicalDrive0".into()),
            ("GoogleDrive".into(), r"G:\My Drive".into()),
            ("iCloudDrive".into(), r"C:\iCloudDrive".into()),
        ]);
        assert_eq!(roots.len(), 4);
        assert_eq!(roots[0].name, "Google Drive");
        assert_ne!(roots[2].name, roots[3].name);
    }
    #[test]
    fn tree_excludes_junctions_even_when_cloud_tags_are_supported() {
        for variant in 0..16 {
            assert!(cloud_tag(0x9000001a | (variant << 12)))
        }
        for tag in [0, 0xa0000003, 0xa000000c, 0x8000001b] {
            assert!(!cloud_tag(tag))
        }
        let tmp = std::env::temp_dir().join(format!("Orbit cloud tree {}", std::process::id()));
        std::fs::create_dir(&tmp).unwrap();
        let link = tmp.join("loop");
        crate::transfer_tests::create_junction(&link, &tmp);
        assert!(!placeholder(&link));
        assert!(crate::view::drive_tree::children(&tmp).unwrap().is_empty());
        std::fs::remove_dir(&link).unwrap();
        std::fs::remove_dir(tmp).unwrap();
    }
    #[test]
    fn availability() {
        assert_eq!(state(0x410), State::Local);
        assert_eq!(state(0x80000), State::Pinned);
        for flag in [0x1000, 0x40000, 0x400000, 0x480000] {
            assert_eq!(state(flag), State::Online)
        }
    }
}
