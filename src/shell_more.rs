// SPDX-License-Identifier: MPL-2.0
//! Classic Windows handlers for the exact selection, on a dedicated STA.
use super::*;
use crate::egui;
use crate::properties::TerminalKind;
use std::sync::mpsc;
use windows::core::{Interface, HSTRING, PCSTR, PSTR, PWSTR};
type ResultWin<T> = windows::core::Result<T>;

pub(super) fn sta<T>(f: impl FnOnce() -> ResultWin<T>) -> Result<T, String> {
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED)
            .ok()
            .map_err(|e| e.to_string())?;
        let result = f();
        CoUninitialize();
        result.map_err(|e| e.to_string())
    }
}
struct Pidl(*mut Common::ITEMIDLIST);
impl Drop for Pidl {
    fn drop(&mut self) {
        unsafe { CoTaskMemFree(Some(self.0.cast())) }
    }
}
struct Popup(HMENU);
impl Drop for Popup {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyMenu(self.0);
        }
    }
}

fn selection(paths: &[PathBuf]) -> ResultWin<IContextMenu> {
    let mut ids = Vec::new();
    for path in paths {
        let name = wide(path);
        let mut id = std::ptr::null_mut();
        unsafe {
            SHParseDisplayName(PCWSTR(name.as_ptr()), None, &mut id, 0, None)?;
        }
        ids.push(Pidl(id));
    }
    let raw: Vec<_> = ids.iter().map(|p| p.0.cast_const()).collect();
    unsafe {
        let array = SHCreateShellItemArrayFromIDLists(&raw)?;
        array.BindToHandler(None, &BHID_SFUIObject)
    }
}

const FIRST_TERMINAL: usize = 0x7000;
fn build(menu: &IContextMenu) -> ResultWin<Popup> {
    unsafe {
        let popup = Popup(CreatePopupMenu()?);
        menu.QueryContextMenu(popup.0, 0, 1, (FIRST_TERMINAL - 1) as u32, CMF_NORMAL)?;
        AppendMenuW(popup.0, MF_SEPARATOR, 0, None)?;
        for (i, (_, title)) in TerminalKind::CHOICES.iter().enumerate() {
            AppendMenuW(
                popup.0,
                MF_STRING,
                FIRST_TERMINAL + i,
                &HSTRING::from(*title),
            )?;
        }
        Ok(popup)
    }
}

pub(crate) struct Row {
    pub label: String,
    pub enabled: bool,
    pub checked: bool,
    pub child: bool,
    pub glyph: &'static str,
    pub icon: Option<egui::ColorImage>,
}
pub(crate) enum Pick {
    Back,
    Item(usize),
}
pub(crate) struct Page {
    pub title: String,
    pub rows: Vec<Row>,
    pub depth: usize,
}
pub(crate) struct Channel {
    pub pages: mpsc::Receiver<Page>,
    pub pick: mpsc::Sender<Pick>,
}

fn caption(text: &str) -> String {
    let mut name = String::new();
    let mut it = text.split('\t').next().unwrap_or("").chars().peekable();
    while let Some(c) = it.next() {
        if c == '&' {
            if it.peek() != Some(&'&') {
                continue;
            }
            it.next();
        }
        name.push(c);
    }
    name.trim().to_owned()
}

