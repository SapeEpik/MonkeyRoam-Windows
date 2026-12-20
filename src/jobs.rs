// SPDX-License-Identifier: MPL-2.0
//! Checkpointed FIFO. Only one transfer mutates the filesystem at a time.
use super::*;
use std::sync::atomic::Ordering;
use std::time::Duration;

pub(super) struct Job {
    pub id: u64,
    pub undone: bool,
    pub interrupted: bool,
    pub proofs: journal::Proofs,
    pub sources: Vec<PathBuf>,
    pub dest: PathBuf,
    pub mode: Mode,
    pub policy: Policy,
    pub control: Arc<Control>,
    pub started: Option<Instant>,
    pub report: Option<Report>,
}
impl App {
    pub(super) fn transferring(&self) -> bool {
        self.jobs.iter().any(|j| j.report.is_none())
    }
    pub(super) fn offer(
        &mut self,
        sources: Vec<PathBuf>,
        dest: PathBuf,
        mode: Mode,
        policy: Policy,
    ) {
        if sources.is_empty() {
            self.notice = "Select files or folders first.".into();
            return;
        }
        let mut detail = format!("{} selection(s) to {}\n", sources.len(), dest.display());
        for p in sources.iter().take(5) {
            detail.push_str(&format!("\n{}", p.display()));
        }
        if sources.len() > 5 {
            detail.push_str(&format!("\n… and {} more", sources.len() - 5));
        }
        self.dialog = Some(Dialog {
            title: if mode == Mode::Copy {
                "Copy files and folders?"
            } else {
                "Move files and folders?"
            }
            .into(),
            detail,
            edit: None,
            op: Some(Change::Transfer(sources, dest, mode, policy)),
            first: true,
        });
    }
    pub(super) fn enqueue(
        &mut self,
        sources: Vec<PathBuf>,
        dest: PathBuf,
        mode: Mode,
        policy: Policy,
        ctx: &Context,
    ) {
        if self.store.is_none() && !self.demo {
            self.notice="Transfers disabled. Check history access or close another MonkeyRoam window and restart.".into();
            return;
        }
        if mode == Mode::Move {
            self.cut = None;
        }
        self.job_id += 1;
        self.jobs.push(Job {
            id: self.job_id,
            sources,
            dest,
            mode,
            policy,
            control: Arc::new(Control {
                approval: Some(self.tx.clone()),
                ..Default::default()
            }),
            started: None,
            report: None,
            undone: false,
            interrupted: false,
            proofs: Default::default(),
        });
        let job = self.jobs.last_mut().unwrap();
        if let Some(store) = &self.store {
            if let Err(e) = store.save(job) {
                self.jobs.pop();
                self.notice = format!("Queue could not be saved: {e}");
                return;
            }
            let cb = store.checkpoint(job);
            let control = Arc::get_mut(&mut job.control).unwrap();
            control.intent = Some(store.intent(job.id));
            control.checkpoint = Some(cb);
        }
        if let Some(id) = self.recovering.take() {
            // Only transfer retry ownership after the replacement job has been
            // accepted and journaled. Cancelling its dialog leaves Retry intact.
            if self.jobs.iter().any(|j| j.id == id && j.interrupted) {
                self.dismiss(id);
            } else if let Some(report) = self
                .jobs
                .iter_mut()
                .find(|j| j.id == id)
                .and_then(|j| j.report.as_mut())
            {
                report.retry.clear();
                self.persist(id);
            }
        }
        self.operations = true;
        self.pump(ctx);
    }
    pub(super) fn pump(&mut self, ctx: &Context) {
        if self.busy {
            return;
        }
        let Some(j) = self.jobs.iter_mut().find(|j| j.report.is_none()) else {
            return;
        };
        ctx.request_repaint_after(Duration::from_millis(100));
        if j.started.is_some() {
            return;
        }
        j.control
            .workers
            .store(self.workers.clamp(1, 4), Ordering::Release);
        j.started = Some(Instant::now());
        let (id, paths, dest, mode, policy, control) = (
            j.id,
            j.sources.clone(),
            j.dest.clone(),
            j.mode,
            j.policy,
            j.control.clone(),
        );
        let tx = self.tx.clone();
        let ui = ctx.clone();
        let launch = thread::Builder::new()
            .name(format!("transfer-{id}"))
            .spawn(move || {
                let r = std::panic::catch_unwind(|| {
                    transfer::run(&paths, &dest, policy, mode, &control)
                })
                .unwrap_or_else(|_| Report {
                    errors: vec![
                        "Worker stopped unexpectedly. Inspect both locations before retrying."
                            .into(),
                    ],
                    ..Default::default()
                });
                let _ = tx.send(Msg::Finished(id, r));
                ui.request_repaint();
            });
        if let Err(e) = launch {
            j.report = Some(Report {
                errors: vec![e.to_string()],
                retry: j.sources.clone(),
                ..Default::default()
            });
            self.persist(id);
        }
    }
    pub(super) fn finish(&mut self, id: u64, report: Report, ctx: &Context) {
        let Some(j) = self
            .jobs
            .iter_mut()
            .find(|j| j.id == id && j.report.is_none())
        else {
            return;
        };
        let summary = format!(
            "Transfer #{id} · {} completed · {} skipped · {} errors{}",
            report.completed,
            report.skipped,
            report.errors.len(),
            if report.cancelled {
                " · Cancelled"
            } else {
                ""
            }
        );
        let refresh: Vec<_> = self
            .tabs
            .iter()
            .enumerate()
            .filter(|(_, t)| {
                t.pending.is_none()
                    && (t.at == j.dest
                        || j.mode == Mode::Move
                            && j.sources
                                .iter()
                                .any(|p| p.parent() == Some(&t.at) || t.at.starts_with(p)))
            })
            .map(|(i, _)| i)
            .collect();
        if j.mode == Mode::Move && !self.shelf.items.is_empty() {
            self.shelf.relocate(
                report
                    .committed
                    .iter()
                    .map(|(a, b, _)| (a.clone(), b.clone()))
                    .collect(),
            );
        }
        j.report = Some(report);
        // Keep only recent completed history. Never evict live jobs.
        let mut complete = 0;
        self.jobs.reverse();
        self.jobs.retain(|j| {
            if j.report.is_none()
                || j.interrupted
                || (!j.undone
                    && j.report
                        .as_ref()
                        .is_some_and(|r| r.committed.iter().any(|(_, _, b)| b.is_some())))
            {
                return true;
            }
            complete += 1;
            if complete > 50 {
                if let Some(store) = &self.store {
                    store.remove(j.id);
                }
                return false;
            }
            true
        });
        self.jobs.reverse();
        for i in refresh {
            self.go(i, self.tabs[i].at.clone(), Nav::Refresh, ctx);
        }
        self.notice = summary;
        self.persist(id);
    }
    pub(super) fn job_action(&mut self, op: Action) {
        let (Action::Pause(id) | Action::Cancel(id) | Action::Retry(id)) = op else {
            return;
        };
        let Some(j) = self.jobs.iter_mut().find(|j| j.id == id) else {
            return;
        };
        match op {
            Action::Pause(_)
                if j.report.is_none()
                    && j.started.is_some()
                    && !j.control.cancelled.load(Ordering::Acquire) =>
            {
                j.control.paused.fetch_xor(true, Ordering::AcqRel);
            }
            Action::Cancel(_) if j.report.is_none() => {
                j.control.cancelled.store(true, Ordering::Release);
                j.control.paused.store(false, Ordering::Release);
                if j.started.is_none() {
                    j.report = Some(Report {
                        cancelled: true,
                        retry: j.sources.clone(),
                        ..Default::default()
                    });
                    self.persist(id);
                }
            }
            Action::Retry(_) => {
                if let Some(r) = &j.report {
                    if j.undone || j.interrupted || r.retry.is_empty() || self.dialog.is_some() {
                        return;
                    }
                    let args = (r.retry.clone(), j.dest.clone(), j.mode, j.policy);
                    self.offer(args.0, args.1, args.2, args.3);
                    self.recovering = Some(id);
                }
            }
            _ => {}
        }
    }
}
// Deterministic UI fixture. No worker is started and no fixture path is accessed.
#[cfg(feature = "capture")]
pub(super) fn sample_jobs() -> Vec<Job> {
    let sample = |id, name: &str, mode, policy| Job {
        id,
        sources: vec![PathBuf::from(name)],
        dest: PathBuf::from(r"D:\Studio\Archive"),
        mode,
        policy,
        control: Arc::default(),
        started: None,
        report: None,
        undone: false,
        interrupted: false,
        proofs: Default::default(),
    };
    let mut finished = sample(1, "Reference images", Mode::Move, Policy::Fail);
    finished.report = Some(Report {
        completed: 1,
        ..Default::default()
    });
    let mut active = sample(2, "Project files", Mode::Copy, Policy::KeepBoth);
    active.started = Some(Instant::now() - Duration::from_secs(8));
    let c = &active.control;
    c.total.store(420, Ordering::Relaxed);
    c.done.store(258, Ordering::Relaxed);
    c.bytes.store(768 * 1024 * 1024, Ordering::Relaxed);
    c.total_bytes.store(1200 * 1024 * 1024, Ordering::Relaxed);
    *c.current.lock().unwrap() = r"C:\Projects\Studio\Assets\Background.png".into();
    vec![
        finished,
        active,
        sample(3, "Design review", Mode::Copy, Policy::Skip),
    ]
}
