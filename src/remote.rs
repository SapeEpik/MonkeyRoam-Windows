// SPDX-License-Identifier: MPL-2.0
//! Protocol-neutral remote sessions. Only owned requests cross the worker boundary.
use crate::{
    egui::{self, Context, RichText, Ui},
    model::{bytes, state},
    view::accent,
};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering::Relaxed},
        mpsc, Arc,
    },
    thread,
    time::Duration,
};
use zeroize::Zeroizing;
mod dav;
mod ftp;
pub(crate) mod panel;
mod sftp;

const MAX_ENTRIES: usize = 20_000;
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum Protocol {
    #[default]
    Shared,
    Sftp,
    WebDav,
    Ftp,
}
impl Protocol {
    fn title(self) -> &'static str {
        match self {
            Self::Sftp => "SFTP",
            Self::WebDav => "WebDAV",
            Self::Ftp => "FTP",
            Self::Shared => "Shared folder",
        }
    }
    fn port(self, secure: bool) -> u16 {
        match self {
            Self::Sftp => 22,
            Self::WebDav if secure => 443,
            Self::WebDav => 80,
            _ => 21,
        }
    }
}
#[derive(Default, Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Config {
    protocol: Protocol,
    name: String,
    host: String,
    port: u16,
    user: String,
    root: String,
    secure: bool,
    fingerprint: String,
    key_file: String,
}
impl Config {
    fn new(protocol: Protocol) -> Self {
        Self {
            protocol,
            port: protocol.port(true),
            root: "/".into(),
            secure: true,
            ..Default::default()
        }
    }
    fn validate(&self) -> Result<(), String> {
        if self.protocol == Protocol::Shared || self.port == 0 {
            return Err("Choose a valid protocol and port.".into());
        }
        if self.host.is_empty()
            || self.host.len() > 253
            || !(self.host.parse::<std::net::IpAddr>().is_ok()
                || self.host.split('.').all(|s| {
                    !s.is_empty()
                        && s.len() <= 63
                        && !s.starts_with('-')
                        && !s.ends_with('-')
                        && s.bytes()
                            .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
                }))
        {
            return Err(
                "Enter a host name or IP address without a URL, path or credentials.".into(),
            );
        }
        if self.user.len() > 256
            || self.user.chars().any(char::is_control)
            || self.name.len() > 128
            || self.name.chars().any(char::is_control)
        {
            return Err("Check the username and shortcut name.".into());
        }
        if self.protocol != Protocol::WebDav && self.user.trim().is_empty() {
            return Err("Enter a username.".into());
        }
        if self.root.len() > 4096
            || !(self.root == "/"
                || self
                    .root
                    .strip_prefix('/')
                    .is_some_and(|p| p.split('/').all(valid_name)))
        {
            return Err("Use an absolute remote folder such as / or /documents.".into());
        }
        if self.protocol == Protocol::Sftp {
            if !self.key_file.is_empty()
                && (!Path::new(&self.key_file).is_absolute()
                    || self.key_file.starts_with(['\\', '/'])
                    || self.key_file.contains('\0'))
            {
                return Err("Choose a local private key file.".into());
            }
            if !self.fingerprint.is_empty()
                && (!self.fingerprint.starts_with("SHA256:")
                    || self.fingerprint.len() > 100
                    || self.fingerprint.chars().any(char::is_whitespace))
            {
                return Err("Enter the server SHA256 fingerprint.".into());
            }
        }
        Ok(())
    }
    fn title(&self) -> String {
        if self.name.trim().is_empty() {
            format!("{} · {}", self.protocol.title(), self.host)
        } else {
            self.name.clone()
        }
    }
    fn connect(&self, password: &str) -> Result<Box<dyn Client>, String> {
        self.validate()?;
        match self.protocol {
            Protocol::Sftp => sftp::connect(self, password),
            Protocol::WebDav => dav::connect(self, password),
            Protocol::Ftp => ftp::connect(self, password),
            _ => Err("Select a remote protocol.".into()),
        }
    }
}
#[derive(Debug, Clone, PartialEq, Eq)]
struct Entry {
    name: String,
    dir: bool,
    size: Option<u64>,
}
trait Client: Send {
    fn list(&mut self, path: &str) -> Result<Vec<Entry>, String>;
    fn download(&mut self, path: &str, out: &mut dyn Write) -> Result<(), String>;
    fn upload(&mut self, path: &str, input: &mut dyn Read, len: u64) -> Result<(), String>;
    fn mkdir(&mut self, path: &str) -> Result<(), String>;
    fn rename(&mut self, from: &str, to: &str) -> Result<(), String>;
    fn delete(&mut self, path: &str, dir: bool) -> Result<(), String>;
}
fn valid_name(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 1024
        && !matches!(s, "." | "..")
        && !s.contains(['\\', '/'])
        && !s.chars().any(char::is_control)
}
fn join(base: &str, name: &str) -> Result<String, String> {
    if !valid_name(name) {
        return Err("Invalid remote name.".into());
    }
    Ok(format!("{}/{name}", base.trim_end_matches('/')))
}
fn listed(client: &mut dyn Client, path: &str) -> Result<Vec<Entry>, String> {
    let mut list = client.list(path)?;
    if list.len() > MAX_ENTRIES {
        return Err("This folder exceeds 20,000 entries.".into());
    }
    let mut seen = std::collections::HashSet::new();
    if list
        .iter()
        .any(|e| !valid_name(&e.name) || !seen.insert(e.name.as_str()))
    {
        return Err("Unsafe or duplicate names in server response.".into());
    }
    list.sort_unstable_by(|a, b| b.dir.cmp(&a.dir).then_with(|| a.name.cmp(&b.name)));
    Ok(list)
}

