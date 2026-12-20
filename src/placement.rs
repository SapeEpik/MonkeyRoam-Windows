// SPDX-License-Identifier: MPL-2.0
//! Windows saves the normal bounds in workspace pixels even when maximized.
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use serde::{Deserialize, Serialize};
use windows::Win32::{
    Foundation::{HWND, RECT},
    Graphics::Gdi::{MonitorFromRect, MONITOR_DEFAULTTONULL},
    UI::WindowsAndMessaging::*,
};

#[derive(Serialize, Deserialize)]
struct Bounds {
    left: i32,
    top: i32,
    width: i32,
    height: i32,
    maximized: bool,
}
impl Bounds {
    fn rect(&self) -> Option<RECT> {
        if !(500..=32768).contains(&self.width) || !(300..=32768).contains(&self.height) {
            return None;
        }
        Some(RECT {
            left: self.left,
            top: self.top,
            right: self.left.checked_add(self.width)?,
            bottom: self.top.checked_add(self.height)?,
        })
    }
}
fn file() -> std::path::PathBuf {
    crate::model::state().with_file_name("window.json")
}
pub(super) fn save(window: isize) {
    if window == 0 {
        return;
    }
    let mut p = WINDOWPLACEMENT {
        length: std::mem::size_of::<WINDOWPLACEMENT>() as u32,
        ..Default::default()
    };
    if unsafe { GetWindowPlacement(HWND(window as *mut _), &mut p) }.is_err() {
        return;
    }
    let r = p.rcNormalPosition;
    let bounds = Bounds {
        left: r.left,
        top: r.top,
        width: r.right.saturating_sub(r.left),
        height: r.bottom.saturating_sub(r.top),
        maximized: p.showCmd == SW_SHOWMAXIMIZED.0 as u32
            || p.flags.0 & WPF_RESTORETOMAXIMIZED.0 != 0,
    };
    if bounds.rect().is_some() {
        let _ = crate::journal::atomic(&file(), &bounds);
    }
}
pub(super) fn restore(cc: &eframe::CreationContext<'_>) {
    let Ok(handle) = cc.window_handle() else {
        return;
    };
    let RawWindowHandle::Win32(win) = handle.as_raw() else {
        return;
    };
    let Some(bounds) = std::fs::read(file())
        .ok()
        .and_then(|b| serde_json::from_slice::<Bounds>(&b).ok())
    else {
        return;
    };
    let Some(r) = bounds.rect() else { return };
    // Require a reachable titlebar if a monitor was disconnected.
    let caption = RECT {
        left: r.left + 64,
        right: r.right - 64,
        bottom: r.top + 32,
        ..r
    };
    unsafe {
        if MonitorFromRect(&caption, MONITOR_DEFAULTTONULL).0.is_null() {
            return;
        }
        let p = WINDOWPLACEMENT {
            length: std::mem::size_of::<WINDOWPLACEMENT>() as u32,
            rcNormalPosition: r,
            showCmd: if bounds.maximized {
                SW_SHOWMAXIMIZED
            } else {
                SW_SHOWNORMAL
            }
            .0 as u32,
            ..Default::default()
        };
        let _ = SetWindowPlacement(HWND(win.hwnd.get() as *mut _), &p);
    }
}
#[test]
fn rejects_overflow_and_keeps_left_monitor() {
    let mut b = Bounds {
        left: -1900,
        top: 0,
        width: 1500,
        height: 900,
        maximized: false,
    };
    assert_eq!(b.rect().unwrap().right, -400);
    b.left = i32::MAX;
    assert!(b.rect().is_none());
    b.width = -1;
    assert!(b.rect().is_none());
}