fn verb(menu: &IContextMenu, id: usize) -> String {
    if !(1..FIRST_TERMINAL).contains(&id) {
        return String::new();
    }
    let mut name = [0u16; 80];
    if unsafe {
        menu.GetCommandString(
            id - 1,
            GCS_VERBW,
            None,
            PSTR(name.as_mut_ptr().cast()),
            name.len() as u32,
        )
    }
    .is_err()
    {
        return String::new();
    }
    String::from_utf16_lossy(name.split(|n| *n == 0).next().unwrap_or_default())
        .to_ascii_lowercase()
}
fn glyph(verb: &str, id: usize) -> &'static str {
    if id >= FIRST_TERMINAL {
        return "\u{e756}";
    }
    match verb {
        "hashcalculator" => "\u{e8ef}",
        "filecompare" => "\u{e8c8}",
        "open" => "\u{e8e5}",
        "edit" => "\u{e70f}",
        "print" => "\u{e749}",
        "cut" => "\u{e8c6}",
        "copy" => "\u{e8c8}",
        "link" => "\u{e71b}",
        "delete" => "\u{e74d}",
        "properties" => "\u{e946}",
        "runas" => "\u{ea18}",
        "sendto" => "\u{e724}",
        "openas" | "openwith" => "\u{e8a7}",
        _ => "\u{e74c}",
    }
}
// Only the owning STA sees HMENU, PIDLs and verb offsets. A UI choice
// indexes exactly the snapshot it displayed, including dynamic submenus.
struct Entry {
    verb: String,
    position: u32,
    id: usize,
    child: HMENU,
    enabled: bool,
    label: String,
}
fn snapshot(menu: &IContextMenu, popup: HMENU) -> ResultWin<(Vec<Entry>, Vec<Row>)> {
    let mut entries = Vec::new();
    let mut rows = Vec::new();
    for position in 0..unsafe { GetMenuItemCount(popup) }.max(0) as u32 {
        let mut buf = [0u16; 1024];
        let mut info = MENUITEMINFOW {
            cbSize: std::mem::size_of::<MENUITEMINFOW>() as u32,
            fMask: MIIM_ID | MIIM_FTYPE | MIIM_SUBMENU | MIIM_STATE | MIIM_STRING | MIIM_BITMAP,
            dwTypeData: PWSTR(buf.as_mut_ptr()),
            cch: buf.len() as u32 - 1,
            ..Default::default()
        };
        unsafe {
            GetMenuItemInfoW(popup, position, true, &mut info)?;
        }
        let sep = info.fType.contains(MFT_SEPARATOR);
        let label = if sep {
            String::new()
        } else {
            caption(&String::from_utf16_lossy(
                &buf[..(info.cch as usize).min(buf.len())],
            ))
        };
        if label.is_empty() && (!sep || rows.last().is_none_or(|r: &Row| r.label.is_empty())) {
            continue;
        }
        let id = info.wID as usize;
        let child = !info.hSubMenu.is_invalid();
        let enabled = !sep
            && info.fState.0 & MFS_DISABLED.0 == 0
            && (child || (1..FIRST_TERMINAL + TerminalKind::CHOICES.len()).contains(&id));
        let icon = if info.hbmpItem.0 as isize > 16 {
            crate::desktop::pixels(info.hbmpItem)
        } else {
            None
        };
        let verb = if sep || child {
            String::new()
        } else {
            verb(menu, id)
        };
        let symbol = if sep || !enabled {
            ""
        } else if child {
            "\u{e8a7}"
        } else {
            glyph(&verb, id)
        };
        rows.push(Row {
            label: label.clone(),
            enabled,
            checked: info.fState.contains(MFS_CHECKED),
            child,
            glyph: symbol,
            icon,
        });
        entries.push(Entry {
            verb,
            position,
            id,
            child: info.hSubMenu,
            enabled,
            label,
        });
    }
    Ok((entries, rows))
}

fn expand(menu: &IContextMenu, entry: &Entry) {
    let w = WPARAM(entry.child.0 as usize);
    let l = LPARAM(entry.position as isize);
    unsafe {
        if let Ok(v3) = menu.cast::<IContextMenu3>() {
            let mut result = LRESULT(0);
            let _ = v3.HandleMenuMsg2(WM_INITMENUPOPUP, w, l, Some(&mut result));
        } else if let Ok(v2) = menu.cast::<IContextMenu2>() {
            let _ = v2.HandleMenuMsg(WM_INITMENUPOPUP, w, l);
        }
    }
}

