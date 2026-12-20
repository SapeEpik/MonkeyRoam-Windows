// SPDX-License-Identifier: MPL-2.0
//! User-initiated updates from the private stable GitHub channel only.
use crate::{egui, signing};
const BAD_SIGNATURE: &str =
    "Terminal Monkey signature missing or invalid. MonkeyRoam was left unchanged.";
use reqwest::{
    blocking::{Client, Response},
    redirect::Policy,
    Url,
};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    os::windows::{ffi::OsStrExt, fs::OpenOptionsExt, process::CommandExt},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        atomic::{AtomicU64, Ordering},
        mpsc, Arc,
    },
    time::Duration,
};
use windows::{
    core::{w, PCWSTR},
    Win32::Storage::FileSystem::*,
};
use zeroize::Zeroizing;
type Result<T> = std::result::Result<T, String>;
const VERSION: &str = env!("CARGO_PKG_VERSION");
const API: &str = "https://api.github.com/repos/SapeEpik/MonkeyRoam-Windows/releases";
#[cfg(target_arch = "aarch64")]
const ASSET: &str = "Orbit-arm64.exe";
#[cfg(target_arch = "x86_64")]
const ASSET: &str = "Orbit.exe";
#[cfg(target_arch = "aarch64")]
const MACHINE: &[u8; 6] = b"PE\0\0\x64\xaa";
#[cfg(target_arch = "x86_64")]
const MACHINE: &[u8; 6] = b"PE\0\0\x64\x86";
const LIMIT: u64 = 128 * 1024 * 1024;
const AUTH: &str = "Sign in to GitHub with repository access or use a read-only token.";
const INVALID: &str = "Invalid release metadata. No changes were made.";
const NET: &str = "GitHub request failed. Check your connection and try again.";

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    draft: bool,
    prerelease: bool,
    assets: Vec<Asset>,
}
#[derive(Deserialize)]
struct Asset {
    id: u64,
    name: String,
    size: u64,
    digest: Option<String>,
    state: String,
}
#[derive(Clone, Debug)]
struct Candidate {
    version: String,
    id: u64,
    size: u64,
    hash: String,
    sig_id: u64,
    signature: Vec<u8>,
}

fn version(s: &str) -> Result<[u16; 3]> {
    let mut nums = [0; 3];
    let mut parts = s.split('.');
    for n in &mut nums {
        let p = parts.next().ok_or(INVALID)?;
        *n = p.parse().map_err(|_| INVALID)?;
        if n.to_string() != p {
            return Err(INVALID.into());
        }
    }
    if parts.next().is_some() {
        return Err(INVALID.into());
    }
    Ok(nums)
}
fn parse(raw: &[u8], current: &str) -> Result<Option<Candidate>> {
    let r: Release = serde_json::from_slice(raw).map_err(|_| INVALID)?;
    if r.draft || r.prerelease {
        return Err(INVALID.into());
    }
    let tag = r.tag_name.strip_prefix('v').ok_or(INVALID)?;
    if version(tag)? <= version(current)? {
        return Ok(None);
    }
    let sidecar = format!("{ASSET}.sig");
    let mut signatures = r.assets.iter().filter(|a| a.name == sidecar);
    let sig = signatures.next().ok_or(BAD_SIGNATURE)?;
    if sig.state != "uploaded"
        || sig.id == 0
        || sig.size != signing::LENGTH as u64
        || signatures.next().is_some()
    {
        return Err(BAD_SIGNATURE.into());
    }
    let mut matches = r.assets.iter().filter(|a| a.name == ASSET);
    let a = matches.next().ok_or(INVALID)?;
    let hash = a
        .digest
        .as_deref()
        .and_then(|d| d.strip_prefix("sha256:"))
        .ok_or(INVALID)?;
    if a.state != "uploaded"
        || matches.next().is_some()
        || a.id == 0
        || a.id == sig.id
        || !(1024..=LIMIT).contains(&a.size)
        || hash.len() != 64
        || !hash.bytes().all(|b| b.is_ascii_hexdigit())
    {
        return Err(INVALID.into());
    }
    Ok(Some(Candidate {
        version: tag.into(),
        id: a.id,
        sig_id: sig.id,
        signature: Vec::new(),
        size: a.size,
        hash: hash.to_ascii_lowercase(),
    }))
}