enum Op {
    List(String),
    Upload(PathBuf),
    Download(Entry, PathBuf),
    Mkdir(String),
    Rename(String, String),
    Delete(Entry),
}
#[derive(Default)]
struct Progress {
    bytes: AtomicU64,
    total: AtomicU64,
    cancel: AtomicBool,
}
struct Meter<'a, T>(T, &'a Progress);
impl Progress {
    fn check(&self) -> std::io::Result<()> {
        if self.cancel.load(Relaxed) {
            return Err(std::io::Error::other("Transfer cancelled."));
        }
        Ok(())
    }
}
impl<T: Read> Read for Meter<'_, T> {
    fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> {
        self.1.check()?;
        let n = self.0.read(b)?;
        self.1.bytes.fetch_add(n as u64, Relaxed);
        Ok(n)
    }
}
impl<T: Write> Write for Meter<'_, T> {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        self.1.check()?;
        let n = self.0.write(b)?;
        self.1.bytes.fetch_add(n as u64, Relaxed);
        Ok(n)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        self.0.flush()
    }
}
fn io(e: std::io::Error) -> String {
    e.to_string()
}
fn download(
    client: &mut dyn Client,
    base: &str,
    e: &Entry,
    folder: &Path,
    p: &Progress,
) -> Result<(), String> {
    if e.dir || !folder.is_absolute() {
        return Err("Select a file and an absolute destination folder.".into());
    }
    let remote = join(base, &e.name)?;
    let dest = crate::model::target(folder, &e.name)?;

    p.total.store(e.size.unwrap_or_default(), Relaxed);
    static SERIAL: AtomicU64 = AtomicU64::new(0);
    let temp = folder.join(format!(
        ".orbit-{}-{}.part",
        std::process::id(),
        SERIAL.fetch_add(1, Relaxed)
    ));
    let file = fs::File::create_new(&temp).map_err(io)?;
    struct Stage(PathBuf, bool);
    impl Drop for Stage {
        fn drop(&mut self) {
            if self.1 {
                let _ = fs::remove_file(&self.0);
            }
        }
    }
    let mut stage = Stage(temp, true);
    let mut stream = Meter(file, p);
    p.check().map_err(io)?;
    client.download(&remote, &mut stream)?;
    stream.0.sync_all().map_err(io)?;
    let len = stream.0.metadata().map_err(io)?.len();
    drop(stream);
    p.check().map_err(io)?;
    if e.size.is_some_and(|n| n != len) {
        return Err("Download size changed. Refresh and retry.".into());
    }
    use std::os::windows::ffi::OsStrExt;
    use windows::{core::PCWSTR, Win32::Storage::FileSystem::MoveFileW};
    let wide = |p: &Path| p.as_os_str().encode_wide().chain([0]).collect::<Vec<_>>();
    let (a, b) = (wide(&stage.0), wide(&dest));
    // Same directory, no replacement if another writer won the destination.
    unsafe { MoveFileW(PCWSTR(a.as_ptr()), PCWSTR(b.as_ptr())) }.map_err(|e| e.to_string())?;
    // The staging name no longer belongs to us after publication.
    stage.1 = false;
    Ok(())
}
fn execute(c: &mut dyn Client, base: &str, op: Op, p: &Progress) -> Result<String, String> {
    match op {
        Op::List(_) => unreachable!(),
        Op::Download(e, folder) => {
            download(c, base, &e, &folder, p)?;
            Ok(format!("Downloaded {} to {}", e.name, folder.display()))
        }
        Op::Upload(local) => {
            if !local.is_absolute() {
                return Err("Enter an absolute file path.".into());
            }
            let name = local
                .file_name()
                .and_then(|n| n.to_str())
                .ok_or("Invalid file name.")?;
            let remote = join(base, name)?;
            let mut file = fs::File::open(&local).map_err(io)?;
            let meta = file.metadata().map_err(io)?;
            if !meta.is_file() {
                return Err("Choose a single regular file.".into());
            }
            p.total.store(meta.len(), Relaxed);
            c.upload(&remote, &mut Meter(&mut file, p), meta.len())?;
            Ok(format!("Uploaded {name}"))
        }
        Op::Mkdir(name) => {
            c.mkdir(&join(base, &name)?)?;
            Ok("Folder created.".into())
        }
        Op::Rename(old, new) => {
            c.rename(&join(base, &old)?, &join(base, &new)?)?;
            Ok("Renamed.".into())
        }
        Op::Delete(e) => {
            c.delete(&join(base, &e.name)?, e.dir)?;
            Ok("Deleted on server.".into())
        }
    }
}