// Keep shell commands bound to the exact menu instance. Some extensions
// require a real owner, Unicode directory and the invocation point.
fn invoke(menu: &IContextMenu, id: usize, owner: usize, dir: &Path) -> ResultWin<()> {
    if !(1..FIRST_TERMINAL).contains(&id) {
        return Err(windows::core::Error::from(E_INVALIDARG));
    }
    let directory = wide(dir);
    let mut point = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut point);
        let info = CMINVOKECOMMANDINFOEX {
            cbSize: std::mem::size_of::<CMINVOKECOMMANDINFOEX>() as u32,
            fMask: SEE_MASK_NOASYNC | SEE_MASK_UNICODE | CMIC_MASK_PTINVOKE,
            hwnd: HWND(owner as *mut _),
            lpVerb: PCSTR((id - 1) as *const u8),
            lpVerbW: PCWSTR((id - 1) as *const u16),
            lpDirectoryW: PCWSTR(directory.as_ptr()),
            nShow: SW_SHOWNORMAL.0,
            ptInvoke: point,
            ..Default::default()
        };
        menu.InvokeCommand(std::ptr::from_ref(&info).cast())
    }
}

// Use the system ownership utility on a single reviewed local path. Never
// execute the third-party shell string or append a recursive ACL grant.
pub(crate) fn take_ownership(path: &Path) -> Result<(), String> {
    use windows::Win32::System::{SystemInformation::GetSystemDirectoryW, Threading::*};
    if !matches!(path.components().next(),Some(std::path::Component::Prefix(p)) if matches!(p.kind(),std::path::Prefix::Disk(_)))
        || path.file_name().is_none()
    {
        return Err("Select one local file or folder.".into());
    }
    crate::transfer::checked(path).map_err(|e| e.to_string())?;
    let text = path
        .to_str()
        .filter(|s| !s.contains(['"', '*', '?', '\r', '\n', '\0']))
        .ok_or("Unsupported path.")?;
    let mut sys = [0u16; 512];
    let len = unsafe { GetSystemDirectoryW(Some(&mut sys)) } as usize;
    if len == 0 || len >= sys.len() {
        return Err("System directory unavailable.".into());
    }
    let exe = wide(&PathBuf::from(OsString::from_wide(&sys[..len])).join("takeown.exe"));
    let args = HSTRING::from(format!(r#"/F "{text}""#));
    let mut info = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC,
        lpVerb: windows::core::w!("runas"),
        lpFile: PCWSTR(exe.as_ptr()),
        lpParameters: PCWSTR(args.as_ptr()),
        nShow: SW_HIDE.0,
        ..Default::default()
    };
    unsafe {
        ShellExecuteExW(&mut info).map_err(|e| e.to_string())?;
        if info.hProcess.is_invalid() {
            return Err("Windows did not start the ownership change.".into());
        }
        let mut code = 1;
        let done = WaitForSingleObject(info.hProcess, INFINITE) == WAIT_OBJECT_0
            && GetExitCodeProcess(info.hProcess, &mut code).is_ok();
        let _ = CloseHandle(info.hProcess);
        if done && code == 0 {
            Ok(())
        } else {
            Err("Windows could not change ownership.".into())
        }
    }
}
// Resolve a fresh command after confirmation. Numeric IDs belong to one menu only.
pub(crate) fn print_files(paths: &[PathBuf], owner: usize) -> Result<(), String> {
    let dir = paths
        .first()
        .and_then(|p| p.parent())
        .ok_or("Select a document to print.")?;
    if paths.iter().any(|p| !p.is_absolute() || !p.is_file()) {
        return Err("The print selection is no longer available.".into());
    }
    sta(|| {
        let menu = selection(paths)?;
        let popup = build(&menu)?;
        let (entries, _) = snapshot(&menu, popup.0)?;
        if let Some(entry) = entries.iter().find(|e| e.enabled && e.verb == "print") {
            invoke(&menu, entry.id, owner, dir)?;
            Ok(true)
        } else {
            Ok(false)
        }
    })
    .map_err(|e| format!("Could not start printing. {e}"))?
    .then_some(())
    .ok_or_else(|| "No print command is available for this selection.".into())
}
pub(crate) fn start(
    paths: Vec<PathBuf>,
    folder: PathBuf,
    ctx: egui::Context,
    tx: mpsc::Sender<crate::Msg>,
) -> Channel {
    let owner = unsafe { GetActiveWindow() }.0 as usize;
    let (pick, requests) = mpsc::channel();
    let (output, pages) = mpsc::channel();
    crate::send(tx.clone(), ctx.clone(), move || {
        let run = || -> Result<(), String> {
            if paths.is_empty() || paths.iter().any(|p| !p.is_absolute() || !p.exists()) {
                return Err("Selection unavailable. Refresh and try again.".into());
            }
            let terminal = sta(|| {
                let menu = selection(&paths)?;
                let popup = build(&menu)?;
                let mut stack = vec![(popup.0, "More options".to_owned())];
                while let Some((handle, title)) = stack.last().cloned() {
                    let (mut entries, mut rows) = snapshot(&menu, handle)?;
                    if stack.len() == 1 && paths.len() == 1 && paths[0].is_file() {
                        for (verb, label) in [
                            ("hashcalculator", "Calculate hash"),
                            ("filecompare", "Compare file hash"),
                        ] {
                            if !entries.iter().any(|e| e.verb == verb) {
                                let i = entries
                                    .iter()
                                    .position(|e| e.id == FIRST_TERMINAL)
                                    .unwrap_or(entries.len());
                                entries.insert(
                                    i,
                                    Entry {
                                        verb: verb.into(),
                                        label: label.into(),
                                        enabled: true,
                                        child: HMENU::default(),
                                        position: 0,
                                        id: 0,
                                    },
                                );
                                rows.insert(
                                    i,
                                    Row {
                                        label: label.into(),
                                        enabled: true,
                                        child: false,
                                        checked: false,
                                        glyph: glyph(verb, 0),
                                        icon: None,
                                    },
                                );
                            }
                        }
                    }
                    if stack.len() == 1
                        && crate::printing::supported(&paths)
                        && !entries.iter().any(|e| e.enabled && e.verb == "print")
                    {
                        let i = entries
                            .iter()
                            .position(|e| e.verb == "open")
                            .map_or(0, |i| i + 1);
                        let label = "Print…".to_owned();
                        entries.insert(
                            i,
                            Entry {
                                verb: "print".into(),
                                label: label.clone(),
                                enabled: true,
                                child: HMENU::default(),
                                position: 0,
                                id: 0,
                            },
                        );
                        rows.insert(
                            i,
                            Row {
                                label,
                                enabled: true,
                                child: false,
                                checked: false,
                                glyph: glyph("print", 0),
                                icon: None,
                            },
                        );
                    }
                    if output
                        .send(Page {
                            title,
                            rows,
                            depth: stack.len() - 1,
                        })
                        .is_err()
                    {
                        break;
                    }
                    ctx.request_repaint();
                    match requests.recv() {
                        Err(_) => break,
                        Ok(Pick::Back) => {
                            stack.pop();
                        }
                        Ok(Pick::Item(index)) => {
                            let Some(entry) = entries.get(index).filter(|e| e.enabled) else {
                                continue;
                            };
                            if entry.verb == "print" {
                                let _ = tx.send(crate::Msg::ReviewPrint(paths.clone(), owner));
                                break;
                            }
                            if entry.verb == "runas"
                                && entry.label.eq_ignore_ascii_case("Take Ownership")
                            {
                                if paths.len() == 1 {
                                    let _ = tx.send(crate::Msg::ReviewOwner(paths[0].clone()));
                                } else {
                                    let _ = tx.send(crate::Msg::Shell(Err(
                                        "Select one item to change ownership.".into(),
                                    )));
                                }
                                break;
                            }
                            if matches!(entry.verb.as_str(), "hashcalculator" | "filecompare")
                                && paths.len() == 1
                            {
                                let _ = tx.send(crate::Msg::HashFile(
                                    paths[0].clone(),
                                    entry.verb == "filecompare",
                                ));
                                break;
                            }
                            if matches!(entry.verb.as_str(), "openas" | "openwith")
                                && paths.len() == 1
                                && paths[0].is_file()
                            {
                                let _ = tx.send(crate::Msg::ChooseApp(paths[0].clone()));
                                break;
                            }
                            if !entry.child.is_invalid() {
                                expand(&menu, entry);
                                stack.push((entry.child, entry.label.clone()));
                            } else if entry.id >= FIRST_TERMINAL {
                                return Ok(TerminalKind::CHOICES
                                    .get(entry.id - FIRST_TERMINAL)
                                    .map(|p| p.0));
                            } else {
                                // PowerRename can return E_FAIL after it has already opened.
                                // Never retry a shell verb. Check for a newly created tool window.
                                let rename = entry.label == "PowerRename";
                                let window = || unsafe {
                                    FindWindowW(None, windows::core::w!("PowerRename")).ok()
                                };
                                let before = if rename { window() } else { None };
                                if let Err(error) = invoke(&menu, entry.id, owner, &folder) {
                                    if !rename || error.code() != E_FAIL {
                                        return Err(error);
                                    }
                                    let opened = (0..30).any(|_| {
                                        if window().is_some_and(|h| Some(h) != before) {
                                            return true;
                                        }
                                        std::thread::sleep(std::time::Duration::from_millis(100));
                                        false
                                    });
                                    if !opened {
                                        return Err(error);
                                    }
                                }
                                break;
                            }
                        }
                    }
                }
                Ok(None)
            })?;
            if let Some(kind) = terminal {
                kind.launch(&folder)?;
            }
            Ok(())
        };
        crate::Msg::Shell(run())
    });
    Channel { pages, pick }
}
#[cfg(feature = "capture")]
pub(crate) fn sample() -> Channel {
    let (pick, _) = mpsc::channel();
    let (output, pages) = mpsc::channel();
    let _ = sta(|| {
        let menu = selection(&[std::env::current_dir().unwrap().join("Sample.txt")])?;
        let popup = build(&menu)?;
        let (_, rows) = snapshot(&menu, popup.0)?;
        let _ = output.send(Page {
            rows,
            title: "More options".into(),
            depth: 0,
        });
        Ok(())
    });
    Channel { pages, pick }
}
#[test]
fn shell_captions_preserve_literal_ampersands() {
    assert_eq!(caption("&Edit && inspect\tCtrl+E"), "Edit & inspect");
}
#[test]
fn build_registered_menu_without_invoking() {
    let path = std::env::temp_dir().join(format!("roam-menu-{}.txt", std::process::id()));
    std::fs::File::create_new(&path).unwrap();
    let result = sta(|| {
        let menu = selection(std::slice::from_ref(&path))?;
        let popup = build(&menu)?;
        let (entries, rows) = snapshot(&menu, popup.0)?;
        assert_eq!(entries.len(), rows.len());
        assert_eq!(rows.last().unwrap().label, "Windows Terminal");
        assert!(rows
            .iter()
            .any(|r| r.enabled && !r.child && !r.label.is_empty() && r.glyph != "\u{e756}"));
        Ok(rows.len())
    });
    std::fs::remove_file(path).unwrap();
    assert!(result.unwrap() > 4);
}

#[test]
#[ignore = "Requires Word, PowerToys and local shell extensions. Does not approve any changes."]
fn registered_document_actions() {
    use crate::Msg;
    let dir = std::env::temp_dir();
    let file = dir.join(format!("Roam menu test {}.docx", std::process::id()));
    std::fs::File::create_new(&file).unwrap();
    let timeout = std::time::Duration::from_secs(12);
    for name in [
        "Afdrukken",
        "Take Ownership",
        "Calculate Hash",
        "Compare file hash",
        "Open with",
        "Give access to",
    ] {
        let (tx, rx) = mpsc::channel();
        let ch = start(
            vec![file.clone()],
            dir.clone(),
            egui::Context::default(),
            tx,
        );
        let page = ch.pages.recv_timeout(timeout).unwrap();
        for action in ["PowerRename", "What's using this file?"] {
            assert!(
                page.rows
                    .iter()
                    .any(|r| r.enabled && !r.child && r.label == action),
                "{action}"
            );
        }
        let i = page
            .rows
            .iter()
            .position(|r| r.enabled && r.label.eq_ignore_ascii_case(name))
            .expect(name);
        ch.pick.send(Pick::Item(i)).unwrap();
        if name == "Give access to" {
            let child = ch.pages.recv_timeout(timeout).unwrap();
            assert!(child
                .rows
                .iter()
                .any(|r| r.enabled && r.label.starts_with("Specific people")));
            assert!(child
                .rows
                .iter()
                .any(|r| r.enabled && r.label == "Remove access"));
            drop(ch);
        } else {
            if name == "Open with" {
                let child = ch.pages.recv_timeout(timeout).unwrap();
                let i = child
                    .rows
                    .iter()
                    .position(|r| r.enabled && r.label == "Choose another app")
                    .unwrap();
                ch.pick.send(Pick::Item(i)).unwrap();
            }
            match rx.recv_timeout(timeout).unwrap() {
                Msg::ChooseApp(path) => {
                    assert_eq!(name, "Open with");
                    assert_eq!(path, file);
                }
                Msg::ReviewPrint(paths, _) => {
                    assert_eq!(name, "Afdrukken");
                    assert_eq!(paths, std::slice::from_ref(&file));
                }
                Msg::ReviewOwner(path) => {
                    assert_eq!(name, "Take Ownership");
                    assert_eq!(path, file);
                }
                Msg::HashFile(path, compare) => {
                    assert_eq!(
                        name,
                        if compare {
                            "Compare file hash"
                        } else {
                            "Calculate Hash"
                        }
                    );
                    assert_eq!(path, file);
                }
                _ => panic!("Unexpected route for {name}"),
            }
        }
        assert!(matches!(rx.recv_timeout(timeout), Ok(Msg::Shell(Ok(())))));
    }
    std::fs::remove_file(file).unwrap();
}

#[test]
#[ignore = "Opens PowerToys windows on a disposable file. Run interactively."]
fn launch_powertoys_on_fixture() {
    let dir = std::env::temp_dir();
    let file = dir.join(format!(
        "MonkeyRoam PowerToys test {}.txt",
        std::process::id()
    ));
    std::fs::File::create_new(&file).unwrap();
    let timeout = std::time::Duration::from_secs(12);
    let mut failures = Vec::new();
    for name in ["What's using this file?", "PowerRename"] {
        let (tx, rx) = mpsc::channel();
        let ch = start(
            vec![file.clone()],
            dir.clone(),
            egui::Context::default(),
            tx,
        );
        let page = ch.pages.recv_timeout(timeout).unwrap();
        let i = page
            .rows
            .iter()
            .position(|r| r.enabled && !r.child && r.label == name)
            .expect(name);
        ch.pick.send(Pick::Item(i)).unwrap();
        match rx.recv_timeout(timeout).unwrap() {
            crate::Msg::Shell(Err(e)) => failures.push((name, e)),
            crate::Msg::Shell(Ok(())) => {}
            _ => panic!("Unexpected route for {name}"),
        }
    }
    std::thread::sleep(std::time::Duration::from_secs(5));
    std::fs::remove_file(file).unwrap();
    assert!(failures.is_empty(), "{failures:?}");
}
