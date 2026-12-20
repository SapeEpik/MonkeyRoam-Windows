// SPDX-License-Identifier: MPL-2.0
//! Windows owns every dialog. This module never writes permissions, chooses
//! a recipient, edits a share, or launches a command line.
use std::{
    fs,
    os::windows::ffi::OsStrExt,
    path::{Component, Path, Prefix},
};
use windows::{
    core::{Interface, GUID, PCSTR, PCWSTR},
    Win32::{
        System::Com::{
            CoCreateInstance, CoInitializeEx, CoUninitialize, IDataObject, CLSCTX_INPROC_SERVER,
            COINIT_APARTMENTTHREADED,
        },
        UI::{
            Shell::{
                BHID_DataObject, IContextMenu, IShellExtInit, IShellItem,
                SHCreateItemFromParsingName, SHObjectProperties, CMF_NORMAL, CMINVOKECOMMANDINFO,
                SHOP_FILEPATH,
            },
            WindowsAndMessaging::{
                CreatePopupMenu, DestroyMenu, GetMenuItemCount, GetMenuItemID, GetMenuState, HMENU,
                MF_BYPOSITION, MF_DISABLED, MF_GRAYED, SW_SHOWNORMAL,
            },
        },
    },
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Action {
    Sharing,
    Security,
    FileShare,
}

fn validate(path: &Path, action: Action) -> Result<Vec<u16>, String> {
    let mut parts = path.components();
    if !path.is_absolute()
        || !matches!(parts.next(),Some(Component::Prefix(p)) if matches!(p.kind(),Prefix::Disk(_)|Prefix::UNC(..)))
        || parts.any(|part| match part {
            Component::RootDir => false,
            Component::Normal(name) => {
                let text = name.to_string_lossy();
                text.contains([':', '\0']) || text.ends_with(['.', ' '])
            }
            _ => true,
        })
    {
        return Err("Select an absolute Windows file or folder path.".into());
    }
    let meta =
        fs::symlink_metadata(path).map_err(|e| format!("Cannot inspect the selected item. {e}"))?;
    if meta.file_type().is_symlink() {
        return Err("Select the original item instead of the link.".into());
    }
    match action {
        Action::Sharing if !meta.is_dir() => {
            return Err("Select one folder for network sharing.".into())
        }
        Action::FileShare if !meta.is_file() => {
            return Err("Select one file for Windows Share.".into())
        }
        _ => (),
    }
    Ok(path.as_os_str().encode_wide().chain([0]).collect())
}

struct Apartment;
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { CoUninitialize() }
    }
}
struct Menu(HMENU);
impl Drop for Menu {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyMenu(self.0);
        }
    }
}

