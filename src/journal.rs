// SPDX-License-Identifier: MPL-2.0
//! One atomic file per job. Loading always reconstructs terminal records,
//! never executable work. A separate confirmation creates a new job.
use super::*;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::io::{self, Write};
use std::os::windows::fs::MetadataExt;
use std::sync::Mutex;
pub type Proofs = Arc<Mutex<Vec<Proof>>>;
#[derive(Clone, Serialize, Deserialize)]
pub struct Proof {
    dest: Option<[u8; 32]>,
    backup: Option<[u8; 32]>,
}
#[derive(Serialize, Deserialize, Clone)]
pub struct Record {
    id: u64,
    sources: Vec<PathBuf>,
    dest: PathBuf,
    mode: Mode,
    policy: Policy,
    report: Report,
    finished: bool,
    undone: bool,
    proofs: Vec<Proof>,
}
#[derive(Serialize, Deserialize)]
struct Prefs {
    #[serde(default)]
    personal: personalization::Settings,
    #[serde(default)]
    release_route: String,
    #[serde(default)]
    wallpaper: Option<PathBuf>,
    #[serde(default)]
    folder_views: folder_views::FolderViews,
    #[serde(default)]
    file_apps: open_with::Defaults,
    graphite: bool,
    workers: u64,
}
pub(super) fn restore_tabs_on_startup() -> bool {
    read::<Prefs>(
        &state()
            .with_file_name("history-v3")
            .join("preferences.json"),
    )
    .map_or(true, |p| p.personal.restore_tabs)
}
pub struct Store {
    dir: PathBuf,
    _owner: fs::File,
}
fn invalid(s: &str) -> io::Error {
    io::Error::other(s)
}
pub(crate) fn atomic<T: Serialize>(path: &Path, data: &T) -> io::Result<()> {
    let bytes = serde_json::to_vec(data)?;
    let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
    let mut file = fs::File::create(&tmp)?;
    file.write_all(&bytes)?;
    file.sync_all()?;
    drop(file);
    fs::rename(tmp, path)
}
fn read<T: serde::de::DeserializeOwned>(p: &Path) -> io::Result<T> {
    let f = fs::File::open(p)?;
    if f.metadata()?.len() > 64 * 1024 * 1024 {
        return Err(invalid("Oversized history record"));
    }
    serde_json::from_reader(io::BufReader::new(f)).map_err(io::Error::other)
}
pub(super) fn record_intent(
    marker: &Path,
    source: &Path,
    backup: &Path,
    dest: &Path,
) -> io::Result<()> {
    atomic(marker, &(source, backup, dest))
}
impl Store {
    pub fn intent(&self, id: u64) -> PathBuf {
        self.path(id).with_extension("pending")
    }
    pub fn open(dir: PathBuf) -> io::Result<Self> {
        fs::create_dir_all(&dir)?;
        let file = fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(dir.join("writer.lock"))?;
        file.try_lock().map_err(|_|invalid("Another file manager window is using transfer history. Close that window and restart to enable transfers."))?;
        Ok(Self { dir, _owner: file })
    }
    fn path(&self, id: u64) -> PathBuf {
        self.dir.join(format!("{id}.json"))
    }
    pub fn load(&self) -> io::Result<Vec<Job>> {
        let mut jobs = vec![];
        for entry in fs::read_dir(&self.dir)? {
            let path = entry?.path();
            if path.extension().and_then(|s| s.to_str()) != Some("json") {
                continue;
            }
            let Ok(id) = path
                .file_stem()
                .unwrap_or_default()
                .to_string_lossy()
                .parse::<u64>()
            else {
                continue;
            };
            let mut record: Record = read(&path)?;
            if record.id != id
                || id == u64::MAX
                || record.sources.is_empty()
                || !record.dest.is_absolute()
                || record.sources.iter().any(|p| !p.is_absolute())
            {
                return Err(invalid(
                    "Invalid transfer record. Check the history directory before restarting.",
                ));
            }
            if !record.finished {
                if let Ok((src, backup, dest)) =
                    read::<(PathBuf, PathBuf, PathBuf)>(&self.intent(id))
                {
                    if !record
                        .report
                        .committed
                        .iter()
                        .any(|(_, target, _)| target == &dest)
                    {
                        record.report.errors.push(format!("Transfer interrupted. Inspect original {}, staging or recovery location {} and destination {} before retrying.",src.display(),backup.display(),dest.display()));
                    }
                }
                record.report.retry = record
                    .sources
                    .iter()
                    .filter(|s| {
                        !record
                            .report
                            .committed
                            .iter()
                            .any(|(orig, _, _)| orig == *s)
                    })
                    .cloned()
                    .collect();
            }
            jobs.push(Job {
                id,
                sources: record.sources,
                dest: record.dest,
                mode: record.mode,
                policy: record.policy,
                control: Arc::default(),
                started: None,
                report: Some(record.report),
                interrupted: !record.finished,
                undone: record.undone,
                proofs: Arc::new(Mutex::new(record.proofs)),
            });
        }
        jobs.sort_by_key(|j| j.id);
        Ok(jobs)
    }
    pub fn save(&self, j: &Job) -> io::Result<()> {
        let mut rec = Record::from_job(j);
        rec.proofs = j.proofs.lock().unwrap().clone();
        atomic(&self.path(j.id), &rec)?;
        if rec.finished {
            let _ = fs::remove_file(self.intent(j.id));
        }
        Ok(())
    }
    pub fn remove(&self, id: u64) {
        let _ = fs::remove_file(self.path(id));
    }
    pub fn checkpoint(&self, j: &Job) -> transfer::Checkpoint {
        let path = self.path(j.id);
        let base = Record::from_job(j);
        let proofs = j.proofs.clone();
        Box::new(move |r| {
            let mut rec = base.clone();
            rec.report = r.clone();
            // Persist the committed path before inspecting a potentially large output.
            atomic(&path, &rec)?;
            let snapshot = proofs.lock().unwrap().len();
            let new: Vec<_> = r
                .committed
                .iter()
                .skip(snapshot)
                .map(|(_, d, b)| Proof {
                    dest: fingerprint(d).ok(),
                    backup: b.as_ref().and_then(|p| fingerprint(p).ok()),
                })
                .collect();
            let mut guard = proofs.lock().unwrap();
            guard.extend(new);
            rec.proofs = guard.clone();
            drop(guard);
            atomic(&path, &rec)
        })
    }
}
impl Record {
    fn from_job(j: &Job) -> Self {
        Self {
            id: j.id,
            sources: j.sources.clone(),
            dest: j.dest.clone(),
            mode: j.mode,
            policy: j.policy,
            report: j.report.clone().unwrap_or_default(),
            finished: j.report.is_some() && !j.interrupted,
            undone: j.undone,
            proofs: vec![],
        }
    }
}
fn fingerprint(root: &Path) -> io::Result<[u8; 32]> {
    // Metadata guard, not a byte-integrity proof. Undo always preserves the payload.
    use std::os::windows::ffi::OsStrExt;
    let mut hasher = Sha256::new();
    let mut todo = vec![root.to_owned()];
    while let Some(p) = todo.pop() {
        let m = fs::symlink_metadata(&p)?;
        if m.file_attributes() & 0x400 != 0 {
            return Err(invalid("Refusing to undo through a link"));
        }
        for u in p.as_os_str().encode_wide().chain([0]) {
            hasher.update(u.to_le_bytes());
        }
        for v in [
            m.file_attributes() as u64,
            m.creation_time(),
            m.last_write_time(),
            m.file_size(),
        ] {
            hasher.update(v.to_le_bytes());
        }
        if m.is_dir() {
            let mut children = fs::read_dir(&p)?
                .map(|e| e.map(|e| e.path()))
                .collect::<io::Result<Vec<_>>>()?;
            children.sort();
            todo.extend(children);
        }
    }
    Ok(hasher.finalize().into())
}
impl App {
    pub fn open_history(&mut self, root: PathBuf) {
        if let Ok(p) = read::<Prefs>(&root.join("preferences.json")) {
            self.personal = p.personal.normalized();
            self.release_route = p.release_route;
            self.wallpaper.path = p.wallpaper;
            self.folder_views = p.folder_views;
            self.file_apps = p.file_apps;
            if self.personal.folder_layout.is_none() && self.personal.remember {
                self.personal.folder_layout = self.folder_views.recent_layout();
            }
            if let Some(layout) = self.personal.folder_layout {
                for tab in &mut self.tabs {
                    (tab.layout, tab.tile_size) = layout;
                }
            }
            self.graphite = p.graphite;
            self.workers = p.workers.clamp(1, 4);
        }
        let result =
            Store::open(root.join("transfers")).and_then(|store| Ok((store.load()?, store)));
        match result {
            Ok((jobs, store)) => {
                self.job_id = jobs.last().map_or(0, |j| j.id);
                self.operations = jobs.iter().any(|j| j.interrupted);
                self.jobs = jobs;
                self.store = Some(store);
            }
            Err(e) => self.notice = format!("Transfers disabled: {e}"),
        }
    }
    #[cfg(test)]
    pub fn set_graphite(&mut self, ctx: &Context, value: bool) {
        self.graphite = value;
        self.personal.contrast = false;
        view::apply_palette(ctx, value);
        self.save_prefs();
    }
    pub fn save_prefs(&mut self) {
        if let Some(s) = &self.store {
            if let Err(e) = atomic(
                &s.dir.with_file_name("preferences.json"),
                &Prefs {
                    personal: self.personal,
                    release_route: self.release_route.clone(),
                    wallpaper: self.wallpaper.path.clone(),
                    folder_views: self.folder_views.clone(),
                    file_apps: self.file_apps.clone(),
                    graphite: self.graphite,
                    workers: self.workers,
                },
            ) {
                self.notice = format!("Unable to save settings: {e}");
            }
        }
    }
    pub fn persist(&mut self, id: u64) {
        if let (Some(s), Some(j)) = (&self.store, self.jobs.iter().find(|j| j.id == id)) {
            if let Err(e) = s.save(j) {
                self.notice = format!("History write failed: {e}");
            }
        }
    }
    pub fn recover(&mut self, id: u64) {
        let Some(j) = self.jobs.iter().find(|j| j.id == id && j.interrupted) else {
            return;
        };
        let Some(r) = &j.report else { return };
        if r.retry.is_empty() {
            self.dialog=Some(Dialog{title:"Review completed transfer".into(),detail:"Every selection has a checkpoint. Verify the destination before dismissing this record.".into(),edit:None,op:Some(Change::Dismiss(id)),first:true});
            return;
        }
        let warnings = r.errors.join("\n");
        let files = r.retry.clone();
        let dest = j.dest.clone();
        let mode = j.mode;
        self.offer(files, dest, mode, Policy::Fail);
        if let Some(d) = self.dialog.as_mut() {
            d.detail=format!("Interrupted #{}. {warnings} Check both locations for unrecorded results before restarting unfinished items from the beginning.\n{}",id,d.detail);
            self.recovering = Some(id);
        }
    }
    pub fn dismiss(&mut self, id: u64) {
        if let Some(j) = self.jobs.iter_mut().find(|j| j.id == id) {
            j.interrupted = false;
            if let Some(r) = j.report.as_mut() {
                r.cancelled = !r.retry.is_empty();
                r.retry.clear();
            }
        }
        self.persist(id);
    }
    pub fn offer_undo(&mut self, id: u64) {
        if self.busy || self.transferring() {
            self.notice = "Wait for pending transfers first.".into();
            return;
        }
        let Some(j) = self
            .jobs
            .iter()
            .find(|j| j.id == id && !j.undone && !j.interrupted)
        else {
            return;
        };
        let Some(r) = &j.report else { return };
        if r.committed.is_empty() || !r.errors.is_empty() || r.cancelled {
            return;
        }
        let mut detail=String::from("Restores moves to the original path. Copies and cross-drive outputs are kept beside the destination in a new MonkeyRoam Undo folder. Changed or occupied paths stop undo.\n");
        for (src, dst, _) in &r.committed {
            detail.push_str(&format!("\n{} → {}", src.display(), dst.display()));
        }
        self.dialog = Some(Dialog {
            title: format!("Undo transfer #{id}?"),
            detail,
            edit: None,
            op: Some(Change::Undo(id)),
            first: true,
        });
    }
    pub fn start_undo(&mut self, id: u64, ctx: &Context) {
        if self.busy || self.transferring() {
            return;
        }
        let Some(j) = self
            .jobs
            .iter()
            .find(|j| j.id == id && !j.undone && !j.interrupted)
        else {
            return;
        };
        let mut rec = Record::from_job(j);
        rec.proofs = j.proofs.lock().unwrap().clone();
        self.busy = true;
        send(self.tx.clone(), ctx.clone(), move || {
            Msg::Reversed(id, undo(rec).map_err(|e| e.to_string()))
        });
    }
}
fn undo(rec: Record) -> io::Result<String> {
    let roots = &rec.report.committed;
    if roots.is_empty() || roots.len() != rec.proofs.len() {
        return Err(invalid(
            "Missing checkpoint. Inspect the destination manually.",
        ));
    }
    for ((src, dst, b), proof) in roots.iter().zip(&rec.proofs) {
        if !rec.sources.contains(src)
            || !dst.is_absolute()
            || dst.file_name().is_none()
            || fs::canonicalize(&rec.dest)?
                != fs::canonicalize(dst.parent().ok_or_else(|| invalid("Invalid destination"))?)?
        {
            return Err(invalid("Unexpected destination"));
        }
        if Some(fingerprint(dst)?) != proof.dest {
            return Err(invalid("The destination changed. Undo stopped."));
        }
        if rec.mode == Mode::Move && src.try_exists()? {
            return Err(invalid("Original name already occupied"));
        }
        if let Some(backup) = b {
            if Some(fingerprint(backup)?) != proof.backup {
                return Err(invalid("Recovery copy changed"));
            }
        }
    }
    let mut kept = None;
    for (src, dst, backup) in roots.iter().rev() {
        if rec.mode == Mode::Move && backup.is_none() {
            transfer::guarded_rename(dst, src)?;
            continue;
        }
        if kept.is_none() {
            let folder =
                rec.dest
                    .join(format!("MonkeyRoam Undo {}-{}", rec.id, std::process::id()));
            fs::create_dir(&folder)?;
            kept = Some(folder);
        }
        let parked = kept.as_ref().unwrap().join(dst.file_name().unwrap());
        transfer::guarded_rename(dst, &parked)?;
        if let Some(b) = backup {
            if let Err(e) = transfer::restore_backup(b, src) {
                let _ = transfer::guarded_rename(&parked, dst);
                return Err(e);
            }
        }
    }
    Ok(kept.map_or_else(
        || "Move undone".into(),
        |path| format!("Undo complete. Output kept in {}", path.display()),
    ))
}
