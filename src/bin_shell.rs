// SPDX-License-Identifier: MPL-2.0
//! Windows Recycle Bin. Shell objects never leave the worker's STA.
use std::{collections::HashSet, os::windows::ffi::OsStrExt, path::Path};
use windows::{
    core::{GUID, PCWSTR, PWSTR},
    Win32::{
        System::Com::*,
        UI::Shell::{PropertiesSystem::PROPERTYKEY, *},
    },
};
type Result<T> = std::result::Result<T, String>;
#[derive(Clone, Debug, Eq, PartialEq, Hash)]
pub(super) struct Entry {
    pub id: Vec<u8>,
    pub name: String,
    pub parent: String,
    pub deleted: u64,
    pub size: Option<u64>,
    pub kind: String,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Task {
    Restore,
    Delete,
    Empty,
}
pub(super) struct Request {
    pub task: Task,
    pub targets: Vec<Entry>,
}
pub(super) struct Snapshot {
    pub entries: Vec<Entry>,
    pub message: String,
}
const fn prop(pid: u32) -> PROPERTYKEY {
    PROPERTYKEY {
        fmtid: FMTID_Displaced,
        pid,
    }
}
const SIZE: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0xb725f130_47ef_101a_a5f1_02608c9eebac),
    pid: 12,
};
const KIND: PROPERTYKEY = PROPERTYKEY {
    fmtid: SIZE.fmtid,
    pid: 4,
};
fn string(value: windows::core::Result<PWSTR>) -> Option<String> {
    let p = value.ok()?;
    if p.is_null() {
        return None;
    }
    unsafe {
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0.cast()));
        s
    }
}
fn list() -> windows::core::Result<Vec<(Entry, IShellItem2)>> {
    unsafe {
        let root: IShellItem =
            SHGetKnownFolderItem(&FOLDERID_RecycleBinFolder, KF_FLAG_DEFAULT, None)?;
        let folder: IShellFolder = root.BindToHandler(None, &BHID_SFObject)?;
        let mut iter = None;
        folder
            .EnumObjects(
                None,
                (SHCONTF_FOLDERS.0
                    | SHCONTF_NONFOLDERS.0
                    | SHCONTF_INCLUDEHIDDEN.0
                    | SHCONTF_INCLUDESUPERHIDDEN.0) as u32,
                &mut iter,
            )
            .ok()?;
        let mut entries = vec![];
        let Some(iter) = iter else { return Ok(entries) };
        loop {
            let mut ids = [std::ptr::null_mut()];
            let mut count = 0;
            iter.Next(&mut ids, Some(&mut count)).ok()?;
            if count == 0 {
                break;
            }
            let ptr = ids[0];
            let id = std::slice::from_raw_parts(ptr.cast::<u8>(), ILGetSize(Some(ptr)) as usize)
                .to_vec();
            let item = SHCreateItemWithParent(None, &folder, ptr);
            CoTaskMemFree(Some(ptr.cast()));
            let item: IShellItem2 = item?;
            let name = string(item.GetDisplayName(SIGDN_NORMALDISPLAY))
                .unwrap_or_else(|| "Unknown item".into());
            let name = Path::new(&name)
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or(name);
            let parent = string(item.GetString(&prop(PID_DISPLACED_FROM))).unwrap_or_default();
            let deleted = item
                .GetFileTime(&prop(PID_DISPLACED_DATE))
                .map(|t| (t.dwHighDateTime as u64) << 32 | t.dwLowDateTime as u64)
                .unwrap_or_default();
            let kind = string(item.GetString(&KIND)).unwrap_or_default();
            let size = item.GetUInt64(&SIZE).ok();
            entries.push((
                Entry {
                    id,
                    name,
                    parent,
                    deleted,
                    size,
                    kind,
                },
                item,
            ));
        }
        Ok(entries)
    }
}
fn validate<'a>(
    request: &'a Request,
    live: impl Iterator<Item = &'a Entry>,
) -> Result<HashSet<&'a Entry>> {
    let targets: HashSet<_> = request.targets.iter().collect();
    let mut found = HashSet::new();
    for entry in live {
        if targets.contains(entry) {
            if !found.insert(entry) {
                return Err("Duplicate shell entry. Refresh and retry.".into());
            }
        } else if request.task == Task::Empty {
            return Err("The bin changed. Review the current contents and try again.".into());
        }
    }
    if targets.is_empty() || targets.len() != request.targets.len() || found.len() != targets.len()
    {
        return Err("Selection changed. Refresh and select the items again.".into());
    }
    Ok(targets)
}
fn perform(request: &Request, items: &[(Entry, IShellItem2)]) -> Result<()> {
    let targets = validate(request, items.iter().map(|(e, _)| e))?;
    unsafe {
        let op: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_INPROC_SERVER)
            .map_err(|e| e.to_string())?;
        let mut flags = FOF_NO_UI | FOFX_EARLYFAILURE;
        if request.task == Task::Restore {
            flags |= FOF_RENAMEONCOLLISION;
        }
        op.SetOperationFlags(flags).map_err(|e| e.to_string())?;
        for (entry, item) in items {
            if !targets.contains(entry) {
                continue;
            }
            if request.task == Task::Restore {
                let parent = Path::new(&entry.parent);
                if !parent.is_absolute() || !parent.is_dir() {
                    return Err(format!("Original folder unavailable for {}. Recreate it or reconnect the drive first.",entry.name));
                }
                let path: Vec<_> = parent.as_os_str().encode_wide().chain([0]).collect();
                let dest: IShellItem = SHCreateItemFromParsingName(PCWSTR(path.as_ptr()), None)
                    .map_err(|e| e.to_string())?;
                op.MoveItem(item, &dest, PCWSTR::null(), None)
                    .map_err(|e| e.to_string())?;
            } else {
                op.DeleteItem(item, None).map_err(|e| e.to_string())?;
            }
        }
        op.PerformOperations().map_err(|e| e.to_string())?;
        if op
            .GetAnyOperationsAborted()
            .map_err(|e| e.to_string())?
            .as_bool()
        {
            return Err("Windows could not complete every item. Check the refreshed list.".into());
        }
        Ok(())
    }
}
pub(super) fn run(request: Option<Request>) -> Result<Snapshot> {
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED)
            .ok()
            .map_err(|e| e.to_string())?;
    }
    struct Apartment;
    impl Drop for Apartment {
        fn drop(&mut self) {
            unsafe { CoUninitialize() }
        }
    }
    let _sta = Apartment;
    let mut live = list().map_err(|e| e.to_string())?;
    let mut message = String::new();
    if let Some(req) = request {
        let result = perform(&req, &live);
        live = list().map_err(|e| format!("Refresh required after operation. {e}"))?;
        let remaining: HashSet<_> = live.iter().map(|(e, _)| e).collect();
        let left = req.targets.iter().filter(|e| remaining.contains(e)).count();
        message = match result {
            Err(e) => e,
            Ok(()) if left > 0 => {
                format!("{left} selected items remain. Check permissions and refresh.")
            }
            Ok(()) => format!(
                "{} {} item(s).",
                if req.task == Task::Restore {
                    "Restored"
                } else {
                    "Permanently deleted"
                },
                req.targets.len()
            ),
        };
    }
    Ok(Snapshot {
        entries: live.into_iter().map(|(e, _)| e).collect(),
        message,
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stale_and_duplicate_selection_is_rejected() {
        let original = Entry {
            id: vec![1],
            name: "same.txt".into(),
            parent: r"C:\Studio".into(),
            kind: "Text".into(),
            size: Some(1),
            deleted: 9,
        };
        let other = Entry {
            id: vec![2],
            ..original.clone()
        };
        let mut request = Request {
            task: Task::Delete,
            targets: vec![original.clone()],
        };
        assert!(validate(&request, [&other].into_iter()).is_err());
        assert!(validate(&request, [&original, &original].into_iter()).is_err());
        assert!(validate(&request, [&original, &other].into_iter()).is_ok());
        request.task = Task::Empty;
        assert!(validate(&request, [&original, &other].into_iter()).is_err());
        assert!(validate(&request, [&original].into_iter()).is_ok());
        request.targets.clear();
        assert!(validate(&request, [].into_iter()).is_err());
    }
    #[test]
    #[ignore = "uses only fresh fixtures in the Windows Recycle Bin"]
    fn isolated_round_trip() {
        if std::env::var("ORBIT_TEST_BIN").as_deref() != Ok("1") {
            return;
        }
        let temp = std::env::temp_dir().join(format!(
            "Orbit-bin-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir(&temp).unwrap();
        for task in [Task::Restore, Task::Delete] {
            let name = format!("orbit-{}-{task:?}.txt", std::process::id());
            let path = temp.join(&name);
            std::fs::write(&path, b"Orbit fixture").unwrap();
            crate::shell::recycle(std::slice::from_ref(&path)).unwrap();
            assert!(!path.exists());
            let snapshot = run(None).unwrap();
            let matches = |e: &Entry| {
                e.name.eq_ignore_ascii_case(&name)
                    && std::fs::canonicalize(&e.parent)
                        .is_ok_and(|p| p == std::fs::canonicalize(&temp).unwrap())
            };
            let targets: Vec<_> = snapshot.entries.into_iter().filter(matches).collect();
            assert_eq!(targets.len(), 1);
            assert!(targets[0].name.starts_with("orbit-"));
            assert!(targets[0].deleted > 0);
            let result = run(Some(Request { task, targets })).unwrap();
            println!("{}", result.message);
            assert!(!result.entries.iter().any(matches));
            if task == Task::Restore {
                assert_eq!(std::fs::read(&path).unwrap(), b"Orbit fixture");
                std::fs::remove_file(path).unwrap();
            }
        }
        // Exercise the Empty path with a strictly isolated shell-item list.
        let mut fixtures = Vec::new();
        for n in 0..2 {
            let path = temp.join(format!("orbit-empty-{}-{n}.txt", std::process::id()));
            std::fs::write(&path, b"Orbit fixture").unwrap();
            fixtures.push(path);
        }
        crate::shell::recycle(&fixtures).unwrap();
        unsafe {
            CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok().unwrap();
        }
        {
            let only_test = |e: &Entry| {
                fixtures
                    .iter()
                    .any(|f| f.file_name().unwrap() == e.name.as_str())
                    && std::fs::canonicalize(&e.parent)
                        .is_ok_and(|p| p == std::fs::canonicalize(&temp).unwrap())
            };
            let items: Vec<_> = list()
                .unwrap()
                .into_iter()
                .filter(|(e, _)| only_test(e))
                .collect();
            assert_eq!(items.len(), 2);
            let request = Request {
                task: Task::Empty,
                targets: items.iter().map(|(e, _)| e.clone()).collect(),
            };
            perform(&request, &items).unwrap();
            assert!(!list().unwrap().iter().any(|(e, _)| only_test(e)));
        }
        unsafe {
            CoUninitialize();
        }
        std::fs::remove_dir(temp).unwrap();
    }
}
