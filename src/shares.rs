// SPDX-License-Identifier: MPL-2.0
//! Resolve existing SMB paths without probing a share, creating a connection,
//! or changing permissions. A returned path does not imply access for others.
use std::path::{Component, Path, PathBuf, Prefix};
use windows::{
    core::{PCWSTR, PWSTR},
    Win32::{
        Foundation::{ERROR_MORE_DATA, ERROR_NOT_CONNECTED, ERROR_SUCCESS},
        NetworkManagement::{
            NetManagement::{NetApiBufferFree, MAX_PREFERRED_LENGTH},
            WNet::WNetGetConnectionW,
        },
        Storage::FileSystem::{
            NetShareEnum, SHARE_INFO_2, STYPE_DISKTREE, STYPE_MASK, STYPE_SPECIAL,
        },
        System::SystemInformation::{ComputerNameDnsHostname, GetComputerNameExW},
    },
};

pub(crate) fn hostname() -> Result<String, String> {
    let mut buffer = [0u16; 256];
    let mut size = buffer.len() as u32;
    // The Windows hostname is returned without the terminating NUL.
    unsafe {
        GetComputerNameExW(
            ComputerNameDnsHostname,
            PWSTR(buffer.as_mut_ptr()),
            &mut size,
        )
    }
    .map_err(|_| "Windows could not identify this computer.")?;
    String::from_utf16(&buffer[..size as usize]).map_err(|_| "Invalid computer name.".into())
}

fn mapping(letter: u8) -> Result<Option<PathBuf>, String> {
    let drive = [letter as u16, b':' as u16, 0];
    let mut buffer = vec![0u16; 32768];
    let mut len = buffer.len() as u32;
    // WNetGetConnection only inspects the current logon session's mapping.
    let code =
        unsafe { WNetGetConnectionW(PCWSTR(drive.as_ptr()), PWSTR(buffer.as_mut_ptr()), &mut len) };
    match code {
        ERROR_NOT_CONNECTED => Ok(None),
        ERROR_SUCCESS => {
            let end = buffer
                .iter()
                .position(|&n| n == 0)
                .ok_or("Invalid mapped path.")?;
            Ok(Some(PathBuf::from(
                String::from_utf16(&buffer[..end]).map_err(|_| "Invalid mapped path.")?,
            )))
        }
        _ => Err(format!(
            "Windows could not resolve the drive mapping ({}).",
            code.0
        )),
    }
}

struct Page(*mut u8);
impl Drop for Page {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // NetShareEnum owns the entire allocation including nested strings.
            unsafe {
                let _ = NetApiBufferFree(Some(self.0.cast()));
            }
        }
    }
}

fn local_shares() -> Result<Vec<(PathBuf, String)>, String> {
    let mut result = Vec::new();
    let mut resume = 0;
    loop {
        let mut page = Page(std::ptr::null_mut());
        let mut count = 0;
        let mut total = 0;
        let previous = resume;
        // A null server name always refers to this machine. Level 2 supplies
        // share roots; no remote enumeration or security descriptors needed.
        let code = unsafe {
            NetShareEnum(
                PCWSTR::null(),
                2,
                &mut page.0,
                MAX_PREFERRED_LENGTH,
                &mut count,
                &mut total,
                Some(&mut resume),
            )
        };
        if code != 0 && code != ERROR_MORE_DATA.0 {
            return Err(format!("Windows could not list local shares ({code})."));
        }
        if count > 0 {
            if page.0.is_null() {
                return Err("Windows returned an invalid share list.".into());
            }
            // The OS returns count consecutive SHARE_INFO_2 records with
            // NUL-terminated strings. Copy only the disk share names and paths.
            let rows = unsafe {
                std::slice::from_raw_parts(page.0.cast::<SHARE_INFO_2>(), count as usize)
            };
            for row in rows {
                if row.shi2_type.0 & STYPE_MASK.0 != STYPE_DISKTREE.0
                    || row.shi2_type.0 & STYPE_SPECIAL.0 != 0
                    || row.shi2_netname.is_null()
                    || row.shi2_path.is_null()
                {
                    continue;
                }
                let (Ok(name), Ok(folder)) = (unsafe { row.shi2_netname.to_string() }, unsafe {
                    row.shi2_path.to_string()
                }) else {
                    continue;
                };
                result.push((PathBuf::from(folder), name));
            }
        }
        if code == 0 {
            break;
        }
        if count == 0 || previous == resume {
            return Err("Windows returned an incomplete share list.".into());
        }
    }
    Ok(result)
}

fn administrative(name: &str) -> bool {
    let bytes = name.as_bytes();
    (bytes.len() == 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b'$')
        || ["ADMIN$", "IPC$", "PRINT$", "FAX$"]
            .iter()
            .any(|reserved| name.eq_ignore_ascii_case(reserved))
}

fn network_path(path: &Path) -> Result<Vec<String>, String> {
    let Some(Component::Prefix(prefix)) = path.components().next() else {
        return Err("Expected an SMB path.".into());
    };
    let Prefix::UNC(_, share) = prefix.kind() else {
        return Err("Expected an SMB path.".into());
    };
    if administrative(&share.to_string_lossy()) {
        return Ok(vec![]);
    }
    if !crate::network::valid_browse_unc(path) {
        return Err("Unsupported SMB path.".into());
    }
    Ok(vec![path
        .to_str()
        .ok_or("Invalid network path.")?
        .to_owned()])
}

