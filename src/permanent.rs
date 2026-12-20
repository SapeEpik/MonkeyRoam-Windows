// SPDX-License-Identifier: MPL-2.0
//! Permanent deletion for explicitly reviewed items in one directory.
use super::*;
use crate::{model::Tab, Change, Dialog};
use std::sync::mpsc;

struct Target {
    path: PathBuf,
    dir: bool,
    modified: u64,
    len: u64,
}
pub(crate) struct Plan {
    pub parent: PathBuf,
    roots: Vec<(Target, Identity)>,
}

pub(crate) fn review(tab: &Tab, ctx: &eframe::egui::Context) -> Dialog {
    let parent = tab.at.clone();
    let rows = tab.rows.clone();
    let indices: Vec<_> = tab.selected.iter().copied().collect();
    let names = indices
        .iter()
        .take(12)
        .map(|t| format!("• {}", rows[*t].path.display()))
        .collect::<Vec<_>>()
        .join("\n");
    let extra = if indices.len() > 12 {
        format!("\n…and {} more", indices.len() - 12)
    } else {
        String::new()
    };
    let detail=format!("{} selected. This bypasses the Recycle Bin and cannot be undone. Selected folders include all contents, including hidden files.\n\n{names}{extra}",indices.len());
    let (tx, rx) = mpsc::channel();
    let ctx = ctx.clone();
    std::thread::spawn(move || {
        let selected: Vec<_> = indices
            .iter()
            .map(|&idx| {
                let row = &rows[idx];
                Target {
                    path: row.path.clone(),
                    dir: row.dir,
                    modified: row.modified,
                    len: row.len,
                }
            })
            .collect();
        let _ = tx.send(Plan::prepare(parent, selected));
        ctx.request_repaint();
    });
    Dialog {
        title: "Permanently delete selection?".into(),
        detail,
        edit: None,
        op: Some(Change::CheckingDelete(rx)),
        first: true,
    }
}
impl Target {
    fn checked(&self, access: u32) -> io::Result<(File, Identity, u64)> {
        let (file, meta) = open_access(&self.path, access)?;
        // Directory enumeration can return a cached timestamp. Establish the
        // folder baseline from its open handle before enabling confirmation.
        if self.dir != meta.is_dir()
            || ((!self.dir || access != 0) && self.modified != meta.last_write_time())
            || (!self.dir && self.len != meta.len())
        {
            return Err(io::Error::other("Item changed. Refresh and select again."));
        }
        let id = identify(&file, &meta)?;
        Ok((file, id, meta.last_write_time()))
    }
}
impl Plan {
    fn prepare(parent: PathBuf, targets: Vec<Target>) -> Result<Self, String> {
        if targets.is_empty()
            || targets
                .iter()
                .any(|t| t.path.parent() != Some(&parent) || t.path.file_name().is_none())
        {
            return Err("Select files or folders in the open directory.".into());
        }
        let _pins = ancestors(&targets[0].path).map_err(|e| e.to_string())?;
        let mut roots = Vec::with_capacity(targets.len());
        for mut item in targets {
            let (_, id, timestamp) = item
                .checked(0)
                .map_err(|e| format!("{} · {e}", item.path.display()))?;
            item.modified = timestamp;
            roots.push((item, id));
        }
        Ok(Self { parent, roots })
    }
    pub(crate) fn execute(self) -> Result<(), String> {
        self.execute_progress(|| {})
    }
    pub(crate) fn len(&self) -> usize {
        self.roots.len()
    }
    pub(crate) fn execute_progress(self, completed: impl Fn()) -> Result<(), String> {
        // Check every selected root before the first deletion. Keep ancestors and
        // selected items open without sharing DELETE to prevent path substitution.
        let _pins = ancestors(&self.roots[0].0.path).map_err(|e| e.to_string())?;
        let mut handles = Vec::with_capacity(self.roots.len());
        for (t, expected) in &self.roots {
            let (file, id, _) = t
                .checked(0x10000)
                .map_err(|e| format!("{} · {e}", t.path.display()))?;
            if id != *expected {
                return Err("Selection replaced. Nothing deleted.".into());
            }
            handles.push(file);
        }
        for ((target, _), file) in self.roots.into_iter().zip(handles) {
            remove(file, &target.path, target.dir, 0).map_err(|e| {
                format!(
                    "Stopped at {} · {e}. Some items may already be deleted.",
                    target.path.display()
                )
            })?;
            completed();
        }
        Ok(())
    }
}
fn remove(file: File, path: &Path, dir: bool, depth: usize) -> io::Result<()> {
    if depth > 256 {
        return Err(io::Error::other("Directory nesting limit reached"));
    }
    if dir {
        for entry in fs::read_dir(path)? {
            let child = entry?.path();
            let (handle, meta) = open_access(&child, 0x10000)?;
            remove(handle, &child, meta.is_dir(), depth + 1)?;
        }
    }
    // Delete through the checked handle. Do not clear read-only flags or follow links.
    let disposition = FILE_DISPOSITION_INFO {
        DeleteFile: true.into(),
    };
    unsafe {
        SetFileInformationByHandle(
            handle(&file),
            FileDispositionInfo,
            std::ptr::from_ref(&disposition).cast(),
            std::mem::size_of_val(&disposition) as u32,
        )
    }?;
    Ok(())
}
