// SPDX-License-Identifier: MPL-2.0
#![windows_subsystem = "windows"]
#[path = "../src/deployment.rs"]
mod deployment;
#[allow(dead_code)]
#[path = "../src/signing.rs"]
mod signing;
#[path = "../src/trust.rs"]
mod trust;
use deployment::*;
use std::{
    fs,
    io::{self, Write},
    path::Path,
};
use windows::{
    core::{Interface, PCWSTR},
    Win32::{
        System::{Com::*, Registry::*},
        UI::Shell::*,
    },
};
static APP: &[u8] = include_bytes!(env!("ORBIT_EMBEDDED_EXE"));

fn register(path: &Path, key: &str) -> io::Result<()> {
    let k = wide(Path::new(key));
    let mut h = HKEY::default();
    let mut state = REG_CREATE_KEY_DISPOSITION::default();
    unsafe {
        RegCreateKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(k.as_ptr()),
            0,
            None,
            REG_OPTION_NON_VOLATILE,
            KEY_SET_VALUE,
            None,
            &mut h,
            Some(&mut state),
        )
        .ok()?;
        if state != REG_CREATED_NEW_KEY {
            let _ = RegCloseKey(h);
            return Err(io::Error::other(
                "MonkeyRoam is already registered. Use Settings to update it.",
            ));
        }
        let result = (|| -> io::Result<()> {
            let exe = path
                .to_str()
                .ok_or_else(|| io::Error::other("Unsupported install path"))?;
            let command = format!("\"{exe}\" --uninstall");
            for (name, value) in [
                ("DisplayName", "MonkeyRoam"),
                ("Publisher", "Terminal Monkey"),
                ("DisplayIcon", exe),
                ("UninstallString", command.as_str()),
            ] {
                let n = wide(Path::new(name));
                let data = wide(Path::new(value));
                let bytes = std::slice::from_raw_parts(data.as_ptr().cast(), data.len() * 2);
                RegSetValueExW(h, PCWSTR(n.as_ptr()), 0, REG_SZ, Some(bytes)).ok()?;
            }
            Ok(())
        })();
        let _ = RegCloseKey(h);
        if result.is_err() {
            let _ = unregister(key);
        }
        result
    }
}
fn shortcut(path: &Path, link: &Path) -> io::Result<()> {
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
        let result = (|| -> io::Result<()> {
            let object: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
            object.SetPath(PCWSTR(wide(path).as_ptr()))?;
            let save: IPersistFile = object.cast()?;
            let tmp =
                link.with_file_name(format!("MonkeyRoam-{:032x}.lnk", CoCreateGuid()?.to_u128()));
            save.Save(PCWSTR(wide(&tmp).as_ptr()), true)?;
            let result = fs::hard_link(&tmp, link);
            let _ = fs::remove_file(tmp);
            result
        })();
        CoUninitialize();
        result
    }
}
fn install(path: &Path, link: &Path, key: &str, bytes: &[u8]) -> io::Result<()> {
    if link.try_exists()? || path.try_exists()? {
        return Err(io::Error::other("MonkeyRoam or its shortcut already exists. Update in Settings or move the existing copy first."));
    }
    fs::create_dir_all(path.parent().unwrap())?;
    let mut file = fs::File::create_new(path)?;
    let written = file.write_all(bytes).and_then(|_| file.sync_all());
    drop(file);
    let result = written.and_then(|_| shortcut(path, link)).and_then(|_| {
        let result = register(path, key);
        if result.is_err() {
            let _ = fs::remove_file(link);
        }
        result
    });
    if result.is_err() {
        let _ = fs::remove_file(path);
    }
    result
}
fn run() -> Result<(), String> {
    let path = exe()?;
    let shortcut = link()?;
    if APP.is_empty() {
        return Err("Setup was built without a payload.".into());
    }
    if !ask(&format!("Install MonkeyRoam {} for your account?\n\n{}\n\nSetup will add a Start menu shortcut. Your existing preferences will be kept.",env!("CARGO_PKG_VERSION"),path.display()),true){return Ok(())}
    install(&path, &shortcut, KEY, APP).map_err(|e| e.to_string())?;
    trust::manage(true);
    if ask("MonkeyRoam is installed. Open it now?", true) {
        std::process::Command::new(path)
            .spawn()
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}
fn main() {
    if trust::handle_request() {
        return;
    }
    if let Err(e) = run() {
        ask(&e, false);
        std::process::exit(1)
    }
}

#[test]
fn isolated_setup_and_existing_file_protection() {
    let id = unsafe { CoCreateGuid().unwrap().to_u128() };
    let base = std::env::temp_dir().join(format!("MonkeyRoam setup {id}"));
    let key = format!(r"Software\MonkeyRoamSetupTest{id}");
    let path = base.join("MonkeyRoam.exe");
    let link = base.join("MonkeyRoam.lnk");
    let data = if APP.is_empty() {
        b"fixture".as_slice()
    } else {
        APP
    };
    install(&path, &link, &key, data).unwrap();
    assert_eq!(fs::read(&path).unwrap(), data);
    assert!(fs::metadata(&link).unwrap().len() > 0);
    assert!(install(&path, &link, &key, b"collision").is_err());
    fs::remove_file(&link).unwrap();
    fs::remove_file(&path).unwrap();
    assert!(install(&path, &link, &key, b"collision").is_err());
    assert!(!path.exists() && !link.exists());
    unregister(&key).unwrap();
    fs::remove_dir(base).unwrap();
}
