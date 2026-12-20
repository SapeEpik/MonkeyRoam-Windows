// SPDX-License-Identifier: MPL-2.0
//! Windows integration tests. No real clipboard reads or writes are performed.
use crate::{egui, list, shell, transfer, App, Change, Mode, Nav, Policy, Tab, HOME};
use std::ffi::c_void;
use std::fs::{self, File, OpenOptions};
use std::io;
use std::os::windows::{fs::OpenOptionsExt, io::AsRawHandle};
use std::path::PathBuf;

struct Fixture(PathBuf);
impl Fixture {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "Orbit-Windows-{name}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[link(name = "advapi32")]
unsafe extern "system" {
    fn GetKernelObjectSecurity(
        handle: *mut c_void,
        info: u32,
        descriptor: *mut c_void,
        size: u32,
        required: *mut u32,
    ) -> i32;
    fn SetKernelObjectSecurity(handle: *mut c_void, info: u32, descriptor: *const c_void) -> i32;
    fn ConvertStringSecurityDescriptorToSecurityDescriptorW(
        text: *const u16,
        revision: u32,
        descriptor: *mut *mut c_void,
        size: *mut u32,
    ) -> i32;
}
#[link(name = "kernel32")]
unsafe extern "system" {
    fn LocalFree(handle: *mut c_void) -> *mut c_void;
}
const DACL: u32 = 4;
struct RestoreAcl(File, Vec<u32>);
impl Drop for RestoreAcl {
    fn drop(&mut self) {
        // The same handle remains open with WRITE_DAC throughout the test.
        let restored = unsafe {
            SetKernelObjectSecurity(self.0.as_raw_handle(), DACL, self.1.as_ptr().cast())
        };
        if restored == 0 && !std::thread::panicking() {
            panic!("failed to restore DACL: {}", io::Error::last_os_error());
        }
    }
}
#[test]
fn denied_directory_blocks_listing_and_copy_then_restores_access() {
    let root = Fixture::new("acl");
    let dest = root.0.join("restricted");
    fs::create_dir(&dest).unwrap();
    let source = root.0.join("sentinel.txt");
    fs::write(&source, b"unchanged").unwrap();
    let handle = OpenOptions::new()
        .access_mode(0x60000) // READ_CONTROL | WRITE_DAC
        .custom_flags(0x02200000) // BACKUP_SEMANTICS | OPEN_REPARSE_POINT
        .open(&dest)
        .unwrap();
    let raw = handle.as_raw_handle();
    let mut required = 0;
    // Query size, then save an aligned self-relative security descriptor.
    unsafe {
        GetKernelObjectSecurity(raw, DACL, std::ptr::null_mut(), 0, &mut required);
    }
    assert!(required > 0);
    let mut saved = vec![0u32; required.div_ceil(4) as usize];
    assert_ne!(
        unsafe {
            GetKernelObjectSecurity(
                raw,
                DACL,
                saved.as_mut_ptr().cast(),
                required,
                &mut required,
            )
        },
        0
    );
    let restore = RestoreAcl(handle, saved);
    // Non-inheriting deny for FILE_LIST_DIRECTORY, FILE_ADD_FILE and
    // FILE_ADD_SUBDIRECTORY on this empty disposable folder only.
    let sddl: Vec<u16> = "D:(D;;0x7;;;WD)\0".encode_utf16().collect();
    let mut sd = std::ptr::null_mut();
    assert_ne!(
        unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                sddl.as_ptr(),
                1,
                &mut sd,
                std::ptr::null_mut(),
            )
        },
        0
    );
    let applied = unsafe { SetKernelObjectSecurity(raw, DACL, sd) };
    unsafe {
        LocalFree(sd);
    }
    assert_ne!(applied, 0);
    assert_eq!(
        crate::index::check_list(&dest).unwrap_err().kind(),
        io::ErrorKind::PermissionDenied
    );
    assert_eq!(
        list(&dest).err().unwrap().kind(),
        io::ErrorKind::PermissionDenied
    );
    let report = transfer::run(
        std::slice::from_ref(&source),
        &dest,
        Policy::Fail,
        Mode::Copy,
        &Default::default(),
    );
    assert_eq!(report.completed, 0);
    assert!(!report.errors.is_empty());
    assert_eq!(fs::read(&source).unwrap(), b"unchanged");
    drop(restore);
    assert_eq!(fs::read_dir(&dest).unwrap().count(), 0);
    fs::write(dest.join("restored"), b"ok").unwrap();
    assert_eq!(list(&dest).unwrap().len(), 1);
}

