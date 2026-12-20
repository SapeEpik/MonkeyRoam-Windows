// SPDX-License-Identifier: MPL-2.0
//! Windows Shell file exchange. The window backend supplies CF_HDROP on input.
//! All outgoing Shell objects stay on the OLE apartment of the window thread.
use super::*;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::os::windows::ffi::OsStrExt;
use windows::{
    core::PCWSTR,
    Win32::{
        Foundation::{HWND, POINT, RECT},
        Graphics::Gdi::ScreenToClient,
        System::{Com::*, Ole::*},
        UI::{Input::KeyboardAndMouse::*, Shell::*, WindowsAndMessaging::*},
    },
};

struct Item(*mut Common::ITEMIDLIST);
impl Drop for Item {
    fn drop(&mut self) {
        unsafe { CoTaskMemFree(Some(self.0.cast())) }
    }
}
struct Apartment;
impl Apartment {
    fn enter() -> windows::core::Result<Self> {
        unsafe { OleInitialize(None)? };
        Ok(Self)
    }
}
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { OleUninitialize() }
    }
}
fn shell_files(files: &[PathBuf]) -> windows::core::Result<IDataObject> {
    use windows::Win32::Foundation::E_INVALIDARG;
    if files.is_empty() {
        return Err(E_INVALIDARG.into());
    }
    let mut items = Vec::with_capacity(files.len());
    for file in files {
        if !file.is_absolute() || file.file_name().is_none() {
            return Err(E_INVALIDARG.into());
        }
        let mut name: Vec<u16> = file.as_os_str().encode_wide().collect();
        if name.contains(&0) {
            return Err(E_INVALIDARG.into());
        }
        name.push(0);
        let mut item = Item(std::ptr::null_mut());
        unsafe {
            SHParseDisplayName(PCWSTR(name.as_ptr()), None, &mut item.0, 0, None)?;
        }
        items.push(item);
    }
    let ids: Vec<_> = items.iter().map(|p| p.0.cast_const()).collect();
    unsafe { SHCreateShellItemArrayFromIDLists(&ids)?.BindToHandler(None, &BHID_DataObject) }
}
fn outside(hwnd: HWND) -> bool {
    unsafe {
        let mut pt = POINT::default();
        let mut rect = RECT::default();
        if GetCursorPos(&mut pt).is_err()
            || GetClientRect(hwnd, &mut rect).is_err()
            || !ScreenToClient(hwnd, &mut pt).as_bool()
        {
            return false;
        }
        pt.x < 0 || pt.y < 0 || pt.x >= rect.right || pt.y >= rect.bottom
    }
}
fn pressed() -> bool {
    unsafe {
        GetAsyncKeyState(if GetSystemMetrics(SM_SWAPBUTTON) != 0 {
            VK_RBUTTON.0
        } else {
            VK_LBUTTON.0
        } as i32)
            < 0
    }
}
fn export(
    hwnd: HWND,
    files: &[PathBuf],
    moving: bool,
    temporary: bool,
) -> windows::core::Result<DROPEFFECT> {
    let _ole = Apartment::enter()?;
    let data = shell_files(files)?;
    // The target may take ownership of the transfer after Drop. Let the
    // shell negotiate async extraction, keeping the drag loop on its STA.
    use windows::core::Interface;
    if let Ok(async_data) = data.cast::<IDataObjectAsyncCapability>() {
        unsafe {
            let _ = async_data.SetAsyncMode(!temporary);
        }
    }
    if !pressed() {
        return Ok(DROPEFFECT_NONE);
    }
    let allowed = if moving {
        DROPEFFECT_COPY | DROPEFFECT_MOVE
    } else {
        DROPEFFECT_COPY
    };
    unsafe {
        let _ = ReleaseCapture();
        SHDoDragDrop(hwnd, &data, None, allowed)
    }
}
#[derive(Default)]
pub(super) struct Bridge {
    pub(super) window: isize,
    reset: bool,
}
impl Bridge {
    pub(super) fn input(&mut self, ctx: &Context, raw: &mut egui::RawInput) {
        if raw.viewport_id != egui::ViewportId::ROOT {
            return;
        }
        if std::mem::take(&mut self.reset) {
            // OLE consumes button-up (including cancellation). Clear egui's drag latch.
            raw.events.insert(0, Event::PointerGone);
            raw.events.insert(
                0,
                Event::PointerButton {
                    pos: egui::pos2(-10., -10.),
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: Default::default(),
                },
            );
        }
        if self.window == 0 || (raw.hovered_files.is_empty() && raw.dropped_files.is_empty()) {
            return;
        }
        // OLE owns the pointer during DragOver, so ordinary mouse-move messages stop.
        let mut point = POINT::default();
        unsafe {
            if GetCursorPos(&mut point).is_ok()
                && ScreenToClient(HWND(self.window as *mut _), &mut point).as_bool()
            {
                let scale = ctx.pixels_per_point();
                raw.events.push(Event::PointerMoved(egui::pos2(
                    point.x as f32 / scale,
                    point.y as f32 / scale,
                )));
            }
        }
        if !raw.hovered_files.is_empty() {
            ctx.request_repaint_after(std::time::Duration::from_millis(16));
        }
    }
}
impl App {
    pub(super) fn windows_drag(&mut self, ctx: &Context, frame: &eframe::Frame) {
        let Ok(handle) = frame.window_handle() else {
            return;
        };
        let RawWindowHandle::Win32(win) = handle.as_raw() else {
            return;
        };
        self.bridge.window = win.hwnd.get();
        let hwnd = HWND(self.bridge.window as *mut _);
        if self.archive.active() && self.archive.dragging() {
            ctx.request_repaint_after(std::time::Duration::from_millis(16));
            if outside(hwnd) && pressed() && !ctx.input(|i| i.key_pressed(Key::Escape)) {
                if let Some(files) = self.archive.take_drag() {
                    self.bridge.reset = true;
                    let result = export(hwnd, &files, false, true);
                    self.archive.export_result(
                        result
                            .map(|v| v != DROPEFFECT_NONE)
                            .map_err(|e| e.to_string()),
                    );
                    ctx.request_repaint();
                }
            }
            return;
        }
        if self.drag.is_none() {
            return;
        }
        ctx.request_repaint_after(std::time::Duration::from_millis(16));
        if !outside(hwnd) || !pressed() || ctx.input(|i| i.key_pressed(Key::Escape) || !i.focused) {
            return;
        }
        let Some((from, files)) = self.drag.take() else {
            return;
        };
        let Some(tab) = self.tabs.get(from) else {
            return;
        };
        if tab.paths() != files || self.active_operations() {
            self.notice = "Selection changed or another operation is active.".into();
            return;
        }
        let moving =
            ctx.input(|i| i.modifiers.shift && !i.modifiers.ctrl) && !desktop::shared_selected(tab);
        self.bridge.reset = true;
        self.notice = match export(hwnd, &files, moving, false) {
            Ok(DROPEFFECT_NONE) => "Drag cancelled.".into(),
            Ok(DROPEFFECT_MOVE) => "Move accepted by Windows.".into(),
            Ok(_) => "Files handed to Windows.".into(),
            Err(e) => format!("Could not drag these files. {e}"),
        };
        ctx.request_repaint();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn shell_folder_accepts_a_real_copy() {
        use windows::Win32::{
            Foundation::POINTL,
            System::SystemServices::{MK_CONTROL, MK_LBUTTON},
        };
        let _ole = Apartment::enter().unwrap();
        let dir = std::env::temp_dir().join(format!("Orbit shell drop {}", unsafe {
            CoCreateGuid().unwrap().to_u128()
        }));
        let dest = dir.join("Destination");
        fs::create_dir_all(&dest).unwrap();
        let source = dir.join("Example Ω.txt");
        fs::write(&source, b"from orbit").unwrap();
        let files = shell_files(std::slice::from_ref(&source)).unwrap();
        unsafe {
            let item: IShellItem =
                SHCreateItemFromParsingName(PCWSTR(crate::deployment::wide(&dest).as_ptr()), None)
                    .unwrap();
            let target: IDropTarget = item.BindToHandler(None, &BHID_SFUIObject).unwrap();
            let mut effect = DROPEFFECT_COPY;
            target
                .DragEnter(
                    &files,
                    MK_CONTROL | MK_LBUTTON,
                    POINTL::default(),
                    &mut effect,
                )
                .unwrap();
            assert_eq!(effect, DROPEFFECT_COPY);
            target
                .Drop(&files, MK_CONTROL, POINTL::default(), &mut effect)
                .unwrap();
        }
        let copied = dest.join("Example Ω.txt");
        assert_eq!(fs::read(&copied).unwrap(), fs::read(&source).unwrap());
        drop(files);
        fs::remove_file(copied).unwrap();
        fs::remove_file(source).unwrap();
        fs::remove_dir(dest).unwrap();
        fs::remove_dir(dir).unwrap();
    }
    #[test]
    fn shell_roundtrip() {
        use std::os::windows::ffi::OsStringExt;
        let _ole = Apartment::enter().unwrap();
        assert!(shell_files(&[]).is_err());
        assert!(shell_files(&["relative".into()]).is_err());
        let dir = std::env::temp_dir().join(format!("Orbit OLE {}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let sub = dir.join("Sub folder");
        fs::create_dir(&sub).unwrap();
        let a = dir.join("音楽 résumé.txt");
        let b = sub.join("2.txt");
        fs::write(&a, b"first").unwrap();
        fs::write(&b, b"second").unwrap();
        for paths in [
            vec![a.clone()],
            vec![a.clone(), sub.clone()],
            vec![a.clone(), b.clone()],
        ] {
            let object = shell_files(&paths).unwrap();
            let fmt = FORMATETC {
                cfFormat: CF_HDROP.0,
                dwAspect: DVASPECT_CONTENT.0,
                lindex: -1,
                tymed: TYMED_HGLOBAL.0 as u32,
                ..Default::default()
            };
            unsafe {
                let mut medium = object.GetData(&fmt).unwrap();
                let drop = HDROP(medium.u.hGlobal.0);
                let got: Vec<PathBuf> = (0..DragQueryFileW(drop, u32::MAX, None))
                    .map(|i| {
                        let mut name = vec![0; DragQueryFileW(drop, i, None) as usize + 1];
                        let n = DragQueryFileW(drop, i, Some(&mut name));
                        std::ffi::OsString::from_wide(&name[..n as usize]).into()
                    })
                    .collect();
                ReleaseStgMedium(&mut medium);
                assert_eq!(
                    got.iter()
                        .map(|p| fs::canonicalize(p).unwrap())
                        .collect::<Vec<_>>(),
                    paths
                        .iter()
                        .map(|p| fs::canonicalize(p).unwrap())
                        .collect::<Vec<_>>()
                );
            }
        }
        fs::remove_file(a).unwrap();
        fs::remove_file(b).unwrap();
        fs::remove_dir(sub).unwrap();
        fs::remove_dir(dir).unwrap();
    }
}
