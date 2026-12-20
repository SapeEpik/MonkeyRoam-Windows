// SPDX-License-Identifier: MPL-2.0
//! Keep the Windows handler objects and their invocation on one STA.
//! Merely opening the flyout reads associations, never file contents.
use super::*;
use crate::{egui, Msg};
use std::sync::mpsc;
use windows::core::PWSTR;

pub(crate) struct Suggestion {
    pub name: String,
    pub icon: Option<egui::ColorImage>,
}

fn owned(value: PWSTR) -> String {
    if value.is_null() {
        return String::new();
    }
    unsafe {
        let text = value.to_string().unwrap_or_default();
        CoTaskMemFree(Some(value.0.cast()));
        text
    }
}

fn recommended(path: &Path) -> Vec<(IAssocHandler, Suggestion)> {
    let Some(ext) = path
        .extension()
        .and_then(|v| v.to_str())
        .filter(|s| !s.is_empty())
    else {
        return vec![];
    };
    let ext = wide(Path::new(&format!(".{ext}")));
    let mut apps = Vec::new();
    let mut seen = std::collections::HashSet::new();
    unsafe {
        let ext = PCWSTR(ext.as_ptr());
        let Ok(list) = SHAssocEnumHandlers(ext, ASSOC_FILTER_RECOMMENDED) else {
            return vec![];
        };
        let mut buf = vec![0u16; 32768];
        let mut len = buf.len() as u32;
        let default = if AssocQueryStringW(
            ASSOCF_NONE,
            ASSOCSTR_EXECUTABLE,
            ext,
            PCWSTR::null(),
            PWSTR(buf.as_mut_ptr()),
            &mut len,
        )
        .is_ok()
        {
            String::from_utf16_lossy(&buf[..buf.iter().position(|v| *v == 0).unwrap_or(0)])
        } else {
            String::new()
        };
        loop {
            let mut item = [None];
            if list.Next(&mut item, None).is_err() {
                break;
            }
            let Some(handler) = item[0].take() else {
                break;
            };
            let name = handler.GetUIName().map(owned).unwrap_or_default();
            if name.trim().is_empty() || !seen.insert(name.to_lowercase()) {
                continue;
            }
            let program = handler.GetName().map(owned).unwrap_or_default();
            let mut location = PWSTR::null();
            let mut index = 0;
            let _ = handler.GetIconLocation(&mut location, &mut index);
            let resource = owned(location);
            let icon = crate::desktop::resource(&wide(Path::new(&resource)), index)
                .or_else(|| crate::desktop::resource(&wide(Path::new(&program)), 0));
            let first = !default.is_empty() && program.eq_ignore_ascii_case(&default);
            let entry = (handler, Suggestion { name, icon });
            if first {
                apps.insert(0, entry);
            } else {
                apps.push(entry);
            }
        }
    }
    apps
}

pub(crate) struct Channel {
    pub suggestions: mpsc::Receiver<Vec<Suggestion>>,
    pub choose: mpsc::Sender<usize>,
}
pub(crate) fn start(
    path: PathBuf,
    ctx: egui::Context,
    tx: mpsc::Sender<Msg>,
    demo: bool,
) -> Channel {
    let (choose, choice) = mpsc::channel::<usize>();
    let (output, suggestions) = mpsc::channel();
    crate::send(tx, ctx.clone(), move || {
        Msg::Shell(super::more::sta(|| {
            let (handlers, rows): (Vec<_>, Vec<_>) = recommended(&path).into_iter().unzip();
            if output.send(rows).is_err() {
                return Ok(());
            }
            ctx.request_repaint();
            if demo {
                return Ok(());
            }
            if let Ok(index) = choice.recv() {
                if let Some(handler) = handlers.get(index) {
                    let file = wide(&path);
                    unsafe {
                        let item: IShellItem =
                            SHCreateItemFromParsingName(PCWSTR(file.as_ptr()), None)?;
                        let data: IDataObject = item.BindToHandler(None, &BHID_DataObject)?;
                        handler.Invoke(&data)?;
                    }
                }
            }
            Ok(())
        }))
    });
    Channel {
        suggestions,
        choose,
    }
}

#[test]
fn suggestions_are_unique_and_extension_specific() {
    super::more::sta(|| {
        assert!(recommended(Path::new("README")).is_empty());
        let apps = recommended(Path::new("Sample.txt"));
        let names: std::collections::HashSet<_> =
            apps.iter().map(|(_, a)| a.name.to_lowercase()).collect();
        assert_eq!(names.len(), apps.len());
        assert!(!names.contains(""));
        Ok(())
    })
    .unwrap();
}
