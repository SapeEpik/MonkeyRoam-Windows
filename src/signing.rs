// SPDX-License-Identifier: MPL-2.0
//! Orbit release policy. A detached signature authenticates the complete file,
//! including PE fields excluded by Authenticode. Neither pin comes from GitHub.
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    os::windows::{ffi::OsStrExt, io::AsRawHandle},
    path::Path,
};
use windows_sys::Win32::{
    Foundation::CERT_E_UNTRUSTEDROOT,
    Security::{Cryptography::CertVerifyTimeValidity, WinTrust::*},
};

pub(crate) const CERTIFICATE: &[u8] = include_bytes!("../assets/TerminalMonkey.cer");
const PUBLIC_KEY: &[u8] = include_bytes!("../assets/TerminalMonkey.rsa.der");
pub const LENGTH: usize = 384;
pub fn fingerprint() -> String {
    Sha256::digest(CERTIFICATE)
        .iter()
        .map(|b| format!("{b:02X}"))
        .collect()
}

pub fn message(version: &str, name: &str, size: u64, hash: &str) -> String {
    format!("Terminal Monkey/Orbit/update/v1\n{version}\n{name}\n{size}\n{hash}\n")
}
pub fn verify(version: &str, name: &str, size: u64, hash: &str, signature: &[u8]) -> bool {
    use ring::signature::{UnparsedPublicKey, RSA_PSS_2048_8192_SHA256};
    signature.len() == LENGTH
        && UnparsedPublicKey::new(&RSA_PSS_2048_8192_SHA256, PUBLIC_KEY)
            .verify(message(version, name, size, hash).as_bytes(), signature)
            .is_ok()
}

// This is a private leaf pin, never a request to add a root or change machine trust.
// WinVerifyTrust checks the embedded PE signature. Only the expected self-signed
// chain error is permitted, and only for the exact current certificate.
pub fn embedded(path: &Path, file: &File) -> bool {
    let name: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    let mut info = WINTRUST_FILE_INFO {
        cbStruct: std::mem::size_of::<WINTRUST_FILE_INFO>() as u32,
        pcwszFilePath: name.as_ptr(),
        hFile: file.as_raw_handle(),
        ..Default::default()
    };
    let mut data = WINTRUST_DATA {
        cbStruct: std::mem::size_of::<WINTRUST_DATA>() as u32,
        dwUIChoice: WTD_UI_NONE,
        dwUnionChoice: WTD_CHOICE_FILE,
        Anonymous: WINTRUST_DATA_0 { pFile: &mut info },
        dwStateAction: WTD_STATEACTION_VERIFY,
        dwProvFlags: WTD_CACHE_ONLY_URL_RETRIEVAL | WTD_REVOCATION_CHECK_NONE,
        ..Default::default()
    };
    let mut policy = WINTRUST_ACTION_GENERIC_VERIFY_V2;
    // The UTF-16 name, file handle and parameter structures outlive both calls.
    // The provider owns its chain and leaf until WTD_STATEACTION_CLOSE.
    unsafe {
        let status = WinVerifyTrust(std::ptr::null_mut(), &mut policy, (&raw mut data).cast());
        let pinned = || -> Option<bool> {
            if !matches!(status, 0 | CERT_E_UNTRUSTEDROOT) || data.hWVTStateData.is_null() {
                return None;
            }
            let provider = WTHelperProvDataFromStateData(data.hWVTStateData);
            if provider.is_null() {
                return None;
            }
            let signer = WTHelperGetProvSignerFromChain(provider, 0, 0, 0);
            if signer.is_null() {
                return None;
            }
            let leaf = WTHelperGetProvCertFromChain(signer, 0)
                .as_ref()?
                .pCert
                .as_ref()?;
            Some(
                !leaf.pbCertEncoded.is_null()
                    && !leaf.pCertInfo.is_null()
                    && leaf.cbCertEncoded as usize == CERTIFICATE.len()
                    && std::slice::from_raw_parts(leaf.pbCertEncoded, CERTIFICATE.len())
                        == CERTIFICATE
                    && CertVerifyTimeValidity(std::ptr::null(), leaf.pCertInfo) == 0,
            )
        };
        let ok = pinned() == Some(true);
        data.dwStateAction = WTD_STATEACTION_CLOSE;
        WinVerifyTrust(std::ptr::null_mut(), &mut policy, (&raw mut data).cast());
        ok
    }
}
