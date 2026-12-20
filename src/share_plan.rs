// SPDX-License-Identifier: MPL-2.0
//! Local SMB changes. Preparation is read-only. Only a reviewed plan can publish.
use crate::metadata;
use std::path::{Component, PathBuf, Prefix};
use windows::{
    core::{PCWSTR, PWSTR},
    Win32::{
        Foundation::{LocalFree, HLOCAL},
        Security::{
            Authorization::{
                ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW,
            },
            LookupAccountNameW, SidTypeAlias, SidTypeGroup, SidTypeUser, PSECURITY_DESCRIPTOR,
            PSID, SID_NAME_USE,
        },
        Storage::FileSystem::{GetDriveTypeW, NetShareAdd, SHARE_INFO_502, STYPE_DISKTREE},
    },
};
#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Rights {
    #[default]
    Read,
    Change,
}
impl Rights {
    pub fn label(self) -> &'static str {
        match self {
            Self::Read => "Read only",
            Self::Change => "Read & change",
        }
    }
    fn mask(self) -> u32 {
        match self {
            Self::Read => 0x1200a9,
            Self::Change => 0x1301bf,
        }
    }
}
#[derive(Clone)]
pub(crate) struct Draft {
    pub path: PathBuf,
    pub name: String,
    pub account: String,
    pub rights: Rights,
}
#[derive(Clone)]
pub(crate) struct Plan {
    pub draft: Draft,
    pub network: String,
    pub sid: String,
    identity: Option<metadata::Identity>,
}
struct Allocation(HLOCAL);
impl Drop for Allocation {
    fn drop(&mut self) {
        unsafe {
            let _ = LocalFree(self.0);
        }
    }
}
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}
fn resolve(account: &str) -> Result<String, String> {
    let name = wide(account);
    let mut buffer = [0u32; 68];
    let sid = PSID(buffer.as_mut_ptr().cast());
    let mut len = std::mem::size_of_val(&buffer) as u32;
    let mut domain = [0u16; 512];
    let mut domain_len = domain.len() as u32;
    let mut kind = SID_NAME_USE::default();
    // Windows resolves the name. Never interpolate user input into the descriptor.
    unsafe {
        LookupAccountNameW(
            PCWSTR::null(),
            PCWSTR(name.as_ptr()),
            sid,
            &mut len,
            PWSTR(domain.as_mut_ptr()),
            &mut domain_len,
            &mut kind,
        )
    }
    .map_err(|_| "Windows could not resolve this account. Try COMPUTER\\user or DOMAIN\\group.")?;
    if ![SidTypeUser, SidTypeGroup, SidTypeAlias].contains(&kind) {
        return Err("Use a named user or group instead of a broad built-in identity.".into());
    }
    let mut raw = PWSTR::null();
    unsafe { ConvertSidToStringSidW(sid, &mut raw) }.map_err(|e| e.to_string())?;
    let _memory = Allocation(HLOCAL(raw.0.cast()));
    unsafe { raw.to_string() }.map_err(|e| e.to_string())
}
fn descriptor(sid: &str, rights: Rights) -> Result<(Allocation, PSECURITY_DESCRIPTOR), String> {
    if !sid.starts_with("S-1-") || !sid[2..].bytes().all(|c| c.is_ascii_digit() || c == b'-') {
        return Err("Invalid Windows identifier.".into());
    }
    let text = wide(&format!("D:P(A;;0x{:08x};;;{sid})", rights.mask()));
    let mut sd = PSECURITY_DESCRIPTOR::default();
    unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            PCWSTR(text.as_ptr()),
            1,
            &mut sd,
            None,
        )
    }
    .map_err(|e| e.to_string())?;
    if sd.is_invalid() {
        return Err("Could not build the share permissions.".into());
    }
    Ok((Allocation(HLOCAL(sd.0)), sd))
}
impl Draft {
    pub fn validate(&self) -> Result<(), String> {
        if self.name.trim() != self.name
            || self.name.is_empty()
            || self.name.ends_with(['.', '$'])
            || self.name.encode_utf16().count() > 80
            || self.name.contains([
                '\\', '/', ':', '*', '?', '"', '<', '>', '|', ',', ';', '[', ']', '+', '=',
            ])
            || self.name.chars().any(char::is_control)
            || ["IPC", "PIPE", "DAVWWWROOT"].contains(&self.name.to_ascii_uppercase().as_str())
        {
            return Err("Use a non-reserved share name of 1–80 characters.".into());
        }
        if self.account.trim() != self.account
            || self.account.is_empty()
            || self.account.len() > 512
            || self.account.chars().any(char::is_control)
            || self.account.starts_with('\\')
        {
            return Err("Enter a Windows user or group.".into());
        }
        if !self.path.is_absolute()
            || !matches!(self.path.components().next(),Some(Component::Prefix(p)) if matches!(p.kind(),Prefix::Disk(_)))
            || self.path.to_str().is_none()
        {
            return Err("Network sharing requires a local Windows folder or drive.".into());
        }
        Ok(())
    }
    fn check_drive(&self) -> Result<(), String> {
        self.validate()?;
        let root = wide(self.path.ancestors().last().unwrap().to_str().unwrap());
        if unsafe { GetDriveTypeW(PCWSTR(root.as_ptr())) } != 3 {
            return Err("Select a folder on a fixed local drive.".into());
        }
        Ok(())
    }
    pub fn prepare(self, demo: bool) -> Result<Plan, String> {
        self.validate()?;
        if demo {
            return Ok(Plan {
                network: format!(r"\\STUDIO\{}", self.name),
                sid: "S-1-5-21-1001".into(),
                draft: self,
                identity: None,
            });
        }
        self.check_drive()?;
        let (_, identity) = metadata::share_target(&self.path)?;
        let sid = resolve(&self.account)?;
        descriptor(&sid, self.rights)?;
        let network = format!(r"\\{}\{}", crate::shares::hostname()?, self.name);
        Ok(Plan {
            network,
            sid,
            draft: self,
            identity: Some(identity),
        })
    }
}
impl Plan {
    pub fn publish(&self) -> Result<String, String> {
        self.submit(|info| unsafe {
            NetShareAdd(PCWSTR::null(), 502, std::ptr::from_ref(info).cast(), None)
        })
    }
    fn submit(&self, add: impl FnOnce(&SHARE_INFO_502) -> u32) -> Result<String, String> {
        let id = self.identity.ok_or("Preview mode cannot create shares.")?;
        let d = &self.draft;
        d.check_drive()?;
        if resolve(&d.account)? != self.sid {
            return Err("Account changed. Review again.".into());
        }
        let (_pins, now) = metadata::share_target(&d.path)?;
        if now != id {
            return Err("Folder changed. Review again.".into());
        }
        let (_sd, descriptor) = descriptor(&self.sid, d.rights)?;
        let mut name = wide(&d.name);
        let mut target = wide(d.path.to_str().unwrap());
        let mut note = wide("Created with MonkeyRoam");
        let info = SHARE_INFO_502 {
            shi502_netname: PWSTR(name.as_mut_ptr()),
            shi502_type: STYPE_DISKTREE,
            shi502_remark: PWSTR(note.as_mut_ptr()),
            shi502_max_uses: u32::MAX,
            shi502_path: PWSTR(target.as_mut_ptr()),
            shi502_security_descriptor: descriptor,
            ..Default::default()
        };
        // Add only. A concurrent share with the same name must never be replaced.
        let result = add(&info);
        match result{
            0=>Ok(self.network.clone()),
            5=>Err("Windows denied this change. Share management requires appropriate administrator rights.".into()),
            2118=>Err("A share already uses this name. Choose another name.".into()),
            code=>Err(format!("Windows could not create the share (error {code}).")),
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn draft() -> Draft {
        Draft {
            path: r"C:\Studio".into(),
            name: "Projects".into(),
            account: r"STUDIO\Editor".into(),
            rights: Rights::Read,
        }
    }
    #[test]
    fn rejects_unsafe_and_special_targets() {
        for name in [
            "",
            "..",
            "C$",
            "ADMIN$",
            "folder/name",
            "a:",
            "IPC",
            "name ",
            "a\nb",
        ] {
            let mut d = draft();
            d.name = name.into();
            assert!(d.validate().is_err());
        }
        for path in [r"\\host\share", r"\\?\C:\", r"..\here", r"C:relative"] {
            let mut d = draft();
            d.path = path.into();
            assert!(d.validate().is_err());
        }
        assert!(draft().prepare(true).unwrap().publish().is_err());
    }
    #[test]
    fn descriptor_only_grants_selected_sid_and_rights() {
        use windows::Win32::Foundation::BOOL;
        use windows::Win32::Security::{
            GetAce, GetSecurityDescriptorDacl, ACCESS_ALLOWED_ACE, ACL,
        };
        for rights in [Rights::Read, Rights::Change] {
            let (_guard, sd) = descriptor("S-1-5-21-111-222-333-1001", rights).unwrap();
            let mut acl: *mut ACL = std::ptr::null_mut();
            let mut present = BOOL(0);
            let mut defaulted = BOOL(0);
            unsafe {
                GetSecurityDescriptorDacl(sd, &mut present, &mut acl, &mut defaulted).unwrap();
                assert!(present.as_bool() && !acl.is_null());
                assert_eq!((*acl).AceCount, 1);
                let mut raw = std::ptr::null_mut();
                GetAce(acl, 0, &mut raw).unwrap();
                let ace = &*raw.cast::<ACCESS_ALLOWED_ACE>();
                assert_eq!(ace.Header.AceType, 0);
                assert_eq!(ace.Mask, rights.mask());
                assert_eq!(ace.Mask & 0xc0000, 0);
            }
        }
        assert!(descriptor("S-1-1-0)(A;;GA;;;WD", Rights::Read).is_err());
    }
    #[test]
    fn review_and_submit_windows_payload_without_publication() {
        let mut d = draft();
        d.path = std::env::temp_dir();
        d.account = std::env::var("USERNAME").unwrap();
        let mut plan = d.prepare(false).unwrap();
        for code in [0, 5, 2118, 87] {
            let answer = plan.submit(|info| {
                assert_eq!(
                    unsafe { info.shi502_netname.to_string() }.unwrap(),
                    "Projects"
                );
                assert_eq!(
                    unsafe { info.shi502_path.to_string() }.unwrap(),
                    plan.draft.path.to_str().unwrap()
                );
                assert!(!info.shi502_security_descriptor.is_invalid());
                assert_eq!(info.shi502_type, STYPE_DISKTREE);
                code
            });
            match code {
                0 => assert_eq!(answer.unwrap(), plan.network),
                5 => assert!(answer.unwrap_err().contains("denied")),
                2118 => assert!(answer.unwrap_err().contains("already")),
                _ => assert!(answer.unwrap_err().contains("87")),
            }
        }
        plan.draft.path.pop();
        assert!(plan.submit(|_| panic!("changed target")).is_err());
        plan.sid.push('0');
        assert!(plan.submit(|_| panic!("changed SID")).is_err());
    }
    #[test]
    fn resolve_current_account_and_review_without_publication() {
        let mut d = draft();
        d.path = std::env::temp_dir();
        d.account = std::env::var("USERNAME").unwrap();
        let p = d.prepare(false).unwrap();
        assert!(p.identity.is_some() && p.sid.starts_with("S-1-"));
    }
}
