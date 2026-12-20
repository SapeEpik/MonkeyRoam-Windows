// SPDX-License-Identifier: MPL-2.0
//! Background snapshots for visible local panes. Independent of user navigation.
use super::*;
use std::time::Duration;
use windows::{core::PCWSTR, Win32::Storage::FileSystem::GetDriveTypeW};

pub(crate) fn local(path: &Path) -> std::io::Result<bool> {
    use std::path::{Component, Prefix};
    let Some(Component::Prefix(prefix)) = path.components().next() else {
        return Ok(false);
    };
    let Prefix::Disk(letter) = prefix.kind() else {
        return Ok(false);
    };
    let drive = [letter as u16, 58, 92, 0];
    if unsafe { GetDriveTypeW(PCWSTR(drive.as_ptr())) } != 3 {
        return Ok(false);
    }
    use std::os::windows::fs::MetadataExt;
    for p in path.ancestors().collect::<Vec<_>>().into_iter().rev() {
        if fs::symlink_metadata(p)?.file_attributes() & 0x400 != 0 && !crate::cloud::placeholder(p)
        {
            return Ok(false);
        }
    }
    Ok(true)
}
// Compare the raw listing on the worker. An unchanged folder needs no
// FileRow allocation, date formatting, sorting or UI-thread equality pass.
pub(super) fn unchanged(path: &Path, rows: &[FileRow]) -> std::io::Result<bool> {
    let _mode = crate::cloud::expose_placeholders();
    use std::os::windows::fs::MetadataExt;
    let mut old = rows.iter();
    for entry in fs::read_dir(path)? {
        let entry = entry?;
        let Ok(meta) = entry.metadata() else { continue };
        if meta.file_attributes() & 2 != 0 {
            continue;
        }
        let Some(row) = old.next() else {
            return Ok(false);
        };
        if row.modified != meta.last_write_time()
            || row.len != meta.len()
            || row.dir != meta.is_dir()
            || row.availability != cloud::state(meta.file_attributes())
            || row.path.file_name() != Some(entry.file_name().as_os_str())
        {
            return Ok(false);
        }
    }
    Ok(old.next().is_none())
}
impl App {
    pub(super) fn poll_folders(&mut self, ctx: &Context) {
        if self.panes.iter().all(|&i| self.tabs[i].home()) {
            return;
        }
        // Providers can publish placeholder attributes after returning success.
        // Keep normal polling for other panes and very large directories.
        if self
            .cloud_watch
            .as_ref()
            .is_some_and(|(start, _)| start.elapsed() >= Duration::from_secs(8))
        {
            self.cloud_watch = None;
        }
        let watching = |t: &Tab| {
            t.rows.len() <= 4096
                && self
                    .cloud_watch
                    .as_ref()
                    .is_some_and(|(_, paths)| paths.contains(&t.at))
        };
        let regular = Duration::from_secs(3);
        let interval = if self.panes.iter().any(|&i| watching(&self.tabs[i])) {
            Duration::from_millis(750)
        } else {
            regular
        };
        let remaining = regular
            .saturating_sub(self.scanned.elapsed())
            .min(interval.saturating_sub(self.cloud_scanned.elapsed()));
        if !remaining.is_zero() {
            ctx.request_repaint_after(remaining);
            return;
        }
        self.cloud_scanned = Instant::now();
        let regular_due = self.scanned.elapsed() >= regular;
        if regular_due {
            self.scanned = Instant::now();
        }
        ctx.request_repaint_after(interval.min(regular.saturating_sub(self.scanned.elapsed())));
        if self.busy
            || self.dialog.is_some()
            || self.context.is_some()
            || self.details.is_some()
            || self.batch.open
            || self.compare.open
            || self.devices.active()
            || self.shelf.active()
            || self.drag.is_some()
            || self.transferring()
        {
            return;
        }
        for &i in &self.panes {
            let tab = &mut self.tabs[i];
            if (!regular_due && !watching(tab))
                || browse::remote(&tab.at, &self.drives)
                || tab.retry.is_some()
                || tab.request.is_some()
                || tab.unavailable
                || tab.pending.is_some()
                || tab.scan.is_some()
                || tab.home()
                || tab.revision == 0
            {
                continue;
            }
            self.serial += 1;
            let id = self.serial;
            let path = tab.at.clone();
            tab.scan = Some(id);
            let hidden = tab.desktop_hidden;
            let previous = tab.rows.clone();
            let sort = (tab.sort, tab.reverse);
            send(self.tx.clone(), ctx.clone(), move || {
                Msg::Snapshot(
                    id,
                    local(&path).and_then(|fixed| {
                        if !fixed {
                            return Ok(None);
                        }
                        if desktop::public_for(&path).is_none() && unchanged(&path, &previous)? {
                            return Ok(None);
                        }
                        let rows = desktop::listing(&path, hidden)?;
                        Ok((rows != *previous).then(|| Listing::prepare(rows, sort)))
                    }),
                )
            });
        }
    }
    pub(super) fn snapshot(&mut self, id: u64, rows: std::io::Result<Option<Listing>>) {
        let Some(i) = self.tabs.iter().position(|t| t.scan == Some(id)) else {
            return;
        };
        self.tabs[i].scan = None;

        if !self.panes.contains(&i)
            || self.busy
            || self.dialog.is_some()
            || self.context.is_some()
            || self.details.is_some()
            || self.batch.open
            || self.compare.open
            || self.devices.active()
            || self.shelf.active()
            || self.drag.is_some()
            || self.transferring()
        {
            return;
        }
        let tab = &mut self.tabs[i];
        if tab.unavailable || tab.pending.is_some() {
            return;
        }
        let rows = match rows {
            Ok(Some(rows)) => rows,
            Ok(None) => return,
            Err(e) => {
                tab.mark_unavailable();
                self.notice = format!("{} · {e}", tab.at.display());
                return;
            }
        };
        if *tab.rows == rows.rows {
            return;
        }
        let edit = tab.address.clone();
        tab.install_listing(tab.at.clone(), Nav::Refresh, rows);
        tab.address = edit;
    }
}