// Use the installed GitHub sign-in helper directly, never a repository's git config.
fn github() -> Result<Zeroizing<String>> {
    let mut proc = Command::new(r"C:\Program Files\Git\mingw64\bin\git-credential-manager.exe")
        .current_dir(r"C:\Program Files\Git")
        .arg("get")
        .creation_flags(0x08000000)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| "Git Credential Manager unavailable. Use a read-only GitHub token below.")?;
    proc.stdin
        .take()
        .ok_or(AUTH)?
        .write_all(b"protocol=https\nhost=github.com\n\n")
        .map_err(|_| AUTH)?;
    let output = proc.wait_with_output().map_err(|_| AUTH)?;
    let secret = Zeroizing::new(output.stdout);
    if !output.status.success() {
        return Err(AUTH.into());
    }
    let token = std::str::from_utf8(&secret)
        .map_err(|_| AUTH)?
        .lines()
        .find_map(|s| s.strip_prefix("password="))
        .filter(|s| !s.is_empty())
        .ok_or(AUTH)?;
    Ok(Zeroizing::new(token.to_owned()))
}
fn http() -> Result<Client> {
    Client::builder()
        .user_agent(concat!("MonkeyRoam/", env!("CARGO_PKG_VERSION")))
        .https_only(true)
        .redirect(Policy::none())
        .referer(false)
        .connect_timeout(Duration::from_secs(12))
        .timeout(Duration::from_secs(150))
        .build()
        .map_err(|_| NET.into())
}
fn asset_url(url: &str) -> Result<Url> {
    let u = Url::parse(url).map_err(|_| INVALID)?;
    if u.scheme() != "https"
        || !matches!(
            u.host_str(),
            Some("release-assets.githubusercontent.com" | "objects.githubusercontent.com")
        )
        || u.port().is_some()
        || !u.username().is_empty()
        || u.password().is_some()
    {
        return Err(INVALID.into());
    }
    Ok(u)
}
fn get(token: &str, id: Option<u64>) -> Result<Response> {
    let client = http()?;
    let (path, accept) = match id {
        None => ("latest".to_owned(), "application/vnd.github+json"),
        Some(n) => (format!("assets/{n}"), "application/octet-stream"),
    };
    let mut r = client
        .get(format!("{API}/{path}"))
        .header("Accept", accept)
        .bearer_auth(token)
        .send()
        .map_err(|_| NET)?;
    if id.is_some() && r.status().is_redirection() {
        let url = asset_url(
            r.headers()
                .get("location")
                .and_then(|h| h.to_str().ok())
                .ok_or(INVALID)?,
        )?;
        // Never forward the GitHub bearer token to storage.
        r = client.get(url).send().map_err(|_| NET)?;
    }
    match r.status().as_u16() {
        200 => Ok(r),
        401 | 403 | 404 => Err(AUTH.into()),
        _ => Err(NET.into()),
    }
}
fn check(token: &str, current: &str) -> Result<Option<Candidate>> {
    let mut json = Vec::new();
    get(token, None)?
        .take(1024 * 1024 + 1)
        .read_to_end(&mut json)
        .map_err(|_| NET)?;
    if json.len() > 1024 * 1024 {
        return Err(INVALID.into());
    }
    let mut candidate = parse(&json, current)?;
    if let Some(c) = &mut candidate {
        get(token, Some(c.sig_id))?
            .take(signing::LENGTH as u64 + 1)
            .read_to_end(&mut c.signature)
            .map_err(|_| NET)?;
        verify_release(c)?;
    }
    Ok(candidate)
}

fn wide(path: &Path) -> Vec<u16> {
    path.as_os_str().encode_wide().chain([0]).collect()
}
fn file_version(path: &Path) -> Result<[u16; 3]> {
    let path = wide(path);
    let name = PCWSTR(path.as_ptr());
    // The aligned resource buffer owns the returned fixed-info block.
    unsafe {
        let len = GetFileVersionInfoSizeW(name, None);
        if len == 0 || len > 1024 * 1024 {
            return Err(INVALID.into());
        }
        let mut buf = vec![0u32; len.div_ceil(4) as usize];
        GetFileVersionInfoW(name, 0, len, buf.as_mut_ptr().cast()).map_err(|_| INVALID)?;
        let mut ptr = std::ptr::null_mut();
        let mut size = 0;
        if !VerQueryValueW(buf.as_ptr().cast(), w!("\\"), &mut ptr, &mut size).as_bool()
            || ptr.is_null()
            || (size as usize) < std::mem::size_of::<VS_FIXEDFILEINFO>()
        {
            return Err(INVALID.into());
        }
        let v = ptr.cast::<VS_FIXEDFILEINFO>().read_unaligned();
        if v.dwSignature != 0xfeef04bd || v.dwFileVersionLS as u16 != 0 {
            return Err(INVALID.into());
        }
        Ok([
            (v.dwFileVersionMS >> 16) as u16,
            v.dwFileVersionMS as u16,
            (v.dwFileVersionLS >> 16) as u16,
        ])
    }
}
fn digest(data: &[u8]) -> String {
    Sha256::digest(data)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}