enum Reply {
    Ready(String, Vec<Entry>, String),
    Failed(String),
}
struct Job {
    op: Op,
    progress: Arc<Progress>,
}
struct Session {
    tx: mpsc::Sender<Job>,
    rx: mpsc::Receiver<Reply>,
}
fn session(config: Config, password: Zeroizing<String>, ctx: Context) -> Session {
    let (tx, requests) = mpsc::channel::<Job>();
    let (results, rx) = mpsc::channel();
    // Closing a login hides its results immediately. A blocked OS call must
    // retain its slot until it returns, even if the user retries repeatedly.
    static SESSIONS: std::sync::LazyLock<crate::browse::Listings> =
        std::sync::LazyLock::new(Default::default);
    let Some(slot) = SESSIONS.reserve() else {
        let _ = results.send(Reply::Failed(
            "Previous connections are still closing. Please retry shortly.".into(),
        ));
        ctx.request_repaint();
        return Session { tx, rx };
    };
    thread::spawn(move || {
        let _slot = slot;
        let reply = |result| {
            let ok = results.send(result).is_ok();
            ctx.request_repaint();
            ok
        };
        let mut dir = config.root.clone();
        let connected = config.connect(&password);
        drop(password);
        let mut client = match connected {
            Ok(c) => c,
            Err(e) => {
                reply(Reply::Failed(e));
                return;
            }
        };
        match listed(&mut *client, &dir) {
            Ok(rows) => {
                if !reply(Reply::Ready(dir.clone(), rows, "Connected".into())) {
                    return;
                }
            }
            Err(e) => {
                reply(Reply::Failed(e));
                return;
            }
        }
        while let Ok(job) = requests.recv() {
            let (path, status) = match job.op {
                Op::List(path) => (path, String::new()),
                op => match execute(&mut *client, &dir, op, &job.progress) {
                    Ok(msg) => (dir.clone(), msg),
                    Err(e) => {
                        // A failed data channel can leave protocol replies unread.
                        reply(Reply::Failed(format!(
                            "{e}  Check both locations before retrying."
                        )));
                        return;
                    }
                },
            };
            match listed(&mut *client, &path) {
                Ok(rows) => {
                    dir = path;
                    if !reply(Reply::Ready(dir.clone(), rows, status)) {
                        return;
                    }
                }
                Err(e) => {
                    reply(Reply::Failed(format!("{status}  Cannot refresh. {e}")));
                    return;
                }
            }
        }
    });
    Session { tx, rx }
}

