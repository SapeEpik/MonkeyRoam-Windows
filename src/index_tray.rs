// SPDX-License-Identifier: MPL-2.0
//! Windows notification area, owned exclusively by the per-user worker.
use super::*;
use windows::{
    core::{w, HSTRING, PCWSTR},
    Win32::{
        Foundation::{HWND, POINT},
        System::LibraryLoader::GetModuleHandleW,
        UI::{Shell::*, WindowsAndMessaging::*},
    },
};
const TRAY: u32 = WM_APP + 82;
const SEARCH: usize = 1;
const LOCATIONS: usize = 2;
const PAUSE: usize = 3;
const REBUILD: usize = 4;
const STARTUP: usize = 5;
const STOP: usize = 6;

fn action(dir: &Path, id: usize) -> io::Result<()> {
    let mut cfg = worker::Settings::read(dir)?;
    if !cfg.enabled {
        return Ok(());
    }
    match id {
        SEARCH | LOCATIONS => {
            std::process::Command::new(std::env::current_exe()?)
                .arg(if id == SEARCH {
                    "--index-search"
                } else {
                    "--index-locations"
                })
                .spawn()?;
            return Ok(());
        }
        PAUSE => cfg.paused = !cfg.paused,
        REBUILD => {
            cfg.rebuild = cfg.rebuild.wrapping_add(1);
            cfg.paused = false;
        }
        STARTUP => return startup::set(!startup::enabled()),
        STOP => {
            startup::set(false)?;
            cfg.enabled = false;
            cfg.paused = false;
        }
        _ => return Ok(()),
    }
    cfg.save(dir)
}

unsafe fn menu(hwnd: HWND, paused: bool, status: &str) -> windows::core::Result<usize> {
    let popup = CreatePopupMenu()?;
    let result = (|| {
        populate(popup, paused, status)?;
        show_menu(popup, hwnd)
    })();
    let _ = DestroyMenu(popup);
    result
}
unsafe fn populate(popup: HMENU, paused: bool, status: &str) -> windows::core::Result<()> {
    AppendMenuW(popup, MF_GRAYED, 0, &HSTRING::from(status))?;
    AppendMenuW(popup, MF_SEPARATOR, 0, None)?;
    AppendMenuW(popup, MF_STRING, SEARCH, w!("Search files"))?;
    AppendMenuW(popup, MF_STRING, LOCATIONS, w!("Index locations…"))?;
    AppendMenuW(popup, MF_SEPARATOR, 0, None)?;
    AppendMenuW(
        popup,
        MF_STRING,
        PAUSE,
        if paused {
            w!("Resume indexing")
        } else {
            w!("Pause indexing")
        },
    )?;
    AppendMenuW(popup, MF_STRING, REBUILD, w!("Rebuild index"))?;
    AppendMenuW(
        popup,
        if crate::STORE_BUILD {
            MF_GRAYED
        } else if startup::enabled() {
            MF_CHECKED
        } else {
            MF_STRING
        },
        STARTUP,
        w!("Start with Windows"),
    )?;
    AppendMenuW(popup, MF_SEPARATOR, 0, None)?;
    AppendMenuW(
        popup,
        MF_STRING,
        STOP,
        if crate::STORE_BUILD {
            w!("Stop indexer")
        } else {
            w!("Stop indexer and disable startup")
        },
    )?;
    Ok(())
}
unsafe fn show_menu(popup: HMENU, hwnd: HWND) -> windows::core::Result<usize> {
    let mut pt = POINT::default();
    GetCursorPos(&mut pt)?;
    let _ = SetForegroundWindow(hwnd);
    let id = TrackPopupMenu(
        popup,
        TPM_RETURNCMD | TPM_RIGHTBUTTON,
        pt.x,
        pt.y,
        0,
        hwnd,
        None,
    )
    .0;
    let _ = PostMessageW(hwnd, WM_NULL, None, None);
    Ok(id as usize)
}
#[derive(Default)]
pub(super) struct Tray {
    status: Arc<Mutex<String>>,
    done: Arc<AtomicBool>,
    handle: Option<thread::JoinHandle<()>>,
}
impl Tray {
    pub fn start() -> Self {
        let mut tray = Self::default();
        if cfg!(test) {
            return tray;
        }
        let status = tray.status.clone();
        let done = tray.done.clone();
        tray.handle = Some(thread::spawn(move || unsafe {
            let _ = run_icon(&done, &status);
        }));
        tray
    }
    pub fn update(&self, sources: impl Iterator<Item = Arc<Shared>>, paused: bool) {
        let (mut count, mut offline, mut scanning) = (0, 0, false);
        for s in sources {
            let Ok(st) = s.status.try_lock() else { return };
            if st.offline {
                offline += 1;
                continue;
            }
            scanning |= st.scanning;
            let Ok(db) = s.data.try_read() else { return };
            count += db.count;
        }
        let state = if paused {
            "Paused"
        } else if scanning {
            "Indexing"
        } else {
            "Indexed"
        };
        let mut label = format!("MonkeyRoam · {state} · {count} items");
        if offline > 0 {
            label.push_str(&format!(" · {offline} unavailable"))
        }
        *self.status.lock().unwrap() = label;
    }
}
impl Drop for Tray {
    fn drop(&mut self) {
        self.done.store(true, Relaxed);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}
unsafe fn run_icon(done: &AtomicBool, status: &Mutex<String>) -> windows::core::Result<()> {
    let module = GetModuleHandleW(None)?;
    let icon = LoadIconW(module, PCWSTR(std::ptr::without_provenance(1)))?;
    let hwnd = CreateWindowExW(
        WS_EX_TOOLWINDOW,
        w!("STATIC"),
        w!("MonkeyRoam Indexer"),
        WS_POPUP,
        0,
        0,
        0,
        0,
        None,
        None,
        module,
        None,
    )?;
    let mut data = NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: 1,
        uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
        uCallbackMessage: TRAY,
        hIcon: icon,
        ..Default::default()
    };
    let mut last = String::new();
    let mut refresh = 0;
    let mut msg = MSG::default();
    if SetTimer(hwnd, 1, 500, None) == 0 {
        let _ = DestroyWindow(hwnd);
        return Err(windows::core::Error::from_win32());
    }
    while !done.load(Relaxed) {
        if refresh == 0 {
            let label = status.lock().unwrap().clone();
            let label = if label.is_empty() {
                "MonkeyRoam · Starting indexer".to_string()
            } else {
                label
            };
            data.szTip.fill(0);
            for (c, u) in data.szTip.iter_mut().zip(label.encode_utf16()) {
                *c = u;
            }
            if !Shell_NotifyIconW(NIM_MODIFY, &data).as_bool() {
                let _ = Shell_NotifyIconW(NIM_ADD, &data);
            }
            last = label;
            refresh = 10;
        }
        if GetMessageW(&mut msg, None, 0, 0).0 <= 0 {
            break;
        }
        if msg.message == WM_TIMER {
            refresh -= 1;
            if *status.lock().unwrap() != last {
                refresh = 0
            }
        } else if msg.message == TRAY && msg.wParam.0 == 1 {
            let id = match msg.lParam.0 as u32 {
                WM_LBUTTONUP => SEARCH,
                WM_RBUTTONUP | WM_CONTEXTMENU => {
                    let Ok(cfg) = worker::Settings::read(&worker::base()) else {
                        continue;
                    };
                    menu(hwnd, cfg.paused, &last).unwrap_or_default()
                }
                _ => continue,
            };
            if id != 0 {
                if let Err(e) = action(&worker::base(), id) {
                    MessageBoxW(
                        hwnd,
                        &HSTRING::from(e.to_string()),
                        w!("MonkeyRoam Indexer"),
                        MB_OK | MB_ICONERROR,
                    );
                }
            }
        } else {
            DispatchMessageW(&msg);
        }
    }
    let _ = Shell_NotifyIconW(NIM_DELETE, &data);
    let _ = KillTimer(hwnd, 1);
    let _ = DestroyWindow(hwnd);
    Ok(())
}

