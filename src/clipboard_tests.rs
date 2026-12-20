// SPDX-License-Identifier: MPL-2.0
//! Explicit opt-in only. This test replaces the desktop clipboard.
use super::*;
use windows::{
    core::w,
    Win32::{
        Foundation::HWND,
        System::DataExchange::*,
        UI::{
            Input::KeyboardAndMouse::{GetActiveWindow, SetActiveWindow},
            WindowsAndMessaging::*,
        },
    },
};
struct Owner(HWND);
impl Drop for Owner {
    fn drop(&mut self) {
        unsafe {
            for _ in 0..10 {
                if OpenClipboard(self.0).is_ok() {
                    if GetClipboardOwner().ok() == Some(self.0) {
                        let _ = EmptyClipboard();
                    }
                    let _ = CloseClipboard();
                    break;
                }
                thread::sleep(std::time::Duration::from_millis(10));
            }
            let _ = DestroyWindow(self.0);
        }
    }
}
#[test]
#[ignore = "Replaces desktop clipboard, requires explicit opt-in"]
fn live_cut_paste() {
    assert_eq!(
        std::env::var("ORBIT_REPLACE_CLIPBOARD").as_deref(),
        Ok("yes"),
        "Run separately only when the clipboard is disposable"
    );
    let owner = unsafe {
        let hwnd = CreateWindowExW(
            Default::default(),
            w!("STATIC"),
            w!("Orbit test"),
            WS_POPUP,
            -30000,
            -30000,
            1,
            1,
            None,
            None,
            None,
            None,
        )
        .unwrap();
        let _ = SetActiveWindow(hwnd);
        assert_eq!(GetActiveWindow(), hwnd);
        Owner(hwnd)
    };
    let dir = std::env::temp_dir().join(format!(
        "Orbit-clip-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir(&dir).unwrap();
    let src = dir.join("src");
    let dst = dir.join("dst");
    fs::create_dir(&src).unwrap();
    fs::create_dir(&dst).unwrap();
    let file = "東京 résumé.txt";
    fs::write(src.join(file), b"original").unwrap();
    let ctx = Context::default();
    let mut app = App::start(&ctx, vec![HOME.into()], true);
    let wait = |app: &mut App| {
        let start = Instant::now();
        while app.navigation.clip_pending {
            // The async clipboard worker may synchronously notify the previous
            // owner (including this very HWND). Keep dispatching like winit.
            unsafe {
                let mut message = MSG::default();
                while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                    let _ = TranslateMessage(&message);
                    DispatchMessageW(&message);
                }
            }
            app.process(&ctx);
            assert!(start.elapsed() < std::time::Duration::from_secs(5));
            thread::sleep(std::time::Duration::from_millis(5));
        }
    };
    for replaced in [true, false] {
        app.tabs[0].arrive(src.clone(), Nav::Open, list(&src).unwrap());
        app.tabs[0].selected.insert(0);
        app.act(Action::Cut, &ctx);
        wait(&mut app);
        assert_eq!(unsafe { GetClipboardOwner() }.ok(), Some(owner.0));
        assert!(app.cut.is_some(), "{}", app.notice);
        assert_eq!(shell::paste_paths().unwrap(), [src.join(file)]);
        if replaced {
            shell::copy_paths(&[src.join(file)]).unwrap();
        }
        app.tabs[0].arrive(dst.clone(), Nav::Open, list(&dst).unwrap());
        app.act(Action::Paste, &ctx);
        wait(&mut app);
        let Some(Change::Transfer(paths, to, mode, _)) =
            app.dialog.as_ref().and_then(|d| d.op.as_ref())
        else {
            panic!("{}", app.notice)
        };
        assert_eq!(paths, &[src.join(file)]);
        assert_eq!(to, &dst);
        assert_eq!(*mode, if replaced { Mode::Copy } else { Mode::Move });
        if replaced {
            app.dialog = None;
            assert_eq!(unsafe { GetClipboardOwner() }.ok(), Some(owner.0));
            continue;
        }
        app.confirm(&ctx);
        let start = Instant::now();
        while app.transferring() {
            assert!(start.elapsed().as_secs() < 10);
            app.process(&ctx);
            thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(!src.join(file).exists());
        assert_eq!(fs::read(dst.join(file)).unwrap(), b"original");
    }
    fs::remove_file(dst.join(file)).unwrap();
    for p in [src, dst, dir] {
        fs::remove_dir(p).unwrap();
    }
}