fn local_paths(path: &Path, host: &str, shares: Vec<(PathBuf, String)>) -> Vec<String> {
    let mut matches = Vec::new();
    for (root, name) in shares {
        if administrative(&name) || name.contains(['/', '\\']) || !root.is_absolute() {
            continue;
        }
        let mut rest = path.components();
        if !root.components().all(|c| {
            rest.next().is_some_and(|p| {
                c == p
                    || c.as_os_str().to_string_lossy().to_uppercase()
                        == p.as_os_str().to_string_lossy().to_uppercase()
            })
        }) {
            continue;
        }
        let mut unc = PathBuf::from(format!(r"\\{host}\{name}"));
        for component in rest {
            unc.push(component);
        }
        if let Ok(paths) = network_path(&unc) {
            matches.extend(paths);
        }
    }
    matches.sort_by_cached_key(|s| (s.matches('\\').count(), s.to_uppercase()));
    matches.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
    matches
}

fn resolve(
    path: &Path,
    mapped: impl FnOnce(u8) -> Result<Option<PathBuf>, String>,
    local: impl FnOnce(&Path) -> Result<Vec<String>, String>,
) -> Result<Vec<String>, String> {
    if !path.is_absolute() {
        return Err("Select an absolute folder or file path.".into());
    }
    let mut components = path.components();
    let Some(Component::Prefix(prefix)) = components.next() else {
        return Err("Unsupported location.".into());
    };
    let (mut base, network) = match prefix.kind() {
        Prefix::UNC(server, share) | Prefix::VerbatimUNC(server, share) => {
            let host = server.to_str().ok_or("Invalid SMB host.")?;
            let name = share.to_str().ok_or("Invalid SMB share name.")?;
            (PathBuf::from(format!(r"\\{host}\{name}")), true)
        }
        Prefix::Disk(letter) | Prefix::VerbatimDisk(letter) => {
            if let Some(target) = mapped(letter)? {
                (target, true)
            } else {
                (PathBuf::from(format!("{}:\\", letter as char)), false)
            }
        }
        _ => return Err("Unsupported Windows device.".into()),
    };
    for component in components {
        match component {
            Component::RootDir => continue,
            Component::Normal(name) => {
                let s = name.to_str().ok_or("Invalid file name.")?;
                if s.contains([':', '/', '\\'])
                    || s.ends_with(['.', ' '])
                    || s.chars().any(char::is_control)
                {
                    return Err("Unsupported Windows path.".into());
                }
                base.push(name);
            }
            _ => return Err("Parent traversal is unsupported.".into()),
        }
    }
    if network {
        network_path(&base)
    } else {
        local(&base)
    }
}

pub(crate) fn paths(path: &Path) -> Result<Vec<String>, String> {
    resolve(path, mapping, |local| {
        Ok(local_paths(local, &hostname()?, local_shares()?))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn nested_and_aliased_shares_are_component_aware() {
        let list = vec![
            (r"C:\".into(), "C$".into()),
            (r"C:\Team".into(), "Studio".into()),
            (r"c:\TEAM\Art".into(), "Artwork".into()),
            (r"C:\Team\Art".into(), "Gallery".into()),
            (r"C:\Team\Art".into(), "Gallery".into()),
            (r"C:\Tea".into(), "No".into()),
            (r"D:\Team".into(), "No".into()),
        ];
        assert_eq!(
            local_paths(Path::new(r"C:\Team\Art\A b.txt"), "pc", list.clone()),
            [
                r"\\pc\Artwork\A b.txt",
                r"\\pc\Gallery\A b.txt",
                r"\\pc\Studio\Art\A b.txt"
            ]
        );
        assert_eq!(
            local_paths(Path::new(r"C:\Team"), "pc", list.clone()),
            [r"\\pc\Studio"]
        );
        assert!(local_paths(Path::new(r"C:\TeamWork"), "pc", list).is_empty());
        assert_eq!(
            local_paths(
                Path::new(r"C:\"),
                "pc",
                vec![(r"C:\".into(), "Data".into())]
            ),
            [r"\\pc\Data"]
        );
    }
    #[test]
    fn mapped_roots_and_unc_paths_never_need_local_enumeration() {
        for (src, want) in [
            (r"Z:\", r"\\nas\Share\base"),
            (r"Z:\漫画\image.png", r"\\nas\Share\base\漫画\image.png"),
        ] {
            assert_eq!(
                resolve(
                    Path::new(src),
                    |letter| {
                        assert_eq!(letter, b'Z');
                        Ok(Some(r"\\nas\Share\base".into()))
                    },
                    |_| panic!()
                )
                .unwrap(),
                [want]
            );
        }
        for p in [r"\\nas\Files\project", r"\\?\UNC\nas\Files\project"] {
            assert_eq!(paths(Path::new(p)).unwrap(), [r"\\nas\Files\project"]);
        }
        for p in [r"\\nas\c$\foo", r"\\nas\ADMIN$", r"\\nas\Print$"] {
            assert!(paths(Path::new(p)).unwrap().is_empty());
        }
        for p in [
            r"relative",
            r"\\.\PhysicalDrive0",
            r"\\nas\Files\..\secret",
            r"\\user@nas\Files",
            r"\\nas\Files\file:stream",
        ] {
            assert!(paths(Path::new(p)).is_err());
        }
    }
    #[test]
    fn read_only_local_lookup_excludes_admin_shares() {
        let exe = std::env::current_exe().unwrap();
        let result = paths(&exe);
        match result {
            Ok(paths) => {
                for p in paths {
                    assert!(crate::network::valid_browse_unc(Path::new(&p)));
                    assert!(!administrative(p.split('\\').nth(3).unwrap()));
                }
            }
            Err(message) => assert!(
                message.starts_with("Windows could not list local shares (")
                    || message.starts_with("Windows could not resolve the drive mapping (")
            ),
        }
    }
}