fn frame(app: &mut App, ctx: &egui::Context, paths: &[PathBuf], escape: bool) {
    let mut raw = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(1440., 900.),
        )),
        dropped_files: paths
            .iter()
            .map(|p| egui::DroppedFile {
                path: Some(p.clone()),
                ..Default::default()
            })
            .collect(),
        ..Default::default()
    };
    raw.events
        .push(egui::Event::PointerMoved(egui::pos2(1160., 440.)));
    if escape {
        raw.events.push(egui::Event::Key {
            key: egui::Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Default::default(),
        });
    }
    let _ = ctx.run(raw, |ctx| app.draw(ctx));
}

#[test]
fn drop_targets_hovered_pane_and_escape_prevents_writes() {
    let root = Fixture::new("drop");
    let left = root.0.join("left");
    let right = root.0.join("right");
    fs::create_dir(&left).unwrap();
    fs::create_dir(&right).unwrap();
    let data = vec![left.join("東京.txt"), left.join("Résumé 📄.txt")];
    for path in &data {
        fs::write(path, b"unaltered").unwrap();
    }
    let ctx = egui::Context::default();
    crate::view::theme(&ctx);
    let mut app = App::start(&ctx, vec![HOME.into()], true);
    frame(&mut app, &ctx, &[], false);
    frame(&mut app, &ctx, &data, false);
    assert!(
        app.dialog.is_none() && app.jobs.is_empty(),
        "Home must reject file drops"
    );
    app.tabs[0].arrive(left.clone(), Nav::Open, list(&left).unwrap());
    app.tabs.push(Tab::new(right.clone()));
    app.tabs[1].arrive(right.clone(), Nav::Initial, list(&right).unwrap());
    app.panes = vec![0, 1];
    frame(&mut app, &ctx, &[], false);
    frame(&mut app, &ctx, &data, false);
    assert_eq!(app.active, 1);
    let Some(Change::Transfer(paths, dest, Mode::Copy, Policy::Fail)) =
        app.dialog.as_ref().and_then(|d| d.op.as_ref())
    else {
        panic!("expected a copy confirmation")
    };
    assert_eq!(paths, &data);
    assert_eq!(dest, &right);
    assert!(app.jobs.is_empty());
    frame(&mut app, &ctx, &[], true);
    assert!(app.dialog.is_none() && app.jobs.is_empty());
    assert_eq!(fs::read_dir(right).unwrap().count(), 0);
    for path in data {
        assert_eq!(fs::read(path).unwrap(), b"unaltered");
    }
}

#[test]
fn private_hdrop_roundtrip_uses_native_shell_decoder() {
    use std::os::windows::ffi::OsStringExt;
    use windows::Win32::{
        Foundation::GlobalFree,
        System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE},
        UI::Shell::{DragQueryFileW, HDROP},
    };
    let root = Fixture::new("hdrop");
    let paths = [
        root.0.join("empty space.txt"),
        root.0.join("東京 📁"),
        root.0.join("é".repeat(220)),
    ];
    let encoded = shell::encode(&paths);
    // A private movable HGLOBAL is the same payload Shell receives from
    // CF_HDROP. Never open, clear, read, or replace a desktop clipboard.
    unsafe {
        let mem = GlobalAlloc(GMEM_MOVEABLE, encoded.len() * 2).unwrap();
        let data = GlobalLock(mem);
        if data.is_null() {
            let _ = GlobalFree(mem);
            panic!("GlobalLock failed");
        }
        std::ptr::copy_nonoverlapping(encoded.as_ptr(), data.cast(), encoded.len());
        let _ = GlobalUnlock(mem);
        let h = HDROP(mem.0);
        let count = DragQueryFileW(h, u32::MAX, None);
        let mut decoded = Vec::new();
        for i in 0..count.min(paths.len() as u32) {
            let mut buf = vec![0; encoded.len()];
            let n = DragQueryFileW(h, i, Some(&mut buf));
            decoded.push(PathBuf::from(std::ffi::OsString::from_wide(
                &buf[..n as usize],
            )));
        }
        let _ = GlobalFree(mem);
        assert_eq!(count as usize, paths.len());
        assert_eq!(decoded, paths);
    }
}

