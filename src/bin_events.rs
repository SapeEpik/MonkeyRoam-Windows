// SPDX-License-Identifier: MPL-2.0
//! Listen to Windows Shell changes for the Recycle Bin namespace.
//! Never dereference notification data. Refresh from the trusted Shell folder.
use eframe::egui;
use egui::Context;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use windows::{
    core::w,
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, WPARAM},
        System::Com::{CoInitializeEx, CoTaskMemFree, CoUninitialize, COINIT_APARTMENTTHREADED},
        UI::{Shell::*, WindowsAndMessaging::*},
    },
};
const CHANGED: u32 = WM_APP + 47;

#[derive(Default)]
struct Signal {
    stop: AtomicBool,
    changed: AtomicBool,
}
impl Signal {
    fn notify(&self, ctx: &Context) {
        if !self.changed.swap(true, Ordering::AcqRel) {
            ctx.request_repaint();
        }
    }
}
pub(super) struct Listener(Arc<Signal>);
impl Listener {
    pub fn start(ctx: &Context) -> Self {
        let signal = Arc::new(Signal::default());
        let state = signal.clone();
        let ctx = ctx.clone();
        // Keep the existing signature probe even on machines where registration fails.
        let _ = std::thread::Builder::new()
            .name("Recycle Bin notifications".into())
            .spawn(move || unsafe {
                if CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok() {
                    let _ = listen(&state, &ctx);
                    CoUninitialize();
                }
            });
        Self(signal)
    }
    pub fn take(&self) -> bool {
        self.0.changed.swap(false, Ordering::AcqRel)
    }
}
impl Drop for Listener {
    fn drop(&mut self) {
        self.0.stop.store(true, Ordering::Release);
    }
}
unsafe extern "system" fn receive(
    hwnd: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
    _: usize,
    data: usize,
) -> LRESULT {
    if msg == CHANGED {
        // This window is owned by listen(). The subclass is removed before the
        // borrowed pair leaves scope. Delivery is serialized on the same thread.
        let (signal, ctx) = &*(data as *const (&Signal, &Context));
        signal.notify(ctx);
        return LRESULT(0);
    }
    DefSubclassProc(hwnd, msg, w, l)
}
unsafe fn listen(signal: &Signal, ctx: &Context) -> windows::core::Result<()> {
    let hwnd = CreateWindowExW(
        Default::default(),
        w!("STATIC"),
        w!("MonkeyRoam recycle notifications"),
        Default::default(),
        0,
        0,
        0,
        0,
        HWND_MESSAGE,
        None,
        None,
        None,
    )?;
    let data = (signal, ctx);
    let result = (|| -> windows::core::Result<()> {
        SetWindowSubclass(hwnd, Some(receive), 1, std::ptr::from_ref(&data) as usize).ok()?;
        if SetTimer(hwnd, 1, 1000, None) == 0 {
            return Err(windows::core::Error::from_win32());
        }
        let pidl = SHGetSpecialFolderLocation(None, CSIDL_BITBUCKET as i32)?;
        let entry = SHChangeNotifyEntry {
            pidl,
            fRecursive: true.into(),
        };
        let id = SHChangeNotifyRegister(
            hwnd,
            SHCNRF_ShellLevel | SHCNRF_InterruptLevel | SHCNRF_NewDelivery,
            SHCNE_ALLEVENTS.0 as i32,
            CHANGED,
            1,
            &entry,
        );
        if id != 0 {
            signal.notify(ctx);
            let mut msg = MSG::default();
            while !signal.stop.load(Ordering::Acquire) && GetMessageW(&mut msg, None, 0, 0).0 > 0 {
                DispatchMessageW(&msg);
            }
            let _ = SHChangeNotifyDeregister(id);
        }
        CoTaskMemFree(Some(pidl.cast()));
        Ok(())
    })();
    let _ = KillTimer(hwnd, 1);
    let _ = RemoveWindowSubclass(hwnd, Some(receive), 1);
    let _ = DestroyWindow(hwnd);
    result
}

#[test]
fn same_size_replacements_coalesce_and_rearm() {
    let ctx = Context::default();
    let listener = Listener(Arc::default());
    listener.0.notify(&ctx);
    listener.0.notify(&ctx);
    assert!(listener.take());
    assert!(!listener.take());
    listener.0.notify(&ctx);
    assert!(listener.take());
}

#[test]
#[ignore = "interactive Windows shell notification check"]
fn live_bin_namespace_refresh() {
    use std::time::{Duration, Instant};
    let listener = Listener::start(&Context::default());
    let wait = || {
        let start = Instant::now();
        while !listener.take() {
            assert!(
                start.elapsed() < Duration::from_secs(5),
                "No Recycle Bin notification"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    };
    wait();
    // Invalidate the virtual folder. No files are created, moved or deleted.
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok().unwrap();
        let pidl = SHGetSpecialFolderLocation(None, CSIDL_BITBUCKET as i32).unwrap();
        SHChangeNotify(
            SHCNE_UPDATEDIR,
            SHCNF_IDLIST | SHCNF_FLUSHNOWAIT,
            Some(pidl.cast()),
            None,
        );
        CoTaskMemFree(Some(pidl.cast()));
        CoUninitialize();
    }
    wait();
}