#[cfg(test)]
pub(super) fn visible(pid: u32) -> bool {
    unsafe {
        let mut prev = HWND::default();
        while let Ok(hwnd) = FindWindowExW(None, prev, w!("STATIC"), w!("MonkeyRoam Indexer")) {
            let mut owner = 0;
            GetWindowThreadProcessId(hwnd, Some(&mut owner));
            if owner == pid {
                let id = NOTIFYICONIDENTIFIER {
                    cbSize: std::mem::size_of::<NOTIFYICONIDENTIFIER>() as u32,
                    hWnd: hwnd,
                    uID: 1,
                    ..Default::default()
                };
                return Shell_NotifyIconGetRect(&id).is_ok();
            }
            prev = hwnd;
        }
        false
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn native_tray_commands() {
        for paused in [true, false] {
            unsafe {
                let popup = CreatePopupMenu().unwrap();
                populate(popup, paused, "MonkeyRoam · 3 items").unwrap();
                assert_eq!(GetMenuItemCount(popup), 10);
                for (pos, id) in [
                    (2, SEARCH),
                    (3, LOCATIONS),
                    (5, PAUSE),
                    (6, REBUILD),
                    (7, STARTUP),
                    (9, STOP),
                ] {
                    assert_eq!(GetMenuItemID(popup, pos) as usize, id);
                }
                let mut buf = [0; 64];
                let n = GetMenuStringW(popup, PAUSE as u32, Some(&mut buf), MF_BYCOMMAND);
                assert_eq!(
                    String::from_utf16_lossy(&buf[..n as usize]),
                    if paused {
                        "Resume indexing"
                    } else {
                        "Pause indexing"
                    }
                );
                DestroyMenu(popup).unwrap();
            }
        }
        let tmp = std::env::temp_dir().join(format!("Orbit tray {}", std::process::id()));
        let cfg = worker::Settings {
            roots: vec![tmp.clone()],
            enabled: true,
            ..Default::default()
        };
        cfg.save(&tmp).unwrap();
        action(&tmp, PAUSE).unwrap();
        assert!(worker::Settings::read(&tmp).unwrap().paused);
        action(&tmp, PAUSE).unwrap();
        assert_eq!(worker::Settings::read(&tmp).unwrap(), cfg);
        action(&tmp, PAUSE).unwrap();
        action(&tmp, REBUILD).unwrap();
        let after = worker::Settings::read(&tmp).unwrap();
        assert!(!after.paused);
        assert_eq!(after.rebuild, 1);
        assert_eq!(after.roots, cfg.roots);
        fs::remove_file(tmp.join("settings.json")).unwrap();
        fs::remove_dir(tmp).unwrap();
    }
}