fn profiles(file: &Path) -> Result<Vec<Config>, String> {
    let f = match fs::File::open(file) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(vec![]),
        result => result.map_err(io)?,
    };
    let mut raw = Vec::new();
    f.take(1_048_577).read_to_end(&mut raw).map_err(io)?;
    if raw.len() > 1_048_576 {
        return Err("Profile file is too large.".into());
    }
    let list: Vec<Config> =
        serde_json::from_slice(&raw).map_err(|_| "Invalid remote profile file.")?;
    if list.len() > 64 {
        return Err("Too many saved remote connections.".into());
    }
    for c in &list {
        c.validate()?;
    }
    Ok(list)
}
fn save(file: &Path, previous: &[Config], items: &[Config]) -> Result<(), String> {
    if !file.is_absolute() {
        return Err("Local profile storage is unavailable.".into());
    }
    if items.len() > 64 {
        return Err("Up to 64 remote profiles are supported.".into());
    }
    for c in items {
        c.validate()?;
    }
    fs::create_dir_all(file.parent().ok_or("Missing profile folder.")?).map_err(io)?;
    let lock = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(file.with_extension("lock"))
        .map_err(io)?;
    lock.try_lock()
        .map_err(|_| "Another window is saving profiles.")?;
    if profiles(file)? != previous {
        return Err("Profiles changed. Reopen Network before saving.".into());
    }
    let json = serde_json::to_vec_pretty(items).map_err(|e| e.to_string())?;
    if json.len() > 1_048_576 {
        return Err("Profile file would be too large.".into());
    }
    let tmp = file.with_extension(format!("{}.tmp", std::process::id()));
    let mut f = fs::File::create_new(&tmp).map_err(io)?;
    let result = f.write_all(&json).and_then(|_| f.sync_all());
    drop(f);
    if let Err(e) = result.and_then(|_| fs::rename(&tmp, file)) {
        let _ = fs::remove_file(tmp);
        return Err(io(e));
    }
    Ok(())
}

