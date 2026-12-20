// SPDX-License-Identifier: MPL-2.0
//! Performance controls and bounded diagnostics for each indexed location.
use super::*;
use serde::{Deserialize, Serialize};
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Policy {
    pub cpu: u32,
    pub rate: u32,
    pub adaptive: bool,
    pub battery: bool,
    pub skip_build: bool,
    pub exclude: String,
    pub locations: BTreeMap<PathBuf, Location>,
}
impl Default for Policy {
    fn default() -> Self {
        Self {
            cpu: 85,
            rate: 0,
            adaptive: true,
            battery: true,
            skip_build: false,
            exclude: String::new(),
            locations: Default::default(),
        }
    }
}
#[derive(Clone, Default, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Location {
    pub paused: bool,
    pub rebuild: u64,
    pub compact: u64,
}
#[derive(Default, Clone)]
pub(super) struct Control {
    pub policy: Policy,
    pub command: Location,
    rules: Vec<PathBuf>,
}
impl Control {
    pub fn new(policy: &Policy, path: &Path) -> Self {
        let rules = policy
            .exclude
            .lines()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| PathBuf::from(s.to_lowercase()))
            .collect();
        Self {
            policy: policy.clone(),
            command: policy.locations.get(path).cloned().unwrap_or_default(),
            rules,
        }
    }
    pub fn skip(&self, path: &Path) -> bool {
        if self.policy.skip_build
            && path.file_name().and_then(|s| s.to_str()).is_some_and(|s| {
                [
                    "node_modules",
                    "target",
                    "__pycache__",
                    ".gradle",
                    ".next",
                    "obj",
                ]
                .iter()
                .any(|n| s.eq_ignore_ascii_case(n))
            })
        {
            return true;
        }
        if self.rules.is_empty() {
            return false;
        }
        let lower = path.to_string_lossy().to_lowercase();
        let lower = Path::new(&lower);
        self.rules.iter().any(|p| {
            if p.is_absolute() {
                lower.starts_with(p)
            } else {
                lower.file_name() == p.file_name()
            }
        })
    }
}
#[derive(Clone, Default, Serialize, Deserialize)]
pub(crate) struct Stats {
    pub root: PathBuf,
    pub bytes: u64,
    pub count: usize,
    pub folders: usize,
    pub state: String,
    pub warning: String,
    pub hot: Vec<(PathBuf, u32)>,
    pub saved: u64,
}
#[derive(Default)]
pub(super) struct Activity {
    recent: VecDeque<(Instant, PathBuf)>,
    pub reason: &'static str,
    pub saved: u64,
}
impl Activity {
    pub fn mark(&mut self, path: &Path) {
        if self.recent.len() >= 4096 {
            self.recent.pop_front();
        }
        self.recent.push_back((Instant::now(), path.to_owned()));
    }
    pub fn stats(&self, root: &Path, s: &Shared) -> Stats {
        let mut counts = BTreeMap::new();
        for (_, path) in self
            .recent
            .iter()
            .rev()
            .take_while(|(t, _)| t.elapsed().as_secs() < 3600)
        {
            *counts.entry(path).or_insert(0u32) += 1;
        }
        let mut hot: Vec<_> = counts.into_iter().collect();
        hot.sort_unstable_by_key(|(_, n)| std::cmp::Reverse(*n));
        let status = s.status.lock().unwrap().clone();
        let db = s.data.read().unwrap();
        let state = if s.pause.load(Relaxed) {
            "Paused"
        } else if status.offline {
            "Offline"
        } else if status.scanning {
            if self.reason.is_empty() {
                "Indexing"
            } else {
                self.reason
            }
        } else {
            "Watching"
        };
        Stats {
            root: root.into(),
            bytes: 0,
            count: db.count,
            folders: db.dirs.len(),
            state: state.into(),
            warning: status.warning,
            saved: self.saved,
            hot: hot
                .into_iter()
                .take(3)
                .map(|(p, n)| (p.clone(), n))
                .collect(),
        }
    }
}
pub(super) struct Pace {
    started: Instant,
    checked: Instant,
    work: Duration,
    dirs: u32,
    on_battery: bool,
    busy_until: Instant,
}
impl Default for Pace {
    fn default() -> Self {
        let now = Instant::now();
        Self {
            started: now,
            checked: now - Duration::from_secs(10),
            work: Duration::ZERO,
            dirs: 0,
            on_battery: false,
            busy_until: now,
        }
    }
}
impl Pace {
    pub fn step(&mut self, policy: &Policy, spent: Duration, s: &Shared) {
        if self.checked.elapsed().as_secs() >= 5 {
            self.checked = Instant::now();
            use windows_sys::Win32::System::Power::*;
            let mut power = SYSTEM_POWER_STATUS::default();
            self.on_battery = policy.battery
                && unsafe { GetSystemPowerStatus(&mut power) } != 0
                && power.ACLineStatus == 0;
        }
        self.work += spent;
        self.dirs += 1;
        if policy.adaptive && spent > Duration::from_millis(12) {
            self.busy_until = Instant::now() + Duration::from_secs(2);
        }
        let (cpu, reason) = if self.on_battery && policy.battery {
            (policy.cpu.min(30), "Battery saver")
        } else if policy.adaptive && Instant::now() < self.busy_until {
            (policy.cpu.min(45), "Slow reads · throttled")
        } else {
            (policy.cpu, "")
        };
        let rate = if policy.rate == 0 {
            Duration::ZERO
        } else {
            Duration::from_secs_f64(self.dirs as f64 / policy.rate as f64)
        };
        let target = rate.max(self.work.mul_f64(100. / cpu.clamp(1, 100) as f64));
        if target < Duration::from_millis(20) && self.dirs < 128 {
            return;
        }
        s.activity.lock().unwrap().reason = reason;
        let mut sleep = target
            .saturating_sub(self.started.elapsed())
            .min(Duration::from_secs(1));
        while !sleep.is_zero() && !s.stop.load(Relaxed) && !s.pause.load(Relaxed) {
            let d = sleep.min(Duration::from_millis(40));
            thread::sleep(d);
            sleep -= d;
        }
        self.started = Instant::now();
        self.work = Duration::ZERO;
        self.dirs = 0;
    }
}

