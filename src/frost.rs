// SPDX-License-Identifier: MPL-2.0
//! Windows compositor blur. Never read or cache the user's desktop.
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows::{
    core::w,
    Win32::{
        Foundation::HWND,
        System::{
            LibraryLoader::{GetModuleHandleW, GetProcAddress},
            Registry::*,
        },
    },
};

#[derive(Default)]
pub(crate) struct Frost {
    applied: Option<(isize, bool)>,
    pub active: bool,
    pub allowed: bool,
}

impl Frost {
    pub fn refresh_policy(&mut self) {
        let mut enabled = 0u32;
        let mut size = 4;
        let status = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"),
                w!("EnableTransparency"),
                RRF_RT_REG_DWORD,
                None,
                Some((&mut enabled as *mut u32).cast()),
                Some(&mut size),
            )
        };
        self.allowed = status.is_ok() && enabled == 1;
    }

    pub fn sync(&mut self, frame: &eframe::Frame, requested: bool) {
        let Ok(handle) = frame.window_handle() else {
            self.active = false;
            self.applied = None;
            return;
        };
        let RawWindowHandle::Win32(win) = handle.as_raw() else {
            return;
        };
        let wanted = requested && self.allowed;
        let key = (win.hwnd.get(), wanted);
        if self.applied == Some(key) {
            return;
        }
        self.applied = Some(key);
        self.active = set_blur(HWND(win.hwnd.get() as *mut _), wanted) && wanted;
    }
}

// The Windows 10 accent API is optional. Resolve it at runtime and keep the
// full opaque background whenever the compositor rejects the request.
fn set_blur(window: HWND, enable: bool) -> bool {
    #[repr(C)]
    struct Policy {
        state: i32,
        flags: u32,
        color: u32,
        animation: u32,
    }
    #[repr(C)]
    struct Data {
        attribute: i32,
        policy: *mut Policy,
        bytes: usize,
    }
    type Set = unsafe extern "system" fn(HWND, *mut Data) -> i32;
    const WCA_ACCENT_POLICY: i32 = 19;
    const ACCENT_ENABLE_ACRYLICBLURBEHIND: i32 = 4;
    let mut policy = Policy {
        state: if enable {
            ACCENT_ENABLE_ACRYLICBLURBEHIND
        } else {
            0
        },
        flags: 0,
        color: 0x10000000,
        animation: 0,
    };
    let mut data = Data {
        attribute: WCA_ACCENT_POLICY,
        policy: &mut policy,
        bytes: std::mem::size_of::<Policy>(),
    };
    // SAFETY: user32 is loaded for the lifetime of the window. Both repr(C)
    // structures are alive throughout this synchronous call on the UI thread.
    // Replace the empty blur region that winit installs for transparent windows.
    #[link(name = "dwmapi")]
    extern "system" {
        fn DwmEnableBlurBehindWindow(w: HWND, params: *const Blur) -> i32;
    }
    #[repr(C)]
    struct Blur {
        flags: u32,
        enabled: i32,
        region: isize,
        max: i32,
    }
    unsafe {
        DwmEnableBlurBehindWindow(
            window,
            &Blur {
                flags: 3,
                enabled: i32::from(enable),
                region: 0,
                max: 0,
            },
        );
        let Ok(module) = GetModuleHandleW(w!("user32.dll")) else {
            return false;
        };
        let Some(proc) = GetProcAddress(module, windows::core::s!("SetWindowCompositionAttribute"))
        else {
            return false;
        };
        let apply: Set = std::mem::transmute(proc);
        apply(window, &mut data) != 0
    }
}