#[derive(Default)]
pub(crate) struct Remote {
    config: Config,
    saved: Vec<Config>,
    editing: Option<usize>,
    secret: Zeroizing<String>,
    remember: bool,
    cleartext: bool,
    pin: Option<String>,
    error: String,
    session: Option<Session>,
    busy: Option<Arc<Progress>>,
    dir: String,
    entries: Vec<Entry>,
    selected: Option<usize>,
    message: String,
    action: Option<panel::Edit>,
    input: String,
    picker: Option<crate::picker::Picker>,
    demo: bool,
}
impl Remote {
    pub(crate) fn picking(
        &mut self,
        ctx: &Context,
        active: &Path,
        pins: &[crate::favorites::Pin],
        drives: &[crate::shell::Drive],
    ) -> bool {
        if self.picker.is_none() {
            return false;
        }
        if let Some(path) = crate::picker::Picker::show(&mut self.picker, ctx, active, pins, drives)
        {
            self.input = path.display().to_string();
        }
        true
    }
    pub(crate) fn new(demo: bool) -> Self {
        Self {
            demo,
            ..Default::default()
        }
    }
    fn file() -> PathBuf {
        state().with_file_name("remote.json")
    }
    pub(crate) fn reset(&mut self) {
        if let Some(p) = &self.busy {
            p.cancel.store(true, Relaxed);
        }
        *self = Self::new(self.demo);
    }
    pub(crate) fn switch(&mut self, protocol: Protocol) {
        self.reset();
        self.config = Config::new(protocol);
        if !self.demo {
            match profiles(&Self::file()) {
                Ok(v) => self.saved = v,
                Err(e) => self.error = e,
            }
        }
    }
    fn persist(&mut self, items: Vec<Config>) -> Result<(), String> {
        if !self.demo {
            save(&Self::file(), &self.saved, &items)?;
        }
        self.saved = items;
        Ok(())
    }
    fn store(&mut self) -> Result<(), String> {
        let mut items = self.saved.clone();
        let index = self.editing.unwrap_or(items.len());
        if items
            .iter()
            .enumerate()
            .any(|(i, c)| i != index && c.title().eq_ignore_ascii_case(&self.config.title()))
        {
            return Err("A shortcut with this name exists. Choose a different name.".into());
        }
        if index == items.len() {
            items.push(self.config.clone())
        } else {
            items[index] = self.config.clone()
        }
        self.persist(items)?;
        self.editing = Some(index);
        Ok(())
    }
    fn start(&mut self, ctx: &Context) -> Result<(), String> {
        if self.demo {
            return Err("Connections are disabled in capture mode.".into());
        }
        if self.session.is_some() {
            return Err("A session is already running.".into());
        }
        let c = &mut self.config;
        c.host = c.host.trim().to_owned();
        c.root = c.root.trim_end_matches('/').to_owned();
        if c.root.is_empty() {
            c.root = "/".into()
        }
        c.validate()?;
        if c.protocol != Protocol::Sftp && !c.secure && !std::mem::take(&mut self.cleartext) {
            return Err("Confirm the unencrypted connection first.".into());
        }
        if self.secret.contains(['\0', '\r', '\n']) {
            return Err("Invalid password characters.".into());
        }
        let password = if c.protocol == Protocol::Sftp && c.fingerprint.is_empty() {
            Zeroizing::default()
        } else {
            std::mem::take(&mut self.secret)
        };
        self.session = Some(session(c.clone(), password, ctx.clone()));
        self.busy = Some(Arc::default());
        self.message = "Connecting…".into();
        self.error.clear();
        Ok(())
    }
    fn poll(&mut self, ctx: &Context) {
        if self.busy.is_none() {
            return;
        }
        let Some(s) = &self.session else { return };
        let reply = match s.rx.try_recv() {
            Ok(r) => r,
            Err(mpsc::TryRecvError::Empty) => {
                ctx.request_repaint_after(Duration::from_millis(100));
                return;
            }
            Err(_) => {
                Reply::Failed("Connection stopped. Inspect both endpoints before retrying.".into())
            }
        };
        self.busy = None;
        match reply {
            Reply::Failed(e) => {
                self.session = None;
                self.dir.clear();
                self.entries.clear();
                self.selected = None;
                self.message.clear();
                if let Some(pin) = e.strip_prefix("Host key: ") {
                    self.pin = Some(pin.to_owned())
                } else {
                    self.error = e
                }
            }
            Reply::Ready(dir, entries, status) => {
                let first = self.dir.is_empty();
                self.dir = dir;
                self.entries = entries;
                self.selected = None;
                self.message = status;
                if first && self.remember {
                    if let Err(e) = self.store() {
                        self.error = format!("Connected. Profile not saved. {e}")
                    }
                }
            }
        }
    }
    fn run(&mut self, op: Op) {
        if self.busy.is_some() {
            return;
        }
        let Some(s) = &self.session else { return };
        self.error.clear();
        self.message = match &op {
            Op::Upload(_) => "Uploading…",
            Op::Download(..) => "Downloading…",
            Op::List(_) => "Opening folder…",
            _ => "Updating…",
        }
        .into();
        let progress = Arc::new(Progress::default());
        let _ = s.tx.send(Job {
            op,
            progress: progress.clone(),
        });
        self.busy = Some(progress);
        self.action = None;
        self.input.clear();
    }
}

#[cfg(test)]
mod tests;
