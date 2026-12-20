// SPDX-License-Identifier: MPL-2.0
//! Shared per-user installation paths and Windows registration.
use std::{
    ffi::OsString,
    os::windows::ffi::{OsStrExt, OsStringExt},
    path::{Path, PathBuf},
};
use windows::{
    core::{w, GUID, PCWSTR},
    Win32::{
        System::{Com::CoTaskMemFree, Registry::*},
        UI::{Shell::*, WindowsAndMessaging::*},
    },
};
pub const KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\SapeEpik.Orbit";
pub fn wide(p: &Path) -> Vec<u16> {
    p.as_os_str().encode_wide().chain([0]).collect()
}
fn known(g: &GUID) -> Result<PathBuf, String> {
    unsafe {
        let raw = SHGetKnownFolderPath(g, KF_FLAG_DEFAULT, None).map_err(|e| e.to_string())?;
        let p = OsString::from_wide(raw.as_wide());
        CoTaskMemFree(Some(raw.0.cast()));
        Ok(PathBuf::from(p))
    }
}
pub fn exe() -> Result<PathBuf, String> {
    Ok(known(&FOLDERID_LocalAppData)?.join(r"Programs\Orbit\Orbit.exe"))
}
pub fn link() -> Result<PathBuf, String> {
    Ok(known(&FOLDERID_Programs)?.join("Orbit.lnk"))
}
pub fn ask(text: &str, confirm: bool) -> bool {
    let s = wide(Path::new(text));
    unsafe {
        MessageBoxW(
            None,
            PCWSTR(s.as_ptr()),
            w!("Orbit"),
            if confirm {
                MB_YESNO | MB_ICONQUESTION | MB_DEFBUTTON2
            } else {
                MB_OK | MB_ICONINFORMATION
            },
        ) == IDYES
    }
}
pub fn unregister(key: &str) -> Result<(), String> {
    let k = wide(Path::new(key));
    unsafe {
        RegDeleteKeyW(HKEY_CURRENT_USER, PCWSTR(k.as_ptr()))
            .ok()
            .map_err(|e| e.to_string())
    }
}
