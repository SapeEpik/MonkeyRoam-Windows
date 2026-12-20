// SPDX-License-Identifier: MPL-2.0
//! The Startup shortcut belongs to the interactive Windows user.
use super::*;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use windows::{
    core::{w, Interface, PCWSTR},
    Win32::{System::Com::*, UI::Shell::*},
};

fn path() -> io::Result<PathBuf> {
    unsafe {
        let p = SHGetKnownFolderPath(&FOLDERID_Startup, KF_FLAG_DEFAULT, None)
            .map_err(io::Error::other)?;
        let folder = PathBuf::from(std::ffi::OsString::from_wide(p.as_wide()));
        CoTaskMemFree(Some(p.0.cast()));
        let legacy = folder.join("Orbit Indexer.lnk");
        Ok(if legacy.try_exists()? {
            legacy
        } else {
            folder.join("MonkeyRoam Indexer.lnk")
        })
    }
}
pub(super) fn enabled() -> bool {
    !crate::STORE_BUILD && path().is_ok_and(|p| p.is_file())
}

fn change(file: PathBuf, exe: PathBuf, on: bool) -> io::Result<()> {
    thread::spawn(move || unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED)
            .ok()
            .map_err(io::Error::other)?;
        let result = (|| -> io::Result<()> {
            let wide = |p: &Path| p.as_os_str().encode_wide().chain([0]).collect::<Vec<_>>();
            let name = wide(&file);
            let make = || {
                CoCreateInstance::<_, IShellLinkW>(&ShellLink, None, CLSCTX_INPROC_SERVER)
                    .map_err(io::Error::other)
            };
            if file.try_exists()? {
                let old = make()?;
                let saved: IPersistFile = old.cast().map_err(io::Error::other)?;
                saved
                    .Load(PCWSTR(name.as_ptr()), STGM_READ)
                    .map_err(io::Error::other)?;
                let mut args = [0u16; 256];
                let mut description = [0u16; 256];
                old.GetArguments(&mut args).map_err(io::Error::other)?;
                old.GetDescription(&mut description)
                    .map_err(io::Error::other)?;
                let value = |v: &[u16]| {
                    String::from_utf16_lossy(v.split(|x| *x == 0).next().unwrap_or_default())
                };
                if value(&args) != "--index-worker"
                    || !matches!(
                        value(&description).as_str(),
                        "Orbit background indexer" | "MonkeyRoam background indexer"
                    )
                {
                    return Err(io::Error::other(
                        "A different shortcut occupies the indexer startup path. It was left unchanged.",
                    ));
                }
                if !on {
                    return fs::remove_file(file);
                }
            }
            if on {
                let link = make()?;
                link.SetPath(PCWSTR(wide(&exe).as_ptr()))
                    .map_err(io::Error::other)?;
                link.SetArguments(w!("--index-worker"))
                    .map_err(io::Error::other)?;
                link.SetDescription(w!("MonkeyRoam background indexer"))
                    .map_err(io::Error::other)?;
                let saved: IPersistFile = link.cast().map_err(io::Error::other)?;
                saved
                    .Save(PCWSTR(name.as_ptr()), true)
                    .map_err(io::Error::other)?;
            }
            Ok(())
        })();
        CoUninitialize();
        result
    })
    .join()
    .map_err(|_| io::Error::other("Could not manage Windows startup"))?
}
pub(super) fn set(on: bool) -> io::Result<()> {
    if crate::STORE_BUILD {
        return if on {
            Err(io::Error::other(
                "Startup shortcuts are unavailable in the Store edition",
            ))
        } else {
            Ok(())
        };
    }
    change(path()?, std::env::current_exe()?, on)
}
pub(crate) fn enable() -> io::Result<()> {
    if !worker::Settings::read(&worker::base())?.enabled {
        return Err(io::Error::other("Select locations in MonkeyRoam first"));
    }
    set(true)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn shortcut_round_trip_and_collision() {
        let dir = std::env::temp_dir().join(format!("Orbit startup {}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let file = dir.join("Orbit Indexer.lnk");
        let apply = |on| change(file.clone(), std::env::current_exe().unwrap(), on);
        apply(true).unwrap();
        assert!(file.is_file());
        apply(true).unwrap();
        apply(false).unwrap();
        assert!(!file.exists());
        fs::write(&file, b"another shortcut").unwrap();
        assert!(apply(true).is_err());
        assert!(apply(false).is_err());
        assert_eq!(fs::read(&file).unwrap(), b"another shortcut");
        fs::remove_file(&file).unwrap();
        fs::remove_dir(dir).unwrap();
    }
}
