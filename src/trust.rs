// SPDX-License-Identifier: MPL-2.0
//! Optional machine-wide publisher trust. The helper accepts only a fixed action.
//! It never accepts a path, store or certificate argument.
use crate::{
    deployment::{ask, wide},
    signing,
};
use std::{fs::OpenOptions, io, os::windows::fs::OpenOptionsExt, ptr};
use windows::{
    core::{w, PCWSTR},
    Win32::{
        Foundation::CloseHandle,
        System::Threading::{WaitForSingleObject, INFINITE},
        UI::Shell::{
            IsUserAnAdmin, ShellExecuteExW, SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS,
            SHELLEXECUTEINFOW,
        },
    },
};
use windows_sys::Win32::{Foundation::CRYPT_E_NOT_FOUND, Security::Cryptography::*};

const PIN: &str = "7642359BF9237CB6CDE4C8784F7745928E91A08D7A537B6DDE81A7B100F48BC0";
const ADD: &str = "--orbit-install-publisher-trust";
const REMOVE: &str = "--orbit-remove-publisher-trust";
// Private property lives on the inserted store entry, not on the public DER.
const OWNER_PROPERTY: u32 = CERT_FIRST_USER_PROP_ID + 0x421;
const OWNER: &[u8] = b"Terminal Monkey/Orbit/LocalMachine/Root/v1";
const EXTERNAL:&str="This certificate was installed outside MonkeyRoam or is managed by policy. MonkeyRoam will leave it in place. Contact the administrator who installed it.";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum State {
    Absent,
    Managed,
    External,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Change {
    Add,
    Remove,
}
struct Store(HCERTSTORE);
struct Cert(*mut CERT_CONTEXT);
impl Drop for Store {
    fn drop(&mut self) {
        unsafe {
            CertCloseStore(self.0, 0);
        }
    }
}
impl Drop for Cert {
    fn drop(&mut self) {
        unsafe {
            CertFreeCertificateContext(self.0);
        }
    }
}
impl Cert {
    fn managed(&self) -> bool {
        let mut bytes = [0u8; OWNER.len()];
        let mut len = bytes.len() as u32;
        // The API copies at most len bytes into our buffer.
        unsafe {
            CertGetCertificateContextProperty(
                self.0,
                OWNER_PROPERTY,
                bytes.as_mut_ptr().cast(),
                &mut len,
            ) != 0
                && len as usize == OWNER.len()
                && bytes == OWNER
        }
    }
    fn pinned() -> io::Result<Self> {
        if !matches_pin(&signing::fingerprint()) {
            return Err(io::Error::other(
                "Terminal Monkey certificate fingerprint mismatch.",
            ));
        }
        let der = signing::CERTIFICATE;
        // Windows allocates and owns the returned copy until CertFreeCertificateContext.
        let raw = unsafe {
            CertCreateCertificateContext(X509_ASN_ENCODING, der.as_ptr(), der.len() as u32)
        };
        if raw.is_null() {
            return Err(io::Error::last_os_error());
        }
        Ok(Self(raw))
    }
}
impl Store {
    fn wrap(raw: HCERTSTORE) -> io::Result<Self> {
        if raw.is_null() {
            Err(io::Error::last_os_error())
        } else {
            Ok(Self(raw))
        }
    }
    fn root(write: bool) -> io::Result<Self> {
        // Observe the machine collection including policy. Only modify the local physical store.
        let (provider, access) = if write {
            (CERT_STORE_PROV_SYSTEM_REGISTRY_W, 0)
        } else {
            (CERT_STORE_PROV_SYSTEM_W, CERT_STORE_READONLY_FLAG)
        };
        Self::wrap(unsafe {
            CertOpenStore(
                provider,
                0,
                0,
                CERT_SYSTEM_STORE_LOCAL_MACHINE | CERT_STORE_OPEN_EXISTING_FLAG | access,
                w!("ROOT").as_ptr().cast(),
            )
        })
    }
    fn find(&self) -> io::Result<Option<Cert>> {
        let mut raw = ptr::null_mut();
        loop {
            // Enumeration frees the previous context. Only an exact DER match escapes this loop.
            raw = unsafe { CertEnumCertificatesInStore(self.0, raw) };
            if raw.is_null() {
                let e = io::Error::last_os_error();
                return if e.raw_os_error() == Some(CRYPT_E_NOT_FOUND) {
                    Ok(None)
                } else {
                    Err(e)
                };
            }
            let c = unsafe { &*raw };
            if c.cbCertEncoded as usize == signing::CERTIFICATE.len()
                && !c.pbCertEncoded.is_null()
                && unsafe { std::slice::from_raw_parts(c.pbCertEncoded, c.cbCertEncoded as usize) }
                    == signing::CERTIFICATE
            {
                return Ok(Some(Cert(raw)));
            }
        }
    }
    fn state(&self) -> io::Result<State> {
        Ok(match self.find()? {
            None => State::Absent,
            Some(cert) if cert.managed() => State::Managed,
            Some(_) => State::External,
        })
    }
    fn change(&self, change: Change) -> io::Result<()> {
        match (change, self.find()?) {
            (Change::Add, None) => {
                let cert = Cert::pinned()?;
                let mut marker = OWNER.to_vec();
                let blob = CRYPT_INTEGER_BLOB {
                    pbData: marker.as_mut_ptr(),
                    cbData: marker.len() as u32,
                };
                // Mark the temporary context first. ADD_NEW cannot overwrite an existing entry.
                unsafe {
                    if CertSetCertificateContextProperty(
                        cert.0,
                        OWNER_PROPERTY,
                        0,
                        (&raw const blob).cast(),
                    ) == 0
                        || !cert.managed()
                        || CertAddCertificateContextToStore(
                            self.0,
                            cert.0,
                            CERT_STORE_ADD_NEW,
                            ptr::null_mut(),
                        ) == 0
                    {
                        return Err(io::Error::last_os_error());
                    }
                }
            }
            (Change::Remove, Some(cert)) if cert.managed() => {
                let raw = cert.0;
                // CertDeleteCertificateFromStore consumes the context even on failure.
                std::mem::forget(cert);
                if unsafe { CertDeleteCertificateFromStore(raw) } == 0 {
                    return Err(io::Error::last_os_error());
                }
            }
            _ => {
                return Err(io::Error::other(
                    "Certificate state changed or is not managed by MonkeyRoam. No changes made.",
                ))
            }
        }
        Ok(())
    }
}
fn prompt(change: Change, admin: bool) -> String {
    let title=match change {
        Change::Add=>"Trust Terminal Monkey on this PC? This is optional.\n\nWindows will trust other software signed with this key for all users. MonkeyRoam will add the public code-signing certificate to Local Machine → Trusted Root Certification Authorities. Only continue on a PC you administer. MonkeyRoam and signed updates work without this change.",
        Change::Remove=>"Remove Terminal Monkey trust from this PC?\n\nThis removes the certificate added by MonkeyRoam for all users. Windows may warn about MonkeyRoam and other software signed with this key. MonkeyRoam’s own signature checks remain active.",
    };
    let action = if admin {
        "Approve this change as administrator?"
    } else {
        "Continue to administrator approval?"
    };
    format!("{title}\n\nCompare this SHA-256 fingerprint with a separately trusted copy before continuing.\n{PIN}\n\n{action}")
}
fn matches_pin(value: &str) -> bool {
    value == PIN
}
fn verify_self() -> io::Result<(std::path::PathBuf, std::fs::File)> {
    let path = std::env::current_exe()?;
    let guard = OpenOptions::new().read(true).share_mode(1).open(&path)?;
    if !matches_pin(&signing::fingerprint()) || !signing::embedded(&path, &guard) {
        return Err(io::Error::other("Cannot verify the Terminal Monkey signature and certificate fingerprint. No changes made."));
    }
    Ok((path, guard))
}
fn elevate(change: Change, wait: bool) -> io::Result<()> {
    let (path, _guard) = verify_self()?;
    let exe = wide(&path);
    let args = wide(std::path::Path::new(if change == Change::Add {
        ADD
    } else {
        REMOVE
    }));
    let mut launch = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC,
        lpVerb: w!("runas"),
        lpFile: PCWSTR(exe.as_ptr()),
        lpParameters: PCWSTR(args.as_ptr()),
        nShow: 1,
        ..Default::default()
    };
    // Only the verified executable is launched, with one constant verb.
    unsafe {
        ShellExecuteExW(&mut launch).map_err(io::Error::other)?;
        if !launch.hProcess.is_invalid() {
            if wait {
                WaitForSingleObject(launch.hProcess, INFINITE);
            }
            let _ = CloseHandle(launch.hProcess);
        }
    }
    Ok(())
}
fn offer(state: State, setup: bool) -> Option<Change> {
    match state {
        State::Absent => Some(Change::Add),
        State::Managed if !setup => Some(Change::Remove),
        _ => None,
    }
}
fn review(setup: bool) -> io::Result<()> {
    let Some(change) = offer(Store::root(false)?.state()?, setup) else {
        if !setup {
            ask(&format!("{EXTERNAL}\n\nSHA-256\n{PIN}"), false);
        }
        return Ok(());
    };
    if ask(&prompt(change, false), true) {
        elevate(change, setup)?;
    }
    Ok(())
}
pub fn manage(setup: bool) {
    if let Err(e) = review(setup) {
        ask(
            &format!(
                "Optional certificate setup did not complete. MonkeyRoam remains available.\n\n{e}"
            ),
            false,
        );
    }
}
fn authorized(change: Change) -> io::Result<()> {
    if !unsafe { IsUserAnAdmin() }.as_bool() {
        return Err(io::Error::other("Administrator approval is required."));
    }
    let (_path, _guard) = verify_self()?;
    if !ask(&prompt(change, true), true) {
        return Ok(());
    }
    let (before,after,message)=match change{
        Change::Add=>(State::Absent,State::Managed,"Windows now trusts Terminal Monkey on this PC. To remove this trust, open MonkeyRoam Settings → About and updates → Manage trust."),
        Change::Remove=>(State::Managed,State::Absent,"Removed the Terminal Monkey certificate installed by MonkeyRoam."),
    };
    if Store::root(false)?.state()? != before {
        return Err(io::Error::other(
            "Trust changed during review. No changes made.",
        ));
    }
    Store::root(true)?.change(change)?;
    if Store::root(false)?.state()? != after {
        return Err(io::Error::other(
            "Could not verify the new trust state. Check the Local Machine certificate store.",
        ));
    }
    ask(message, false);
    Ok(())
}
// Dispatch before normal startup. Direct invocation still requires a signed
// binary, an administrator token, the exact fingerprint and explicit approval.
pub fn handle_request() -> bool {
    let mut args = std::env::args_os().skip(1);
    let change = match args.next().as_deref().and_then(|v| v.to_str()) {
        Some(ADD) => Change::Add,
        Some(REMOVE) => Change::Remove,
        _ => return false,
    };
    if args.next().is_some() {
        std::process::exit(2);
    }
    if let Err(e) = authorized(change) {
        ask(&format!("Certificate change failed.\n\n{e}"), false);
        std::process::exit(1);
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    fn memory() -> Store {
        Store::wrap(unsafe { CertOpenStore(CERT_STORE_PROV_MEMORY, 0, 0, 0, ptr::null()) }).unwrap()
    }
    #[test]
    fn exact_pin_and_consent() {
        assert!(matches_pin(&signing::fingerprint()));
        assert!(!matches_pin(&PIN.replacen('7', "6", 1)));
        assert!(!matches_pin(&PIN[1..]));
        for change in [Change::Add, Change::Remove] {
            assert!(prompt(change, false).contains(PIN));
            assert!(prompt(change, true).contains("administrator"));
            assert!(prompt(change, false).contains("all users"));
        }
        assert_eq!(offer(State::Absent, true), Some(Change::Add));
        assert_eq!(offer(State::Absent, false), Some(Change::Add));
        assert_eq!(offer(State::Managed, true), None);
        assert_eq!(offer(State::Managed, false), Some(Change::Remove));
        assert_eq!(offer(State::External, true), None);
        assert_eq!(offer(State::External, false), None);
        // Cargo's test binary is unsigned and must never be able to request elevation.
        assert!(verify_self().is_err());
    }
    #[test]
    fn isolated_add_remove_and_duplicate() {
        let store = memory();
        assert_eq!(store.state().unwrap(), State::Absent);
        assert!(store.change(Change::Remove).is_err());
        store.change(Change::Add).unwrap();
        assert_eq!(store.state().unwrap(), State::Managed);
        assert!(store.change(Change::Add).is_err());
        store.change(Change::Remove).unwrap();
        assert_eq!(store.state().unwrap(), State::Absent);
        assert!(store.change(Change::Remove).is_err());
    }
    #[test]
    fn preserves_external_certificate() {
        let store = memory();
        let cert = Cert::pinned().unwrap();
        assert_ne!(
            unsafe {
                CertAddCertificateContextToStore(
                    store.0,
                    cert.0,
                    CERT_STORE_ADD_NEW,
                    ptr::null_mut(),
                )
            },
            0
        );
        assert!(store.change(Change::Add).is_err());
        assert!(store.change(Change::Remove).is_err());
        assert_eq!(store.state().unwrap(), State::External);
    }
    #[test]
    fn marker_survives_reopen() {
        let dir = std::env::temp_dir().join(format!("MonkeyRoam-cert-{:032x}", unsafe {
            windows::Win32::System::Com::CoCreateGuid()
                .unwrap()
                .to_u128()
        }));
        std::fs::create_dir(&dir).unwrap();
        let path = dir.join("isolated.sst");
        let name = wide(&path);
        let open = || {
            Store::wrap(unsafe {
                CertOpenStore(
                    CERT_STORE_PROV_FILENAME_W,
                    0,
                    0,
                    CERT_FILE_STORE_COMMIT_ENABLE_FLAG,
                    name.as_ptr().cast(),
                )
            })
            .unwrap()
        };
        open().change(Change::Add).unwrap();
        assert_eq!(open().state().unwrap(), State::Managed);
        open().change(Change::Remove).unwrap();
        assert_eq!(open().state().unwrap(), State::Absent);
        std::fs::remove_file(path).unwrap();
        std::fs::remove_dir(dir).unwrap();
    }
    #[test]
    fn machine_store_is_readable() {
        let state = Store::root(false).unwrap().state().unwrap();
        if std::env::var_os("ORBIT_TEST_EXTERNAL_CERT").is_some() {
            assert_eq!(state, State::External);
        }
    }
}
