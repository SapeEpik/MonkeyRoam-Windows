// SPDX-License-Identifier: MPL-2.0
use std::{
    ffi::OsString,
    os::windows::ffi::{OsStrExt, OsStringExt},
    path::{Path, PathBuf},
};
use windows::{
    core::PCWSTR,
    Win32::{
        Foundation::*,
        Storage::FileSystem::*,
        System::{Com::*, DataExchange::*, Memory::*},
        UI::{Input::KeyboardAndMouse::GetActiveWindow, Shell::*, WindowsAndMessaging::*},
    },
};
#[path = "associations.rs"]
pub(crate) mod associations;
#[path = "shell_more.rs"]
pub(crate) mod more;
fn wide(p: &Path) -> Vec<u16> {
    p.as_os_str().encode_wide().chain([0]).collect()
}
pub fn can_run_admin(path: &Path) -> bool {
    path.is_absolute()
        && path
            .extension()
            .and_then(|v| v.to_str())
            .is_some_and(|ext| {
                ["exe", "com", "bat", "cmd", "lnk"]
                    .iter()
                    .any(|v| ext.eq_ignore_ascii_case(v))
            })
}

pub fn run_admin(path: &Path) -> Result<(), String> {
    if !can_run_admin(path) || !path.is_file() {
        return Err("Select an application or executable shortcut.".into());
    }
    let file = wide(path);
    let mut launch = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI,
        lpVerb: windows::core::w!("runas"),
        lpFile: PCWSTR(file.as_ptr()),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    // Ask Windows for the registered elevation verb. No command line or
    // fallback to an ordinary launch if the user declines.
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED)
            .ok()
            .map_err(|e| e.to_string())?;
        let result = ShellExecuteExW(&mut launch);
        CoUninitialize();
        result.map_err(|e| {
            if e.code() == windows::core::HRESULT::from_win32(ERROR_CANCELLED.0) {
                "Administrator request cancelled.".to_owned()
            } else {
                format!("Windows could not run this item as administrator. {e}")
            }
        })
    }
}
#[test]
fn administrator_menu_targets() {
    for p in [
        r"C:\a & b.EXE",
        r"C:\test.cmd",
        r"C:\a.lnk",
        r"C:\test.BAT",
        r"C:\test.com",
    ] {
        assert!(can_run_admin(Path::new(p)));
    }
    for p in [
        r"C:\x.exe.txt",
        r"C:\folder",
        r"C:\a.url",
        "app.exe",
        r"C:\x.pdf",
    ] {
        assert!(!can_run_admin(Path::new(p)));
    }
}
pub fn open(p: &Path) -> Result<(), String> {
    let file = wide(p);
    let result = unsafe {
        ShellExecuteW(
            None,
            PCWSTR::null(),
            PCWSTR(file.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
    if result.0 as usize <= 32 {
        Err("Windows couldn't open this file.".into())
    } else {
        Ok(())
    }
}
/// Run on a dedicated STA. Pass a shell item directly, never a command string.
pub fn item(path: &Path, properties: bool) -> Result<(), String> {
    let file = wide(path);
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED)
            .ok()
            .map_err(|e| e.to_string())?;
        let result = if properties {
            SHObjectProperties(None, SHOP_FILEPATH, PCWSTR(file.as_ptr()), PCWSTR::null())
                .as_bool()
                .then_some(())
                .ok_or_else(|| "Windows properties unavailable for this item.".to_owned())
        } else {
            let pidl = ILCreateFromPathW(PCWSTR(file.as_ptr()));
            if pidl.is_null() {
                Err("Windows could not locate this item.".into())
            } else {
                let result = SHOpenFolderAndSelectItems(pidl, None, 0).map_err(|e| e.to_string());
                CoTaskMemFree(Some(pidl.cast()));
                result
            }
        };
        CoUninitialize();
        result
    }
}
pub(crate) fn known(id: &windows::core::GUID) -> Option<PathBuf> {
    unsafe {
        let p = SHGetKnownFolderPath(id, KF_FLAG_DONT_VERIFY, None).ok()?;
        let path = PathBuf::from(OsString::from_wide(p.as_wide()));
        CoTaskMemFree(Some(p.0.cast()));
        path.is_absolute().then_some(path)
    }
}
pub fn favorites() -> Vec<(&'static str, PathBuf)> {
    [
        ("Desktop", FOLDERID_Desktop),
        ("Downloads", FOLDERID_Downloads),
        ("Documents", FOLDERID_Documents),
        ("Pictures", FOLDERID_Pictures),
        ("Music", FOLDERID_Music),
        ("Videos", FOLDERID_Videos),
        ("Profile", FOLDERID_Profile),
    ]
    .into_iter()
    .filter_map(|(name, id)| Some((name, known(&id)?)))
    .collect()
}
pub type Drive = (PathBuf, bool, Option<(u64, u64)>, String);
fn drive_name(kind: u32, label: &str) -> String {
    match label.trim() {
        "" => match kind {
            2 => "Removable",
            3 => "Local Disk",
            4 => "Network",
            5 => "Optical",
            6 => "RAM Disk",
            _ => "Volume",
        }
        .into(),
        name => name.to_owned(),
    }
}
#[test]
fn drive_names_preserve_labels_and_fallback() {
    assert_eq!(drive_name(3, "Studio Δ"), "Studio Δ");
    assert_eq!(drive_name(3, " "), "Local Disk");
    assert_eq!(drive_name(4, ""), "Network");
    let drives = drives();
    assert!(drives.iter().any(|d| d.2.is_some()));
    assert!(drives.iter().all(|d| !d.3.is_empty()));
}
pub fn drives() -> Vec<Drive> {
    let bits = unsafe { GetLogicalDrives() };
    (0..26)
        .filter(|i| bits & (1 << i) != 0)
        .map(|i| {
            let p = PathBuf::from(format!("{}:\\", (b'A' + i) as char));
            let s = wide(&p);
            let root = PCWSTR(s.as_ptr());
            let kind = unsafe { GetDriveTypeW(root) };
            let (mut free, mut total) = (0, 0);
            let size = if kind == 3
                && unsafe { GetDiskFreeSpaceExW(root, Some(&mut free), Some(&mut total), None) }
                    .is_ok()
            {
                Some((free, total))
            } else {
                None
            };
            let mut buf = [0u16; 261];
            // Avoid waking disconnected mappings and empty optical drives.
            let name = if matches!(kind, 2 | 3 | 6)
                && unsafe { GetVolumeInformationW(root, Some(&mut buf), None, None, None, None) }
                    .is_ok()
            {
                String::from_utf16_lossy(buf.split(|v| *v == 0).next().unwrap_or_default())
            } else {
                String::new()
            };
            (p, kind == 4, size, drive_name(kind, &name))
        })
        .collect()
}
pub fn recycle(paths: &[PathBuf]) -> Result<(), String> {
    // Called on a dedicated worker with its own single-threaded COM apartment.
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED)
            .ok()
            .map_err(|e| e.to_string())?;
        let result = (|| -> windows::core::Result<bool> {
            let op: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_INPROC_SERVER)?;
            op.SetOperationFlags(FOFX_RECYCLEONDELETE | FOF_ALLOWUNDO | FOF_WANTNUKEWARNING)?;
            for path in paths {
                let s = wide(path);
                let item: IShellItem = SHCreateItemFromParsingName(PCWSTR(s.as_ptr()), None)?;
                op.DeleteItem(&item, None)?;
            }
            op.PerformOperations()?;
            Ok(op.GetAnyOperationsAborted()?.as_bool())
        })();
        CoUninitialize();
        if result.map_err(|e| e.to_string())? {
            Err("Recycle operation cancelled.".into())
        } else {
            Ok(())
        }
    }
}
struct Clip;
impl Drop for Clip {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseClipboard();
        }
    }
}
pub(crate) fn clipboard_owner() -> isize {
    unsafe { GetActiveWindow().0 as isize }
}
fn acquire(owner: isize) -> Result<Clip, String> {
    for _ in 0..5 {
        if unsafe { OpenClipboard(HWND(owner as _)) }.is_ok() {
            return Ok(Clip);
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    Err("Clipboard busy. Try again.".into())
}
const HDROP_FORMAT: u32 = 15;
pub(crate) fn encode(paths: &[PathBuf]) -> Vec<u16> {
    // DROPFILES header, byte offset 20, fWide = TRUE.
    let mut data = vec![20, 0, 0, 0, 0, 0, 0, 0, 1, 0];
    for p in paths {
        data.extend(wide(p));
    }
    data.push(0);
    data
}
#[cfg(test)]
pub fn copy_paths(paths: &[PathBuf]) -> Result<(), String> {
    write_paths(paths, clipboard_owner(), clipboard_sequence()).map(|_| ())
}
pub fn write_paths(paths: &[PathBuf], owner: isize, expected: u32) -> Result<u32, String> {
    if paths.is_empty() {
        return Err("Select files first.".into());
    }
    let data = encode(paths);
    let _clip = acquire(owner)?;
    if clipboard_sequence() != expected {
        return Err("Clipboard changed. Copy again.".into());
    }
    unsafe {
        let mem = GlobalAlloc(GMEM_MOVEABLE, data.len() * 2).map_err(|e| e.to_string())?;
        let raw = GlobalLock(mem);
        if raw.is_null() {
            let _ = GlobalFree(mem);
            return Err("Clipboard allocation failed.".into());
        }
        std::ptr::copy_nonoverlapping(data.as_ptr(), raw.cast(), data.len());
        let _ = GlobalUnlock(mem);
        // Once accepted, Windows owns the movable allocation.
        if let Err(e) = EmptyClipboard().and_then(|_| SetClipboardData(HDROP_FORMAT, HANDLE(mem.0)))
        {
            let _ = GlobalFree(mem);
            return Err(e.to_string());
        }
    }
    Ok(clipboard_sequence())
}
pub(crate) fn has_files() -> bool {
    // Query only the advertised format. Read the actual paths at activation.
    unsafe { IsClipboardFormatAvailable(HDROP_FORMAT).is_ok() }
}
pub fn paste_paths() -> Result<Vec<PathBuf>, String> {
    let _clip = acquire(0)?;
    unsafe {
        let h = HDROP(
            GetClipboardData(HDROP_FORMAT)
                .map_err(|_| "Copy files first.")?
                .0,
        );
        let n = DragQueryFileW(h, u32::MAX, None);
        (0..n)
            .map(|i| {
                let len = DragQueryFileW(h, i, None);
                let mut buf = vec![0; len as usize + 1];
                if len == 0 || DragQueryFileW(h, i, Some(&mut buf)) != len {
                    return Err("Invalid clipboard path.".to_string());
                }
                Ok(PathBuf::from(OsString::from_wide(&buf[..len as usize])))
            })
            .collect()
    }
}
#[test]
fn clipboard_layout() {
    let data = encode(&[PathBuf::from("a"), PathBuf::from("東京")]);
    assert_eq!(data[8], 1);
    assert_eq!(&data[10..], &[97, 0, 26481, 20140, 0, 0]);
}
pub fn clipboard_sequence() -> u32 {
    unsafe { GetClipboardSequenceNumber() }
}

// Windows creates the taskbar button after the first frame. Bind lazily on
// the window thread and leave transfers usable when Explorer is unavailable.
#[derive(Default)]
pub struct TaskProgress {
    bar: Option<ITaskbarList3>,
    last: Option<(u64, u64, bool)>,
}
impl TaskProgress {
    pub fn update(&mut self, frame: &eframe::Frame, control: Option<&crate::Control>) {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        use std::sync::atomic::Ordering::Relaxed;
        let next = control.map(|c| {
            let size = c.total_bytes.load(Relaxed);
            let (done, total) = if size == 0 {
                (c.done.load(Relaxed), c.total.load(Relaxed))
            } else {
                (c.bytes.load(Relaxed), size)
            };
            (done.min(total), total, c.paused.load(Relaxed))
        });
        if next == self.last {
            return;
        }
        let Ok(handle) = frame.window_handle() else {
            return;
        };
        let RawWindowHandle::Win32(win) = handle.as_raw() else {
            return;
        };
        let hwnd = HWND(win.hwnd.get() as *mut _);
        unsafe {
            if self.bar.is_none() {
                let Ok(bar) =
                    CoCreateInstance::<_, ITaskbarList3>(&TaskbarList, None, CLSCTX_INPROC_SERVER)
                else {
                    return;
                };
                if bar.HrInit().is_err() {
                    return;
                }
                self.bar = Some(bar);
            }
            let Some(bar) = &self.bar else { return };
            let state = match next {
                None => TBPF_NOPROGRESS,
                Some((_, _, true)) => TBPF_PAUSED,
                Some((_, 0, _)) => TBPF_INDETERMINATE,
                _ => TBPF_NORMAL,
            };
            if bar.SetProgressState(hwnd, state).is_err() {
                self.bar = None;
                return;
            }
            if let Some((n, total, _)) = next {
                if total > 0 && bar.SetProgressValue(hwnd, n, total).is_err() {
                    self.bar = None;
                    return;
                }
            }
            self.last = next;
        }
    }
}