fn verify_release(c: &Candidate) -> Result<()> {
    if !signing::verify(&c.version, ASSET, c.size, &c.hash, &c.signature) {
        return Err(BAD_SIGNATURE.into());
    }
    Ok(())
}
fn validate(data: &[u8], c: &Candidate) -> Result<()> {
    validate_binary(data, c)?;
    verify_release(c)
}
fn validate_binary(data: &[u8], c: &Candidate) -> Result<()> {
    if data.len() as u64 != c.size || digest(data) != c.hash {
        return Err("Update size or SHA-256 mismatch. MonkeyRoam was left unchanged.".into());
    }
    let offset = data
        .get(60..64)
        .and_then(|b| b.try_into().ok())
        .map(u32::from_le_bytes)
        .ok_or(INVALID)? as usize;
    if !data.starts_with(b"MZ") || data.get(offset..offset + 6) != Some(MACHINE) {
        return Err("The update is not a Windows executable for this architecture.".into());
    }
    Ok(())
}

// MoveFileW never overwrites an existing name, including during recovery.
fn move_new(from: &Path, to: &Path) -> io::Result<()> {
    unsafe {
        MoveFileW(PCWSTR(wide(from).as_ptr()), PCWSTR(wide(to).as_ptr())).map_err(io::Error::other)
    }
}
struct Stage {
    path: PathBuf,
    guard: Option<File>,
}
impl Drop for Stage {
    fn drop(&mut self) {
        self.guard.take();
        if !self.path.as_os_str().is_empty() {
            let _ = fs::remove_file(&self.path);
        }
    }
}
fn stage(target: &Path, c: &Candidate, mut input: impl Read, count: &AtomicU64) -> Result<Stage> {
    let mut bytes = Vec::with_capacity(c.size as usize);
    let mut buf = [0; 65536];
    loop {
        let n = input.read(&mut buf).map_err(|_| NET)?;
        if n == 0 {
            break;
        }
        if bytes.len() + n > c.size as usize {
            return Err(INVALID.into());
        }
        bytes.extend_from_slice(&buf[..n]);
        count.store(bytes.len() as u64, Ordering::Relaxed);
    }
    validate(&bytes, c)?;
    let id = unsafe { windows::Win32::System::Com::CoCreateGuid() }
        .map_err(|_| INVALID)?
        .to_u128();
    let path = target.with_file_name(format!(".orbit-{id:032x}.tmp"));
    let mut file = OpenOptions::new()
        .create_new(true)
        .write(true)
        .share_mode(0)
        .open(&path)
        .map_err(|_| "MonkeyRoam needs a writable installation folder.")?;
    let mut tmp = Stage { path, guard: None };
    let saved = file.write_all(&bytes).and_then(|_| file.sync_all());
    drop(file);
    saved.map_err(|_| "Could not save update. Check free disk space.")?;
    drop(bytes);
    let mut guard = OpenOptions::new()
        .read(true)
        .share_mode(1 | 4)
        .open(&tmp.path)
        .map_err(|_| INVALID)?;
    let mut stored = Vec::new();
    (&mut guard)
        .take(c.size + 1)
        .read_to_end(&mut stored)
        .map_err(|_| INVALID)?;
    validate(&stored, c)?;
    if !signing::embedded(&tmp.path, &guard) {
        return Err(BAD_SIGNATURE.into());
    }
    if file_version(&tmp.path)? != version(&c.version)? {
        return Err("Executable version does not match the release.".into());
    }
    tmp.guard = Some(guard);
    Ok(tmp)
}
fn swap(
    target: &Path,
    tmp: &mut Stage,
    backup: &Path,
    launch: impl FnOnce(&Path) -> io::Result<()>,
) -> Result<()> {
    move_new(target, backup)
        .map_err(|_| "Cannot move MonkeyRoam. Close other copies and check folder permissions.")?;
    let restore = || {
        move_new(backup, target).map_err(|_| {
            format!(
                "Recovery needed. The original executable is at {}",
                backup.display()
            )
        })
    };
    if move_new(&tmp.path, target).is_err() {
        restore()?;
        return Err("Update blocked. Original restored.".into());
    }
    if launch(target).is_err() {
        move_new(target, &tmp.path)
            .map_err(|_| format!("Restart failed. Reopen {}", backup.display()))?;
        restore()?;
        return Err("Restart failed. Original restored.".into());
    }
    tmp.path.clear();
    Ok(())
}
fn launch_verified(path: &Path, c: &Candidate) -> io::Result<()> {
    // Re-open the final name without write/delete sharing through CreateProcess.
    // The verified temporary file may have sat waiting for user confirmation.
    let locked = OpenOptions::new().read(true).share_mode(1).open(path)?;
    let mut bytes = Vec::new();
    (&locked).take(c.size + 1).read_to_end(&mut bytes)?;
    validate(&bytes, c).map_err(io::Error::other)?;
    if !signing::embedded(path, &locked) {
        return Err(io::Error::other(BAD_SIGNATURE));
    }
    Command::new(path)
        .arg("--after-update")
        .arg(std::process::id().to_string())
        .spawn()
        .map(|_| ())
}
fn install(tmp: &mut Stage, c: &Candidate) -> Result<()> {
    let target = std::env::current_exe().map_err(|_| INVALID)?;
    if file_version(&target)? != version(VERSION)? {
        return Err("MonkeyRoam has changed. Reopen the current copy.".into());
    }
    let backup = target.with_extension(format!("previous-{VERSION}.exe"));
    if backup.exists() {
        return Err(format!(
            "Move the existing backup first: {}",
            backup.display()
        ));
    }
    swap(&target, tmp, &backup, |path| launch_verified(path, c))
}

