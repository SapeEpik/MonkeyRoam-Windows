// SPDX-License-Identifier: MPL-2.0
//! One per-user background process. Name and space queries share the local pipe.
//! Configuration changes use the user's atomic settings file.
use super::*;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::{Component, Prefix};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::windows::named_pipe::{ClientOptions, ServerOptions},
};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(super) struct Settings {
    pub roots: Vec<PathBuf>,
    pub enabled: bool,
    pub paused: bool,
    pub rebuild: u64,
    #[serde(default)]
    pub policy: performance::Policy,
}
pub(crate) fn base() -> PathBuf {
    model::state().with_file_name("index-v2")
}
fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message)
}
pub(super) fn normalize(input: &str) -> io::Result<PathBuf> {
    let mut name = input.trim().trim_matches('"').replace('/', "\\");
    if name.as_bytes().get(1) == Some(&b':') && name.as_bytes()[0].is_ascii_alphabetic() {
        name[..1].make_ascii_uppercase();
        if name.len() == 2 {
            name.push('\\')
        }
    }
    let path = Path::new(&name);
    if !path.is_absolute()
        || name.contains(['*', '?', '<', '>', '"', '|', '\0'])
        || name.chars().any(char::is_control)
        || name.split('\\').any(|p| p.ends_with(['.', ' ']))
        || !matches!(path.components().next(),Some(Component::Prefix(p)) if match p.kind(){
            Prefix::Disk(_)=>!name[2..].contains(':'),
            Prefix::UNC(..)=>crate::network::valid_browse_unc(path),
            _=>false
        })
    {
        return Err(invalid(
            r"Enter a drive, an absolute folder or \\server\share.",
        ));
    }
    Ok(path.components().collect())
}
pub(super) fn accessible(root: &Path) -> bool {
    root.ancestors().all(|p| {
        fs::symlink_metadata(p).is_ok_and(|m| m.is_dir() && m.file_attributes() & 0x400 == 0)
    })
}
impl Settings {
    pub fn validate(&self) -> io::Result<()> {
        if self.enabled && self.roots.is_empty() {
            return Err(invalid("Select at least one drive or folder."));
        }
        if self.roots.len() > 32 {
            return Err(invalid("Select up to 32 locations."));
        }
        if !(1..=100).contains(&self.policy.cpu)
            || self.policy.rate > 100000
            || self.policy.exclude.len() > 4096
            || self.policy.exclude.lines().count() > 64
        {
            return Err(invalid(
                "Check scan limits and use at most 64 exclusions (4096 bytes).",
            ));
        }
        for entry in self
            .policy
            .exclude
            .lines()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let p = Path::new(entry);
            if p.is_absolute() {
                normalize(entry)?;
                if self
                    .roots
                    .iter()
                    .any(|r| r.to_string_lossy().eq_ignore_ascii_case(entry))
                {
                    return Err(invalid(
                        "Remove a whole location in Index locations instead.",
                    ));
                }
            } else if entry.contains(['\\', '/', ':', '*', '?', '<', '>', '|', '"'])
                || matches!(entry, "." | "..")
            {
                return Err(invalid("Use one folder name or absolute path per line."));
            }
        }
        let mut seen: Vec<PathBuf> = Vec::new();
        for root in &self.roots {
            let p = normalize(root.to_str().ok_or_else(|| invalid("Invalid path"))?)?;
            if &p != root {
                return Err(invalid("Invalid location"));
            }
            let key = PathBuf::from(p.to_string_lossy().to_lowercase());
            if seen
                .iter()
                .any(|other| key.starts_with(other) || other.starts_with(&key))
            {
                return Err(invalid(
                    "Overlapping locations. Uncheck the parent drive or folder first.",
                ));
            }
            seen.push(key);
        }
        Ok(())
    }
    pub fn read(dir: &Path) -> io::Result<Self> {
        let config: Self = serde_json::from_slice(&fs::read(dir.join("settings.json"))?)?;
        config.validate()?;
        Ok(config)
    }
    pub fn save(&self, dir: &Path) -> io::Result<()> {
        self.validate()?;
        fs::create_dir_all(dir)?;
        crate::journal::atomic(&dir.join("settings.json"), self)
    }
}
fn lock(dir: &Path) -> io::Result<fs::File> {
    fs::File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(dir.join("worker.lock"))
}
pub(super) fn launch(dir: &Path) -> io::Result<()> {
    use std::os::windows::process::CommandExt;
    let file = lock(dir)?;
    if file.try_lock().is_err() {
        // Upgrade only the old worker protocol, without delaying the first window.
        static UPGRADE: std::sync::Once = std::sync::Once::new();
        if fs::read(dir.join("worker.json"))
            .ok()
            .and_then(|b| serde_json::from_slice::<Endpoint>(&b).ok())
            .is_some_and(|e| !e.performance)
        {
            let path = dir.to_owned();
            UPGRADE.call_once(|| {
                thread::spawn(move || {
                    request_restart(&path);
                    if Settings::read(&path).is_ok_and(|cfg| cfg.enabled) {
                        let _ = launch(&path);
                    }
                });
            });
        }
        return Ok(());
    }
    drop(file);
    let exe = std::env::current_exe()?;
    std::process::Command::new(&exe)
        .arg("--index-worker")
        .current_dir(dir)
        .creation_flags(0x08000000)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()?;
    Ok(())
}
fn nonce() -> io::Result<String> {
    let guid = unsafe { windows::Win32::System::Com::CoCreateGuid() }.map_err(io::Error::other)?;
    Ok(format!("{:032x}", guid.to_u128()))
}
#[derive(Serialize, Deserialize)]
struct Endpoint {
    #[serde(default)]
    performance: bool,
    pipe: String,
    key: String,
}
impl Endpoint {
    fn address(&self) -> io::Result<String> {
        if self.pipe.len() != 32 || !self.pipe.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(invalid("Invalid endpoint"));
        }
        Ok(format!(r"\\.\pipe\Orbit.Index.{}", self.pipe))
    }
}
#[derive(Serialize, Deserialize)]
struct Request {
    #[serde(default)]
    folders: Vec<PathBuf>,
    #[serde(default)]
    drive: Option<PathBuf>,
    key: String,
    filter: Filter,
    known: Option<u64>,
}
#[derive(Default, Serialize, Deserialize)]
pub(super) struct Answer {
    #[serde(default)]
    size_queries: bool,
    #[serde(default)]
    folders: Vec<FolderSize>,
    #[serde(default)]
    pub usage: Option<Usage>,
    pub revision: u64,
    pub count: usize,
    pub hits: Option<Vec<Hit>>,
    pub elapsed: Duration,
    pub status: Status,
    pub settings: Settings,
    pub unavailable: Vec<PathBuf>,
    #[serde(default)]
    pub diagnostics: Vec<performance::Stats>,
}
async fn write<T: Serialize>(pipe: &mut (impl AsyncWriteExt + Unpin), value: &T) -> io::Result<()> {
    let data = serde_json::to_vec(value)?;
    pipe.write_u32(u32::try_from(data.len()).map_err(io::Error::other)?)
        .await?;
    pipe.write_all(&data).await
}
async fn receive<T: serde::de::DeserializeOwned>(
    pipe: &mut (impl AsyncReadExt + Unpin),
    max: usize,
) -> io::Result<T> {
    let n = pipe.read_u32().await? as usize;
    if n > max {
        return Err(invalid("Message too large"));
    }
    let mut data = vec![0; n];
    pipe.read_exact(&mut data).await?;
    Ok(serde_json::from_slice(&data)?)
}
pub(super) fn request(dir: &Path, filter: Filter, known: Option<u64>) -> io::Result<Answer> {
    ask(dir, filter, known, None, vec![])
}
pub(crate) fn drive_report(dir: &Path, path: &Path) -> Result<Usage, &'static str> {
    let reply = ask(dir, Filter::default(), None, Some(path.to_owned()), vec![])
        .map_err(|_| "Indexer unavailable. Refresh, check Index locations or use Scan contents.")?;
    if !reply.size_queries {
        return Err("An older indexer is running. Restart the indexer or use Scan contents.");
    }
    reply
        .usage
        .ok_or("This drive isn’t indexed. Choose Index locations or use Scan contents.")
}
#[cfg(test)]
pub(crate) fn drive_usage(dir: &Path, path: &Path) -> Option<Usage> {
    ask(dir, Filter::default(), None, Some(path.to_owned()), vec![])
        .ok()?
        .usage
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum FolderSize {
    Outside,
    Unavailable,
    Pending,
    Estimated(u64),
    Indexed(u64),
}

fn lookup_folders(settings: &Settings, sources: &Sources, paths: &[PathBuf]) -> Vec<FolderSize> {
    let keys: Vec<_> = paths
        .iter()
        .map(|p| p.to_string_lossy().to_lowercase())
        .collect();
    let mut result = vec![FolderSize::Outside; paths.len()];
    for root in &settings.roots {
        let prefix = root.to_string_lossy().to_lowercase();
        let mut matches = keys
            .iter()
            .enumerate()
            .filter(|(_, key)| Path::new(key).starts_with(&prefix))
            .peekable();
        if matches.peek().is_none() {
            continue;
        }
        let Some(source) = sources.get(root) else {
            for (i, _) in matches {
                result[i] = FolderSize::Unavailable;
            }
            continue;
        };
        let status = source.status.lock().unwrap().clone();
        let db = source.data.read().unwrap();
        for (i, key) in matches {
            result[i] = match db.folders.get(key) {
                _ if status.offline => FolderSize::Unavailable,
                Some(n)
                    if source.pause.load(Relaxed)
                        || settings.paused
                        || status.scanning
                        || status.unwatched > 0 =>
                {
                    FolderSize::Estimated(n)
                }
                Some(n) => FolderSize::Indexed(n),
                None if status.scanning && !settings.paused && !source.pause.load(Relaxed) => {
                    FolderSize::Pending
                }
                None => FolderSize::Unavailable,
            };
        }
    }
    result
}

// Never use a failed pipe request as permission to scan an indexed tree.
pub(crate) fn folder_sizes(dir: &Path, paths: Vec<PathBuf>) -> Vec<FolderSize> {
    if let Ok(reply) = ask(dir, Filter::default(), None, None, paths.clone()) {
        if reply.folders.len() == paths.len() {
            return reply.folders;
        }
    }
    match Settings::read(dir) {
        Ok(cfg) if cfg.enabled => lookup_folders(&cfg, &Sources::new(), &paths),
        _ => vec![FolderSize::Outside; paths.len()],
    }
}

fn ask(
    dir: &Path,
    filter: Filter,
    known: Option<u64>,
    drive: Option<PathBuf>,
    folders: Vec<PathBuf>,
) -> io::Result<Answer> {
    let ep: Endpoint = serde_json::from_slice(&fs::read(dir.join("worker.json"))?)?;
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(async {
            tokio::time::timeout(Duration::from_secs(5), async {
                let mut pipe = ClientOptions::new().open(ep.address()?)?;
                write(
                    &mut pipe,
                    &Request {
                        key: ep.key,
                        folders,
                        drive,
                        filter,
                        known,
                    },
                )
                .await?;
                receive(&mut pipe, 48 * 1024 * 1024).await
            })
            .await
            .map_err(io::Error::other)?
        })
}
type Sources = BTreeMap<PathBuf, Arc<Shared>>;
fn answer(settings: Settings, sources: Sources, req: Request) -> Answer {
    let start = Instant::now();
    let mut result = Answer {
        size_queries: true,
        settings,
        ..Default::default()
    };
    if !req.folders.is_empty() {
        if req.folders.len() <= 128 && result.settings.enabled {
            result.folders = lookup_folders(&result.settings, &sources, &req.folders);
        }
        return result;
    }
    if let Some(path) = req.drive {
        result.usage = usage::summary(&path, &sources, result.settings.paused);
        return result;
    }
    let mut stamp = std::collections::hash_map::DefaultHasher::new();
    use std::hash::{Hash, Hasher};
    for (p, s) in &sources {
        if req.filter == Filter::default() && req.known.is_none() {
            result
                .diagnostics
                .push(s.activity.lock().unwrap().stats(p, s));
        }
        p.hash(&mut stamp);
        s.revision.load(Relaxed).hash(&mut stamp);
        let st = s.status.lock().unwrap().clone();
        result.status.scanning |= st.scanning;
        result.status.unwatched += st.unwatched;
        result.status.skipped += st.skipped;
        if !st.warning.is_empty() {
            result.status.warning = st.warning;
        }
        st.offline.hash(&mut stamp);
        if st.offline {
            result.unavailable.push(p.clone());
        } else {
            result.count += s.data.read().unwrap().count;
        }
    }
    result.revision = stamp.finish();
    if req.known != Some(result.revision) {
        let mut hits = Vec::new();
        if req.filter != Filter::default() {
            for (p, s) in &sources {
                if result.unavailable.contains(p) {
                    continue;
                }
                hits.extend(query::find(&s.data.read().unwrap(), &req.filter, || {
                    s.stop.load(Relaxed)
                }));
                if hits.len() >= query::LIMIT {
                    hits.truncate(query::LIMIT);
                    break;
                }
            }
        }
        result.hits = Some(hits);
    }
    result.elapsed = start.elapsed();
    result
}
pub(super) fn cache(dir: &Path, root: &Path) -> PathBuf {
    let hash = Sha256::digest(root.to_string_lossy().as_bytes());
    let id = hash.iter().map(|b| format!("{b:02x}")).collect::<String>();
    dir.join(format!("{id}.names"))
}
pub(super) fn sync(dir: &Path, sources: &mut Sources, cfg: &Settings, rebuild: bool) {
    sources.retain(|p, s| {
        if cfg.roots.contains(p) {
            return true;
        }
        s.stop.store(true, Relaxed);
        let file = cache(dir, p);
        let _ = fs::remove_file(&file);
        let _ = fs::remove_file(file.with_extension("pending"));
        false
    });
    if !cfg.enabled {
        return;
    }
    for path in &cfg.roots {
        let ctrl = Arc::new(performance::Control::new(&cfg.policy, path));
        let paused = cfg.paused || ctrl.command.paused;
        let s = sources.entry(path.clone()).or_insert_with(|| {
            let shared = Arc::new(Shared::default());
            shared.pause.store(paused, Relaxed);
            *shared.control.write().unwrap() = ctrl.clone();
            shared.status.lock().unwrap().scanning = true;
            let s = shared.clone();
            let root = path.clone();
            let file = cache(dir, path);
            thread::spawn(move || {
                // Disconnected volumes must never stall unrelated sources or expose stale hits.
                while !s.stop.load(Relaxed) {
                    if accessible(&root) {
                        s.status.lock().unwrap().offline = false;
                        run(vec![root], file, s);
                        return;
                    }
                    if !s.pause.load(Relaxed) {
                        let mut st = s.status.lock().unwrap();
                        st.offline = true;
                        st.scanning = false;
                    }
                    for _ in 0..60 {
                        if s.stop.load(Relaxed) {
                            return;
                        }
                        if s.rebuild.swap(false, Relaxed) {
                            break;
                        }
                        thread::sleep(Duration::from_millis(500));
                    }
                }
            });
            shared
        });
        let old = std::mem::replace(&mut *s.control.write().unwrap(), ctrl.clone());
        let rescan = old.policy.skip_build != ctrl.policy.skip_build
            || old.policy.exclude != ctrl.policy.exclude
            || old.command.rebuild != ctrl.command.rebuild;
        if old.command.compact != ctrl.command.compact || rescan {
            s.optimize.store(true, Relaxed);
        }
        if s.pause.swap(paused, Relaxed) && !paused || rebuild || rescan {
            s.rebuild.store(true, Relaxed);
        }
    }
}
// Request a clean exit from just this worker instance. Finder::resume
// starts the new binary without changing the saved roots or Startup link.
pub(crate) fn restart_for_update() {
    request_restart(&base());
}
pub(super) fn request_restart(dir: &Path) {
    let Ok(data) = fs::read(dir.join("worker.json")) else {
        return;
    };
    let Ok(ep) = serde_json::from_slice::<Endpoint>(&data) else {
        return;
    };
    if ep.address().is_err() {
        return;
    }
    let signal = dir.join(format!("restart-{}", ep.pipe));
    let Ok(file) = fs::File::create_new(&signal) else {
        return;
    };
    drop(file);
    for _ in 0..40 {
        if lock(dir).is_ok_and(|f| f.try_lock().is_ok()) {
            break;
        }
        thread::sleep(Duration::from_millis(50));
    }
    let _ = fs::remove_file(signal);
    // Workers predating the restart signal stop when their next settings
    // read fails. Hold a read-only exclusive handle for one poll interval
    // during upgrade, without modifying preferences or stopping a process by PID.
    if lock(dir).is_ok_and(|f| f.try_lock().is_err())
        && request(dir, Filter::default(), None)
            .is_ok_and(|a| !a.size_queries && a.settings.enabled)
        && fs::read(dir.join("worker.json")).is_ok_and(|current| current == data)
    {
        use std::os::windows::fs::OpenOptionsExt;
        if let Ok(_settings) = fs::File::options()
            .read(true)
            .share_mode(0)
            .open(dir.join("settings.json"))
        {
            for _ in 0..30 {
                if lock(dir).is_ok_and(|f| f.try_lock().is_ok()) {
                    break;
                }
                thread::sleep(Duration::from_millis(50));
            }
        }
    }
}
async fn serve(dir: &Path) -> io::Result<()> {
    let guard = lock(dir)?;
    if guard.try_lock().is_err() {
        return Ok(());
    }
    let mut cfg = Settings::read(dir)?;
    if !cfg.enabled {
        return Ok(());
    }
    let ep = Endpoint {
        performance: true,
        pipe: nonce()?,
        key: nonce()?,
    };
    let name = ep.address()?;
    let mut pipe = ServerOptions::new()
        .reject_remote_clients(true)
        .first_pipe_instance(true)
        .create(&name)?;
    crate::journal::atomic(&dir.join("worker.json"), &ep)?;
    let tray = tray::Tray::start();
    let mut sources = Sources::new();
    sync(dir, &mut sources, &cfg, false);
    let restart = dir.join(format!("restart-{}", ep.pipe));
    let config_file = dir.join("settings.json");
    let mut last_write = None;
    let mut tick = tokio::time::interval(Duration::from_millis(750));
    loop {
        tokio::select! {
            _=tick.tick()=>{
                if restart.exists(){break}
                let Ok(stamp)=fs::metadata(&config_file).and_then(|m|m.modified())else{break};
                if Some(stamp)!=last_write{
                    let Ok(next)=Settings::read(dir)else{break};
                    if next!=cfg{
                        sync(dir,&mut sources,&next,next.rebuild!=cfg.rebuild);
                        cfg=next;
                    }
                    last_write=Some(stamp);
                }
                if !cfg.enabled{break}
                tray.update(sources.values().cloned(),cfg.paused);
            }
            result=pipe.connect()=>{
                result?;
                let mut connected=pipe;
                pipe=ServerOptions::new().reject_remote_clients(true).create(&name)?;
                let key=ep.key.clone();
                let set=sources.clone();let settings=cfg.clone();
                tokio::spawn(async move{
                    let _=tokio::time::timeout(Duration::from_secs(5),async move{
                        let req:Request=receive(&mut connected,128*1024).await?;
                        if req.key!=key{return Err(invalid("Not authorized"))}
                        let reply=tokio::task::spawn_blocking(move||answer(settings,set,req)).await.map_err(io::Error::other)?;
                        write(&mut connected,&reply).await?;
                        connected.flush().await
                    }).await;
                });
            }
        }
    }
    for s in sources.values() {
        s.stop.store(true, Relaxed)
    }
    let _ = fs::remove_file(dir.join("worker.json"));
    Ok(())
}
pub(crate) fn main() {
    if let Ok(rt) = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        let _ = rt.block_on(serve(&base()));
    }
}
