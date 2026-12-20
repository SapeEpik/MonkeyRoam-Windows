// SPDX-License-Identifier: MPL-2.0
//! Read-only DACL view of the selected object. Preserve Windows ACE order.
//! Only simple allow and deny entries applying to the object are shown.
//! No effective-access calculation, group expansion, conditional/object ACEs,
//! audit ACLs, child-only rules, privilege checks or separate share permissions.
use std::{
    collections::HashMap,
    fs::OpenOptions,
    os::windows::{fs::OpenOptionsExt, io::AsRawHandle},
    path::Path,
    ptr,
};
use windows::{
    core::{PCWSTR, PWSTR},
    Win32::{
        Foundation::{LocalFree, HANDLE, HLOCAL},
        Security::{
            Authorization::{ConvertSidToStringSidW, GetSecurityInfo, SE_FILE_OBJECT},
            GetAce, IsValidAcl, IsValidSid, LookupAccountSidW, ACE_HEADER, ACL,
            DACL_SECURITY_INFORMATION, INHERITED_ACE, INHERIT_ONLY_ACE, PSECURITY_DESCRIPTOR, PSID,
            SID_NAME_USE,
        },
        Storage::FileSystem::{
            FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, READ_CONTROL,
        },
    },
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Rule {
    pub name: String,
    pub allow: bool,
    pub inherited: bool,
    pub mask: u32,
}

// Security descriptors from GetSecurityInfo and strings returned by
// ConvertSidToStringSidW are both owned by the caller and use LocalFree.
struct Allocation(HLOCAL);
impl Drop for Allocation {
    fn drop(&mut self) {
        unsafe {
            let _ = LocalFree(self.0);
        }
    }
}

fn flags(kind: u8, bits: u8) -> Option<(bool, bool)> {
    // ACCESS_ALLOWED_ACE_TYPE = 0, ACCESS_DENIED_ACE_TYPE = 1.
    if kind > 1 || u32::from(bits) & INHERIT_ONLY_ACE.0 != 0 {
        return None;
    }
    Some((kind == 0, u32::from(bits) & INHERITED_ACE.0 != 0))
}

// SAFETY: sid must point into a validated ordinary ACE for this call.
unsafe fn principal(sid: PSID, cache: &mut HashMap<String, String>) -> Result<String, String> {
    let mut raw = PWSTR::null();
    unsafe { ConvertSidToStringSidW(sid, &mut raw) }.map_err(|e| e.to_string())?;
    let _string = Allocation(HLOCAL(raw.0.cast()));
    let identifier = unsafe { raw.to_string() }.map_err(|e| e.to_string())?;
    if let Some(name) = cache.get(&identifier) {
        return Ok(name.clone());
    }
    let mut account = [0u16; 512];
    let mut domain = [0u16; 512];
    let mut n = account.len() as u32;
    let mut d = domain.len() as u32;
    let mut usage = SID_NAME_USE::default();
    let resolved = unsafe {
        LookupAccountSidW(
            PCWSTR::null(),
            sid,
            PWSTR(account.as_mut_ptr()),
            &mut n,
            PWSTR(domain.as_mut_ptr()),
            &mut d,
            &mut usage,
        )
    };
    // A disconnected domain, deleted account, or unusually long principal
    // must not make the rest of the DACL unavailable.
    let name = if resolved.is_ok() && n > 0 {
        let user = String::from_utf16_lossy(&account[..n as usize]);
        if d == 0 {
            user
        } else {
            format!(
                "{}\\{user}",
                String::from_utf16_lossy(&domain[..d as usize])
            )
        }
    } else {
        identifier.clone()
    };
    cache.insert(identifier, name.clone());
    Ok(name)
}

/// Run on a worker because account resolution may consult a domain controller.
pub(crate) fn inspect(path: &Path) -> Result<Vec<Rule>, String> {
    let file = OpenOptions::new()
        .access_mode(READ_CONTROL.0)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0 | FILE_FLAG_OPEN_REPARSE_POINT.0)
        .open(path)
        .map_err(|e| format!("Cannot read permissions. {e}"))?;
    let mut descriptor = PSECURITY_DESCRIPTOR::default();
    let mut acl: *mut ACL = ptr::null_mut();
    let status = unsafe {
        GetSecurityInfo(
            HANDLE(file.as_raw_handle()),
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION,
            None,
            None,
            Some(&mut acl),
            None,
            Some(&mut descriptor),
        )
    };
    if status.0 != 0 {
        return Err(format!(
            "Cannot read permissions. {}",
            std::io::Error::from_raw_os_error(status.0 as i32)
        ));
    }
    let _descriptor = Allocation(HLOCAL(descriptor.0));
    // A null DACL and an empty DACL have opposite access semantics.
    if acl.is_null() {
        return Err("No DACL is present. This ACL places no restrictions on access.".into());
    }
    if !unsafe { IsValidAcl(acl) }.as_bool() {
        return Err("Windows returned an invalid DACL.".into());
    }
    let count = unsafe { (*acl).AceCount };
    if count == 0 {
        return Err("The DACL is empty. It grants no permissions.".into());
    }
    let mut cache = HashMap::new();
    let mut rules = Vec::new();
    for index in 0..u32::from(count) {
        let mut raw = ptr::null_mut();
        unsafe { GetAce(acl, index, &mut raw) }.map_err(|e| e.to_string())?;
        // GetAce returns a borrowed record in the descriptor, valid until
        // _descriptor drops. Both simple ACE types have a four-byte header,
        // a four-byte mask, then an inline variable-length SID.
        let header = unsafe { ptr::read_unaligned(raw.cast::<ACE_HEADER>()) };
        let Some((allow, inherited)) = flags(header.AceType, header.AceFlags) else {
            continue;
        };
        if header.AceSize < 16 {
            return Err("Truncated access entry.".into());
        }
        let bytes = raw.cast::<u8>();
        let sid = PSID(unsafe { bytes.add(8) }.cast());
        let sub_authorities = u16::from(unsafe { *bytes.add(9) });
        if 16 + 4 * sub_authorities > header.AceSize || !unsafe { IsValidSid(sid) }.as_bool() {
            return Err("Invalid principal identifier in access entry.".into());
        }
        let name = unsafe { principal(sid, &mut cache) }?;
        let mask = unsafe { ptr::read_unaligned(bytes.add(4).cast::<u32>()) };
        rules.push(Rule {
            name,
            allow,
            inherited,
            mask,
        });
    }
    Ok(rules)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_ordinary_entries_applying_to_this_object() {
        assert_eq!(flags(0, 0), Some((true, false)));
        assert_eq!(flags(1, 0x13), Some((false, true)));
        assert_eq!(flags(0, 0x03), Some((true, false)));
        assert_eq!(flags(0, 0x08), None);
        assert_eq!(flags(1, 0x18), None);
        assert_eq!(flags(5, 0), None);
        assert_eq!(flags(9, 0), None);
        assert_eq!(flags(2, 0), None);
    }
    #[test]
    fn read_real_file_and_folder_without_editing_permissions() {
        let id = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("Orbit-access-{}-{id}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let file = dir.join("Über.txt");
        std::fs::write(&file, b"unchanged").unwrap();
        for path in [&dir, &file] {
            let before = inspect(path).unwrap();
            assert!(!before.is_empty());
            assert!(before.iter().all(|r| !r.name.is_empty()));
            assert!(before.iter().any(|r| r.allow && r.mask != 0));
            assert_eq!(before, inspect(path).unwrap());
        }
        assert_eq!(std::fs::read(&file).unwrap(), b"unchanged");
        std::fs::remove_file(&file).unwrap();
        assert!(inspect(&file).is_err());
        std::fs::remove_dir(&dir).unwrap();
    }
}