pub(crate) fn wait_for_exit(pid: u32) {
    use windows::Win32::{
        Foundation::CloseHandle,
        System::Threading::{OpenProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE},
    };
    unsafe {
        if let Ok(handle) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) {
            WaitForSingleObject(handle, 15000);
            let _ = CloseHandle(handle);
        }
    }
}

#[derive(Default)]
enum Step {
    #[default]
    Idle,
    Current,
    Available(Candidate, Zeroizing<String>),
    Ready(Candidate, Stage),
    Error(String),
}

#[derive(Default)]
pub(crate) struct Updates {
    step: Step,
    work: Option<mpsc::Receiver<Step>>,
    bytes: Arc<AtomicU64>,
    total: u64,
    token: Zeroizing<String>,
    manual: bool,
    error: String,
    restarting: bool,
}
use crate::progress::percent as download_percent;
pub(crate) fn update_bar(ui: &mut egui::Ui, bytes: u64, total: u64) {
    let percent = download_percent(bytes, total);
    let status = match percent {
        None => "Checking GitHub…".to_owned(),
        Some(100) => "Verifying update…".to_owned(),
        Some(p) => format!("Downloading MonkeyRoam   {p}%"),
    };
    ui.horizontal_wrapped(|ui| {
        ui.label(egui::RichText::new(&status).color(crate::view::ink()));
        if total > 0 {
            ui.weak(format!(
                "{} / {}",
                crate::details::size(bytes.min(total)),
                crate::details::size(total)
            ));
        }
    });
    crate::progress::bar(ui, &status, bytes, total, true);
}
#[test]
fn progress_handles_check_download_and_verification() {
    assert_eq!(download_percent(0, 0), None);
    assert_eq!(download_percent(0, 10), Some(0));
    assert_eq!(download_percent(81, 100), Some(81));
    assert_eq!(download_percent(u64::MAX - 1, u64::MAX), Some(99));
    assert_eq!(download_percent(10, 10), Some(100));
    assert_eq!(download_percent(12, 10), Some(100));
    let ctx = egui::Context::default();
    for width in [140., 360., 1024.] {
        let _ = ctx.run(Default::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                ui.set_width(width);
                for (n, total) in [(0, 0), (0, 10), (8, 10), (10, 10)] {
                    update_bar(ui, n, total);
                }
            });
        });
    }
}
impl Updates {
    fn start(&mut self, total: u64, f: impl FnOnce(&AtomicU64) -> Result<Step> + Send + 'static) {
        let (tx, rx) = mpsc::channel();
        self.work = Some(rx);
        self.total = total;
        self.bytes = Arc::default();
        self.error.clear();
        let count = self.bytes.clone();
        std::thread::spawn(move || {
            let _ = tx.send(f(&count).unwrap_or_else(Step::Error));
        });
    }
    pub(super) fn poll(&mut self, ctx: &egui::Context, blocked: bool) {
        self.advance(ctx, blocked, install);
    }
    fn advance(
        &mut self,
        ctx: &egui::Context,
        blocked: bool,
        apply: impl FnOnce(&mut Stage, &Candidate) -> Result<()>,
    ) {
        if self.restarting || !self.error.is_empty() {
            return;
        }
        if let Some(rx) = &self.work {
            match rx.try_recv() {
                Ok(next) => self.step = next,
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.step = Step::Error("Update interrupted. Retry.".into())
                }
                Err(mpsc::TryRecvError::Empty) => {
                    ctx.request_repaint_after(Duration::from_millis(100));
                    return;
                }
            }
            self.work = None;
            ctx.request_repaint();
        }
        if let Step::Ready(c, tmp) = &mut self.step {
            if blocked {
                return;
            }
            match apply(tmp, c) {
                Ok(()) => {
                    self.restarting = true;
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
                Err(e) => self.error = e,
            }
        }
    }
    pub fn ui(&mut self, ui: &mut egui::Ui, blocked: Option<&str>) {
        if self.work.is_some() {
            ui.ctx().request_repaint_after(Duration::from_millis(100));
            update_bar(ui, self.bytes.load(Ordering::Relaxed), self.total);
            return;
        }
        match &mut self.step {
            Step::Idle | Step::Current | Step::Error(_) => {
                if let Step::Error(msg) = &self.step {
                    ui.colored_label(ui.visuals().error_fg_color, msg);
                }
                if matches!(self.step, Step::Current) {
                    ui.label("You’re up to date.");
                }
                ui.weak("Private GitHub releases · Use Git Credential Manager or a token with read-only Contents access.");
                if ui
                    .checkbox(&mut self.manual, "Use a temporary GitHub token")
                    .changed()
                {
                    self.token = Default::default();
                }
                if self.manual {
                    ui.add(
                        egui::TextEdit::singleline(&mut *self.token)
                            .password(true)
                            .hint_text("Token for SapeEpik/MonkeyRoam-Windows"),
                    );
                }
                if ui
                    .add_enabled(
                        !self.manual || !self.token.trim().is_empty(),
                        egui::Button::new("Check for updates"),
                    )
                    .clicked()
                {
                    let token = self.manual.then(|| std::mem::take(&mut self.token));
                    self.start(0, move |_| {
                        let key = match token {
                            Some(k) => k,
                            None => github()?,
                        };
                        Ok(match check(key.trim(), VERSION)? {
                            None => Step::Current,
                            Some(c) => Step::Available(c, key),
                        })
                    });
                }
            }
            Step::Available(c, token) => {
                ui.label(format!(
                    "MonkeyRoam {} is available · {:.1} MB",
                    c.version,
                    c.size as f64 / 1e6
                ));
                ui.weak("Release details signed by Terminal Monkey")
                    .on_hover_text(format!(
                        "Pinned certificate SHA-256\n{}",
                        signing::fingerprint()
                    ));
                ui.weak("MonkeyRoam will verify the download, keep a backup and restart automatically. Keep Settings open until MonkeyRoam restarts.");
                if let Some(reason) = blocked {
                    ui.label(reason);
                }
                if ui
                    .add_enabled(blocked.is_none(), egui::Button::new("Update and restart"))
                    .clicked()
                {
                    let c = c.clone();
                    let key = std::mem::take(token);
                    self.step = Step::Idle;
                    self.start(c.size, move |count| {
                        let target = std::env::current_exe().map_err(|_| INVALID)?;
                        let tmp = stage(&target, &c, get(key.trim(), Some(c.id))?, count)?;
                        Ok(Step::Ready(c, tmp))
                    });
                }
            }
            Step::Ready(c, _) => {
                ui.label(format!(
                    "MonkeyRoam {} · Terminal Monkey and SHA-256 verified",
                    c.version
                ));
                if let Some(reason) = blocked {
                    ui.label(reason);
                }
                if !self.error.is_empty() {
                    ui.colored_label(ui.visuals().error_fg_color, &self.error);
                }
            }
        }
        if matches!(self.step, Step::Ready(..) | Step::Available(..))
            && !self.restarting
            && ui.button("Discard update").clicked()
        {
            *self = Self::default();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn meta() -> serde_json::Value {
        serde_json::json!({"tag_name":"v0.12.0","draft":false,"prerelease":false,
       "assets":[{"name":ASSET,"state":"uploaded","size":30000000,"id":2,"digest":format!("sha256:{}","ab".repeat(32))},{"name":format!("{ASSET}.sig"),"state":"uploaded","size":384,"id":3}]})
    }
    #[test]
    fn signed_patch_requires_newer_version_and_matching_asset() {
        let mut v = meta();
        v["tag_name"] = "v0.12.1".into();
        let data = v.to_string();
        let c = parse(data.as_bytes(), "0.12.0").unwrap().unwrap();
        assert_eq!(c.version, "0.12.1");
        assert_eq!((c.id, c.sig_id), (2, 3));
        assert!(verify_release(&c).is_err());
        assert!(parse(data.as_bytes(), "0.12.1").unwrap().is_none());
        assert!(parse(data.as_bytes(), "0.12.2").unwrap().is_none());
    }
    #[test]
    fn signature_metadata_is_mandatory() {
        let reject =
            |v: &serde_json::Value| assert!(parse(v.to_string().as_bytes(), "0.11.18").is_err());
        let mut v = meta();
        let sig = v["assets"].as_array_mut().unwrap().pop().unwrap();
        reject(&v);
        v["assets"]
            .as_array_mut()
            .unwrap()
            .extend([sig.clone(), sig]);
        reject(&v);
        for (field, val) in [
            ("id", 0.into()),
            ("id", 2.into()),
            ("state", "new".into()),
            ("size", 383.into()),
            ("size", 385.into()),
            ("name", "Orbit-setup.exe.sig".into()),
        ] {
            let mut v = meta();
            v["assets"][1][field] = val;
            reject(&v);
        }
        let mut c = parse(meta().to_string().as_bytes(), "0.11.18")
            .unwrap()
            .unwrap();
        for n in [0, 383, 384, 385] {
            c.signature = vec![0; n];
            assert!(verify_release(&c).is_err());
        }
        let p = std::env::current_exe().unwrap();
        assert!(!signing::embedded(&p, &File::open(&p).unwrap()));
    }
    #[test]
    #[ignore = "requires packaged release"]
    fn signed_release_fixture() {
        let p = PathBuf::from(std::env::var_os("ORBIT_SIGNED_FIXTURE").unwrap()).join(ASSET);
        let mut data = fs::read(&p).unwrap();
        let mut c = parse(meta().to_string().as_bytes(), "0.11.18")
            .unwrap()
            .unwrap();
        c.version = VERSION.into();
        c.signature = fs::read(p.with_extension("exe.sig")).unwrap();
        c.size = data.len() as u64;
        c.hash = digest(&data);
        verify_release(&c).unwrap();
        for name in [
            "Orbit-setup.exe",
            "Orbit-arm64-setup.exe",
            "Orbit.exe",
            "Orbit-arm64.exe",
        ] {
            assert_eq!(
                signing::verify(VERSION, name, c.size, &c.hash, &c.signature),
                name == ASSET
            );
        }
        assert!(!signing::verify(
            "99.0.0",
            ASSET,
            c.size,
            &c.hash,
            &c.signature
        ));
        assert!(!signing::verify(
            VERSION,
            ASSET,
            c.size + 1,
            &c.hash,
            &c.signature
        ));
        c.signature[0] ^= 1;
        assert!(verify_release(&c).is_err());
        c.signature[0] ^= 1;
        let dir = temp();
        let target = dir.join(ASSET);
        let count = AtomicU64::default();
        drop(stage(&target, &c, &data[..], &count).unwrap());
        data[1024] ^= 1;
        c.hash = digest(&data);
        assert_eq!(
            stage(&target, &c, &data[..], &count).err().unwrap(),
            BAD_SIGNATURE
        );
        fs::write(&target, &data).unwrap();
        assert!(!signing::embedded(&target, &File::open(&target).unwrap()));
        assert!(launch_verified(&target, &c).is_err());
        fs::remove_file(target).unwrap();
        fs::remove_dir(dir).unwrap();
    }
    #[test]
    fn architecture_and_installer_are_checked() {
        let mut v = meta();
        let assets = v["assets"].as_array_mut().unwrap();
        for name in [
            "Orbit-setup.exe",
            "Orbit-arm64-setup.exe",
            if ASSET == "Orbit.exe" {
                "Orbit-arm64.exe"
            } else {
                "Orbit.exe"
            },
        ] {
            let mut item = assets[0].clone();
            item["name"] = name.into();
            assets.push(item);
        }
        let mut c = parse(v.to_string().as_bytes(), "0.11.4").unwrap().unwrap();
        v["assets"].as_array_mut().unwrap().remove(0);
        assert!(parse(v.to_string().as_bytes(), "0.11.4").is_err());
        let mut data = vec![0; 1024];
        data[..2].copy_from_slice(b"MZ");
        data[60] = 80;
        data[80..86].copy_from_slice(MACHINE);
        c.size = 1024;
        c.hash = digest(&data);
        validate_binary(&data, &c).unwrap();
        assert_eq!(validate(&data, &c).unwrap_err(), BAD_SIGNATURE);
        data[85] ^= 0x2c;
        c.hash = digest(&data);
        assert!(validate_binary(&data, &c).is_err());
    }
    #[test]
    fn stable_versions_are_numeric_and_never_downgrade() {
        for s in [
            "1.0",
            "0.1.2.3",
            "1.2.3-beta",
            "01.0.0",
            "+1.2.3",
            "1.65536.0",
            "1.2.3/../",
        ] {
            assert!(version(s).is_err());
        }
        let bytes = meta().to_string();
        for current in ["0.9.9", "0.11.40"] {
            assert!(parse(bytes.as_bytes(), current).unwrap().is_some());
        }
        for current in ["0.12.0", "1.0.0"] {
            assert!(parse(bytes.as_bytes(), current).unwrap().is_none());
        }
    }
    #[test]
    fn reject_ambiguous_unpublished_or_unverifiable_assets() {
        for p in [
            "/draft",
            "/prerelease",
            "/assets/0/digest",
            "/assets/0/name",
            "/assets/0/size",
            "/assets/0/id",
            "/assets/0/state",
        ] {
            let mut v = meta();
            *v.pointer_mut(p).unwrap() = match p {
                "/draft" | "/prerelease" => true.into(),
                "/assets/0/size" => (LIMIT + 1).into(),
                "/assets/0/id" => 0.into(),
                _ => "invalid".into(),
            };
            assert!(parse(v.to_string().as_bytes(), "0.11.4").is_err());
        }
        let mut v = meta();
        v["assets"]
            .as_array_mut()
            .unwrap()
            .push(meta()["assets"][0].clone());
        assert!(parse(v.to_string().as_bytes(), "0.11.4").is_err());
    }
    #[test]
    fn storage_redirects_are_https_and_allowlisted() {
        for u in [
            "http://release-assets.githubusercontent.com/a",
            "https://objects.githubusercontent.com.evil.test/",
            "https://github.com/x",
            "https://a@objects.githubusercontent.com/",
            "https://objects.githubusercontent.com:123/",
        ] {
            assert!(asset_url(u).is_err());
        }
        assert!(asset_url("https://release-assets.githubusercontent.com/path?token=x").is_ok());
    }
    fn temp() -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "MonkeyRoam update {:032x}",
            unsafe { windows::Win32::System::Com::CoCreateGuid() }
                .unwrap()
                .to_u128()
        ));
        fs::create_dir(&dir).unwrap();
        dir
    }
    #[test]
    fn truncation_extra_data_damage_and_non_pe_never_stage() {
        let dir = temp();
        let target = dir.join("Orbit.exe");
        let mut c = parse(meta().to_string().as_bytes(), "0.11.4")
            .unwrap()
            .unwrap();
        c.size = 1024;
        c.hash = digest(&[0; 1024]);
        for data in [vec![0; 1023], vec![0; 1025], vec![1; 1024], vec![0; 1024]] {
            assert!(stage(&target, &c, &data[..], &AtomicU64::default()).is_err());
        }
        fs::remove_dir(dir).unwrap();
    }
    #[test]
    fn replacement_is_checked_again_before_launch() {
        let dir = temp();
        let old = dir.join("Orbit.exe");
        let backup = dir.join("previous.exe");
        let mut tmp = Stage {
            path: dir.join("update.tmp"),
            guard: None,
        };
        let candidate = parse(meta().to_string().as_bytes(), "0.11.4")
            .unwrap()
            .unwrap();
        fs::write(&old, b"original").unwrap();
        fs::write(&tmp.path, b"tampered").unwrap();
        assert!(swap(&old, &mut tmp, &backup, |p| launch_verified(p, &candidate)).is_err());
        assert_eq!(fs::read(&old).unwrap(), b"original");
        drop(tmp);
        fs::remove_file(old).unwrap();
        fs::remove_dir(dir).unwrap();
    }
    #[test]
    fn auto_restart_waits_for_idle_and_never_retries_on_repaint() {
        let ctx = egui::Context::default();
        for fail in [true, false] {
            let (tx, rx) = mpsc::channel();
            let mut u = Updates {
                work: Some(rx),
                ..Default::default()
            };
            let c = parse(meta().to_string().as_bytes(), "0.11.4")
                .unwrap()
                .unwrap();
            tx.send(Step::Ready(
                c,
                Stage {
                    path: PathBuf::new(),
                    guard: None,
                },
            ))
            .unwrap();
            u.advance(&ctx, true, |_, _| panic!("busy"));
            assert!(!u.restarting);
            let mut calls = 0;
            u.advance(&ctx, false, |_, _| {
                calls += 1;
                if fail {
                    Err("locked".into())
                } else {
                    Ok(())
                }
            });
            assert_eq!(calls, 1);
            assert_eq!(u.restarting, !fail);
            assert_eq!(u.error.is_empty(), !fail);
            u.advance(&ctx, false, |_, _| panic!("duplicate install"));
        }
    }
    #[test]
    fn collision_missing_stage_failed_restart_and_success() {
        let dir = temp();
        let old = dir.join("MonkeyRoam portable.exe");
        let backup = dir.join("previous.exe");
        let mut tmp = Stage {
            path: dir.join("update.tmp"),
            guard: None,
        };
        fs::write(&old, b"original").unwrap();
        assert!(swap(&old, &mut tmp, &backup, |_| panic!()).is_err());
        fs::write(&tmp.path, b"new").unwrap();
        fs::write(&backup, b"mine").unwrap();
        assert!(swap(&old, &mut tmp, &backup, |_| panic!()).is_err());
        assert_eq!(fs::read(&backup).unwrap(), b"mine");
        fs::remove_file(&backup).unwrap();
        assert!(swap(&old, &mut tmp, &backup, |_| Err(io::Error::other(
            "blocked"
        )))
        .is_err());
        assert_eq!(fs::read(&old).unwrap(), b"original");
        assert!(!backup.exists());
        let candidate = parse(meta().to_string().as_bytes(), "0.11.4")
            .unwrap()
            .unwrap();
        let mut update = Updates {
            step: Step::Ready(candidate, tmp),
            ..Default::default()
        };
        update.advance(&egui::Context::default(), false, |stage, _| {
            swap(&old, stage, &backup, |path| {
                assert_eq!(fs::read(path)?, b"new");
                Ok(())
            })
        });
        assert!(update.restarting);
        drop(update);
        assert_eq!(fs::read(&old).unwrap(), b"new");
        assert_eq!(fs::read(&backup).unwrap(), b"original");
        fs::remove_file(backup).unwrap();
        fs::remove_file(old).unwrap();
        fs::remove_dir(dir).unwrap();
    }
    #[test]
    #[ignore = "uses the installed GitHub sign-in for a private release download"]
    fn private_release() {
        if std::env::var("ORBIT_TEST_UPDATE").as_deref() != Ok("1") {
            return;
        }
        let key = github().unwrap();
        let c = check(&key, "0.11.2").unwrap().unwrap();
        let dir = temp();
        let target = dir.join("Orbit.exe");
        let count = AtomicU64::default();
        let tmp = stage(&target, &c, get(&key, Some(c.id)).unwrap(), &count).unwrap();
        println!(
            "Verified MonkeyRoam {} ({} bytes), SHA-256 {}",
            c.version, c.size, c.hash
        );
        assert_eq!(count.load(Ordering::Relaxed), c.size);
        drop(tmp);
        fs::remove_dir(dir).unwrap();
    }
}