#[derive(Default)]
pub(crate) struct Dashboard {
    pub policy: Policy,
    pub original: Policy,
    pub roots: Vec<PathBuf>,
    pub enabled: bool,
    pub paused: bool,
    pub stats: Vec<Stats>,
    pub error: String,
    last: Option<Instant>,
    pending: Option<mpsc::Receiver<io::Result<Vec<Stats>>>>,
}
impl Dashboard {
    fn config() -> io::Result<worker::Settings> {
        match worker::Settings::read(&worker::base()) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Default::default()),
            result => result,
        }
    }
    pub fn new(demo: bool) -> Self {
        if demo {
            return Self::default();
        }
        match Self::config() {
            Ok(c) => Self {
                roots: c.roots,
                policy: c.policy.clone(),
                original: c.policy,
                enabled: c.enabled,
                paused: c.paused,
                ..Default::default()
            },
            Err(e) => Self {
                error: e.to_string(),
                ..Default::default()
            },
        }
    }
    pub fn poll(&mut self, ctx: &egui::Context) {
        if !self.enabled {
            return;
        }
        if let Some(rx) = &self.pending {
            match rx.try_recv() {
                Ok(Ok(stats)) => {
                    self.stats = stats;
                    self.error.clear();
                }
                Ok(Err(e)) => self.error = e.to_string(),
                Err(mpsc::TryRecvError::Empty) => return,
                Err(_) => self.error = "Statistics unavailable.".into(),
            }
            self.pending = None;
        }
        ctx.request_repaint_after(Duration::from_secs(2));
        if self
            .last
            .is_some_and(|t| t.elapsed() < Duration::from_secs(2))
        {
            return;
        }
        self.last = Some(Instant::now());
        let (tx, rx) = mpsc::channel();
        self.pending = Some(rx);
        let wake = ctx.clone();
        thread::spawn(move || {
            let dir = worker::base();
            let reply = worker::request(&dir, Filter::default(), None).and_then(|mut response| {
                if response.diagnostics.is_empty() {
                    return Err(io::Error::other(
                        "Restart the background indexer for live statistics.",
                    ));
                }
                for st in &mut response.diagnostics {
                    st.bytes = fs::metadata(worker::cache(&dir, &st.root)).map_or(0, |m| m.len());
                }
                Ok(response.diagnostics)
            });
            let _ = tx.send(reply);
            wake.request_repaint();
        });
    }
    pub fn apply(&self, finder: &mut Finder) -> io::Result<()> {
        if self.policy == self.original {
            return Ok(());
        }
        let mut cfg = Self::config()?;
        if cfg.policy != self.original {
            return Err(io::Error::other(
                "Index settings changed. Reopen Settings to refresh.",
            ));
        }
        cfg.policy = self.policy.clone();
        cfg.policy.locations.retain(|p, _| cfg.roots.contains(p));
        cfg.save(&worker::base())?;
        finder.resume();
        Ok(())
    }
}
