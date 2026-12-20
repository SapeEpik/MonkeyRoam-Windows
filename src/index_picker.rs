// SPDX-License-Identifier: MPL-2.0
//! Independent, revision-aware index requests for a picker. Never changes the main search.
use super::*;

#[derive(Default)]
pub(crate) struct PickerResults {
    filter: Filter,
    due: Option<Instant>,
    pending: Option<(Filter, mpsc::Receiver<io::Result<worker::Answer>>)>,
    known: Option<u64>,
    pub hits: Vec<Hit>,
    pub status: String,
}

impl PickerResults {
    pub fn update(&mut self, ctx: &egui::Context, filter: &Filter) {
        self.poll(ctx, filter, &worker::base());
    }
    pub(super) fn poll(&mut self, ctx: &egui::Context, filter: &Filter, base: &Path) {
        let now = Instant::now();
        if self.filter != *filter {
            self.filter = filter.clone();
            self.due = Some(now + Duration::from_millis(80));
            self.hits.clear();
            self.known = None;
            self.status = "Searching the index…".into();
        }
        // Keep at most one pipe call in flight, even when typing against a slow worker.
        if let Some((sent, rx)) = &self.pending {
            let reply = match rx.try_recv() {
                Ok(r) => r,
                Err(mpsc::TryRecvError::Disconnected) => Err(io::Error::other("Disconnected")),
                Err(mpsc::TryRecvError::Empty) => return,
            };
            let current = sent == filter;
            self.pending = None;
            if current {
                self.due = Some(now + Duration::from_secs(1));
                match reply {
                    Ok(reply) if reply.settings.enabled => {
                        self.known = Some(reply.revision);
                        if let Some(hits) = reply.hits {
                            // Older workers do not apply the picker's extension restrictions.
                            self.hits = hits
                                .into_iter()
                                .filter(|h| {
                                    let ext = h
                                        .path
                                        .extension()
                                        .and_then(|v| v.to_str())
                                        .unwrap_or_default();
                                    crate::drive_menu::folder_location(&h.path)
                                        && (h.dir
                                            || filter.kind != crate::search::Kind::Folders
                                                && filter.allows_extension(ext))
                                })
                                .collect();
                        }
                        self.status = if reply.settings.paused {
                            "Index paused"
                        } else if reply.status.scanning {
                            "Indexing…"
                        } else if !reply.unavailable.is_empty() {
                            "Some locations are offline"
                        } else {
                            ""
                        }
                        .into();
                        if self.hits.len() == query::LIMIT {
                            self.status =
                                format!("First {} results · Narrow your search", query::LIMIT);
                        }
                    }
                    _ => {
                        self.known = None;
                        self.hits.clear();
                        self.status="Index unavailable. Check Index locations or clear the search to browse.".into();
                        self.due = Some(now + Duration::from_secs(3));
                    }
                }
            }
        }
        let delay = self.due.unwrap_or(now).saturating_duration_since(now);
        if !delay.is_zero() {
            ctx.request_repaint_after(delay);
            return;
        }
        let (tx, rx) = mpsc::channel();
        self.pending = Some((filter.clone(), rx));
        let base = base.to_owned();
        let filter = filter.clone();
        let known = self.known;
        let wake = ctx.clone();
        thread::spawn(move || {
            if tx.send(worker::request(&base, filter, known)).is_ok() {
                wake.request_repaint();
            }
        });
    }
}