// The ModernSharing shell extension accepts a single IDataObject. Restrict
// activation to this handler alone. Never guess a verb from a combined menu.
const MODERN_SHARING: GUID = GUID::from_u128(0xe2bf9676_5f8f_435c_97eb_11607a5bedf7);
const UNAVAILABLE: &str = "Windows Share is unavailable for this item. Try Share in File Explorer.";
struct Picker {
    context: IContextMenu,
    _menu: Menu,
    _data: IDataObject,
}
impl Picker {
    fn prepare(path: &[u16]) -> Result<Self, String> {
        // SAFETY: path is a NUL-terminated UTF-16 buffer owned by launch.
        // COM interfaces and the private, never-displayed menu stay alive
        // through InvokeCommand and are dropped before the STA is released.
        unsafe {
            let item: IShellItem = SHCreateItemFromParsingName(PCWSTR(path.as_ptr()), None)
                .map_err(|_| UNAVAILABLE)?;
            let data: IDataObject = item
                .BindToHandler(None, &BHID_DataObject)
                .map_err(|_| UNAVAILABLE)?;
            let init: IShellExtInit = CoCreateInstance(&MODERN_SHARING, None, CLSCTX_INPROC_SERVER)
                .map_err(|_| UNAVAILABLE)?;
            init.Initialize(None, &data, None)
                .map_err(|_| UNAVAILABLE)?;
            let context: IContextMenu = init.cast().map_err(|_| UNAVAILABLE)?;
            let menu = Menu(CreatePopupMenu().map_err(|_| UNAVAILABLE)?);
            context
                .QueryContextMenu(menu.0, 0, 1, 1, CMF_NORMAL)
                .map_err(|_| UNAVAILABLE)?;
            let count = GetMenuItemCount(menu.0);
            let mut candidates = (0..count).filter(|&i| GetMenuItemID(menu.0, i) == 1);
            let pos = candidates.next().ok_or(UNAVAILABLE)?;
            let flags = GetMenuState(menu.0, pos as u32, MF_BYPOSITION);
            if candidates.next().is_some() || flags & (MF_DISABLED.0 | MF_GRAYED.0) != 0 {
                return Err(UNAVAILABLE.into());
            }
            Ok(Self {
                context,
                _menu: menu,
                _data: data,
            })
        }
    }
    fn show(&self) -> Result<(), String> {
        let invoke = CMINVOKECOMMANDINFO {
            cbSize: std::mem::size_of::<CMINVOKECOMMANDINFO>() as u32,
            fMask: 0x100, // CMIC_MASK_NOASYNC: no STA message loop after return.
            lpVerb: PCSTR::null(), // MAKEINTRESOURCEA(0), offset from first id
            nShow: SW_SHOWNORMAL.0,
            ..Default::default()
        };
        unsafe { self.context.InvokeCommand(&invoke) }.map_err(|_| UNAVAILABLE.into())
    }
}

/// Call on a dedicated worker. A successful return means Windows accepted the
/// UI request, not that anyone shared the item or changed an access setting.
pub(crate) fn launch(path: &Path, action: Action) -> Result<(), String> {
    let wide = validate(path, action)?;
    unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok() }.map_err(|e| e.to_string())?;
    let _sta = Apartment;
    let page = match action {
        Action::FileShare => return Picker::prepare(&wide)?.show(),
        Action::Sharing => windows::core::w!("Sharing"),
        Action::Security => windows::core::w!("Security"),
    };
    // Windows selects the requested property page when the shell extension
    // provides it. Some systems open the General page instead.
    unsafe { SHObjectProperties(None, SHOP_FILEPATH, PCWSTR(wide.as_ptr()), page) }
        .as_bool()
        .then_some(())
        .ok_or_else(|| "Windows could not open this property page.".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "requires Windows ModernSharing shell extension"]
    fn prepare_windows_file_share_without_invoking() {
        let path =
            std::env::temp_dir().join(format!("Orbit-share-picker-{}.txt", std::process::id()));
        drop(fs::File::create_new(&path).unwrap());
        let wide = validate(&path, Action::FileShare).unwrap();
        unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok() }.unwrap();
        let _apartment = Apartment;
        let result = Picker::prepare(&wide).map(drop);
        fs::remove_file(path).unwrap();
        result.unwrap();
    }
    #[test]
    fn rejects_non_filesystem_inputs_before_shell_activation() {
        for value in [
            "",
            "relative",
            r"\\.\PhysicalDrive0",
            r"C:\a\..\b",
            r"C:\a:stream",
            "shell:AppsFolder",
            "C:\\a\0b",
        ] {
            assert!(validate(Path::new(value), Action::Security).is_err());
        }
    }
    #[test]
    fn selects_only_matching_file_and_folder_types_without_opening_dialogs() {
        let folder = std::env::temp_dir();
        let file = std::env::current_exe().unwrap();
        assert!(validate(&folder, Action::FileShare).is_err());
        assert!(validate(&file, Action::Sharing).is_err());
        for (path, action) in [
            (&folder, Action::Sharing),
            (&folder, Action::Security),
            (&file, Action::Security),
            (&file, Action::FileShare),
        ] {
            let wide = validate(path, action).unwrap();
            assert_eq!(wide.last(), Some(&0));
            assert_eq!(wide.len(), path.as_os_str().encode_wide().count() + 1);
        }
    }
}
