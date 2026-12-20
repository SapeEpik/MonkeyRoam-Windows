// SPDX-License-Identifier: MPL-2.0
//! Ask the Windows shell to publish only a completed staging file.
//! The process and the rest of the transfer remain unelevated.
use super::*;
use std::os::windows::io::AsRawHandle;
use windows::{
    core::PCWSTR,
    Win32::{Storage::FileSystem::GetDriveTypeW, System::Com::*, UI::Shell::*},
};

fn drive_leaf(path: &Path) -> bool {
    use std::path::Prefix;
    let mut parts = path.components();
    matches!(parts.next(),Some(Component::Prefix(p)) if matches!(p.kind(),Prefix::Disk(_)|Prefix::VerbatimDisk(_)))
        && matches!(parts.next(), Some(Component::RootDir))
        && matches!(parts.next(), Some(Component::Normal(_)))
        && parts.next().is_none()
}

pub(super) fn publish_staged(payload: &Path, target: &Path, c: &Control) -> io::Result<()> {
    match publish(payload, target) {
        Err(e) if needs_approval(target, &e) && plain(payload)?.is_file() => {
            c.check()?;
            let answer =
                crate::approval::ask(c.approval.as_ref(), target, true).inspect_err(|_| {
                    c.cancelled.store(true, Relaxed);
                })?;
            match answer {
                crate::approval::Decision::Continue => {}
                crate::approval::Decision::Skip => {
                    c.skip_approval.store(true, Relaxed);
                    return Err(io::Error::from(io::ErrorKind::Interrupted));
                }
            }
            c.check()?;
            approved_move(payload, target)
        }
        result => result,
    }
}

pub(crate) fn needs_approval(path: &Path, error: &io::Error) -> bool {
    error.raw_os_error() == Some(5)
        && drive_leaf(path)
        && unsafe { GetDriveTypeW(PCWSTR(wide(path.parent().unwrap()).as_ptr())) == 3 }
}

pub(crate) fn create(target: &Path, data: &[u8]) -> io::Result<()> {
    use std::io::Write;
    let mut stage = Stage::new(target.parent().unwrap())?;
    let payload = stage.path.join("payload");
    let mut file = File::create_new(&payload)?;
    let id = stage::identity(file.as_raw_handle());
    let written = file.write_all(data);
    drop(file);
    stage.record(&payload, id)?;
    written?;
    approved_move(&payload, target)?;
    stage.finish(true)
}

fn shell_path(path: &Path) -> io::Result<Vec<u16>> {
    // Transfer preflight canonicalizes local paths to extended drive paths.
    let mut units = wide(path);
    if matches!(path.components().next(),Some(Component::Prefix(p)) if matches!(p.kind(),std::path::Prefix::VerbatimDisk(_)))
    {
        units.drain(..4);
    }
    if units.len() > 260 || units[..units.len() - 1].contains(&0) {
        return Err(invalid("Invalid or too long for Windows shell approval."));
    }
    Ok(units)
}

fn approved_move(payload: &Path, target: &Path) -> io::Result<()> {
    let dest = target
        .parent()
        .ok_or_else(|| invalid("Missing destination"))?;
    if exists(target)? {
        return Err(io::ErrorKind::AlreadyExists.into());
    }
    let id = |path: &Path| -> io::Result<_> {
        let file = OpenOptions::new()
            .access_mode(0x80)
            .custom_flags(0x00200000)
            .open(path)?;
        stage::identity(file.as_raw_handle())
            .ok_or_else(|| invalid("Cannot identify the staged file."))
    };
    let expected = id(payload)?;
    let source = shell_path(payload)?;
    let folder = shell_path(dest)?;
    let name = wide(Path::new(
        target
            .file_name()
            .ok_or_else(|| invalid("Missing filename"))?,
    ));
    // Both paths are on one volume. Never approve replacing a late arrival.
    let aborted = unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED)
            .ok()
            .map_err(io::Error::other)?;
        let result = (|| -> windows::core::Result<bool> {
            let op: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_INPROC_SERVER)?;
            op.SetOperationFlags(
                FOF_SILENT
                    | FOF_NOERRORUI
                    | FOFX_REQUIREELEVATION
                    | FOFX_SHOWELEVATIONPROMPT
                    | FOFX_EARLYFAILURE
                    | FOF_RENAMEONCOLLISION,
            )?;
            let src: IShellItem = SHCreateItemFromParsingName(PCWSTR(source.as_ptr()), None)?;
            let dst: IShellItem = SHCreateItemFromParsingName(PCWSTR(folder.as_ptr()), None)?;
            op.MoveItem(&src, &dst, PCWSTR(name.as_ptr()), None)?;
            op.PerformOperations()?;
            Ok(op.GetAnyOperationsAborted()?.as_bool())
        })();
        CoUninitialize();
        result.map_err(io::Error::other)?
    };
    if aborted {
        return Err(io::Error::new(
            io::ErrorKind::Interrupted,
            "Windows cancelled the file operation.",
        ));
    }
    if id(target).ok() != Some(expected) || payload.try_exists()? {
        return Err(invalid("Windows could not confirm the requested filename. Check the destination for a renamed copy."));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_direct_drive_files_request_approval() {
        for p in [r"C:\a.txt", r"\\?\C:\a.txt"] {
            assert!(drive_leaf(Path::new(p)));
        }
        for p in [
            r"C:\",
            r"C:a.txt",
            r"C:\a\b.txt",
            r"\\host\share\a.txt",
            r"C:\a\..\b",
        ] {
            assert!(!drive_leaf(Path::new(p)));
        }
        assert!(!needs_approval(
            Path::new(r"C:\a.txt"),
            &io::Error::from_raw_os_error(80)
        ));
    }
    #[test]
    fn shell_publishes_staged_data_without_overwriting() {
        let dir = Stage::new(&std::env::temp_dir()).unwrap();
        let target = dir.path.join("Résumé & notes.txt");
        create(&target, b"first").unwrap();
        assert!(create(&target, b"second").is_err());
        assert_eq!(fs::read(&target).unwrap(), b"first");
        fs::remove_file(target).unwrap();
        assert_eq!(fs::read_dir(&dir.path).unwrap().count(), 0);
    }
}