/// A real, interrupted loopback stream drives a test-only source mirror.
/// This exercises Orbit's preflight-to-execution race and retry path, not SMB.
/// No network interface, share, firewall or existing drive mapping is changed.
#[test]
#[ignore = "opt in to a local TCP disconnect and recovery test"]
fn loopback_disconnect_between_roots_then_retry() -> io::Result<()> {
    use std::io::{Read, Write};
    use std::net::{Ipv4Addr, Shutdown, TcpListener, TcpStream};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;
    use std::time::Duration;

    let root = Fixture::new("loopback");
    let dest = root.0.join("dest");
    fs::create_dir(&dest)?;
    let first = root.0.join("first");
    let mirror = root.0.join("remote");
    let parked = root.0.join("unavailable");
    fs::write(&first, b"committed root")?;
    let payload: Vec<u8> = (0..8192).map(|i| (i % 251) as u8).collect();
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
    let timeout = Duration::from_secs(3);
    let connect = || -> io::Result<(TcpStream, TcpStream)> {
        let receiver = TcpStream::connect_timeout(&listener.local_addr()?, timeout)?;
        let (sender, peer) = listener.accept()?;
        assert_eq!(peer, receiver.local_addr()?);
        receiver.set_read_timeout(Some(timeout))?;
        sender.set_write_timeout(Some(timeout))?;
        Ok((sender, receiver))
    };

    // Seed a complete mirror for preflight, then interrupt the next read
    // inside Orbit's actual post-publication checkpoint.
    let (mut server, mut client) = connect()?;
    server.write_all(&payload)?;
    let mut buffer = vec![0; payload.len()];
    client.read_exact(&mut buffer)?;
    assert_eq!(buffer, payload);
    fs::write(&mirror, &buffer)?;
    let disconnected = Arc::new(AtomicBool::new(false));
    let observed = Arc::clone(&disconnected);
    let sources = [first, mirror.clone()];
    let control = transfer::Control {
        checkpoint: Some(Box::new(move |report| {
            assert_eq!(report.completed, 1);
            let mut reader = &client;
            let mut writer = &server;
            writer.write_all(b"partial")?;
            server.shutdown(Shutdown::Write)?;
            let mut block = [0; 512];
            let failure = reader.read_exact(&mut block).unwrap_err();
            assert_eq!(failure.kind(), io::ErrorKind::UnexpectedEof);
            // Model a disappearing source without changing any system shares.
            fs::rename(&mirror, &parked)?;
            observed.store(true, Ordering::SeqCst);
            Ok(())
        })),
        ..Default::default()
    };
    let failed = transfer::run(&sources, &dest, Policy::Fail, Mode::Copy, &control);
    assert!(disconnected.load(Ordering::SeqCst));
    assert_eq!(failed.completed, 1);
    assert_eq!(failed.errors.len(), 1);
    assert_eq!(failed.retry, &sources[1..]);
    assert_eq!(fs::read(dest.join("first"))?, b"committed root");
    assert_eq!(fs::read_dir(&dest)?.count(), 1, "partial output leaked");
    drop(control);

    let (mut server, mut client) = connect()?;
    server.write_all(&payload)?;
    server.shutdown(Shutdown::Write)?;
    buffer.clear();
    client.read_to_end(&mut buffer)?;
    assert_eq!(buffer, payload);
    assert_eq!(fs::read(root.0.join("unavailable"))?, payload);
    fs::write(&sources[1], buffer)?;
    let retry = transfer::run(
        &failed.retry,
        &dest,
        Policy::Fail,
        Mode::Copy,
        &Default::default(),
    );
    assert_eq!(retry.completed, 1);
    assert!(retry.errors.is_empty() && retry.retry.is_empty());
    assert_eq!(fs::read(dest.join("first"))?, b"committed root");
    assert_eq!(fs::read(dest.join("remote"))?, payload);
    assert_eq!(fs::read_dir(dest)?.count(), 2);
    Ok(())
}
