// SPDX-License-Identifier: MPL-2.0
//! Per-folder sorting. Older records also carry the last layout for migration.
use crate::model::Tab;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

const LIMIT: usize = 256;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct View {
    path: PathBuf,
    layout: usize,
    tile_size: f32,
    sort: usize,
    reverse: bool,
}

impl View {
    fn matches(&self, path: &Path) -> bool {
        self.path == path || self.path.as_os_str().eq_ignore_ascii_case(path.as_os_str())
    }

    fn valid(&self) -> bool {
        self.layout < 5
            && self.sort < 7
            && (80.0..=180.0).contains(&self.tile_size)
            && self.path.to_str().is_some()
            && crate::drive_menu::folder_location(&self.path)
    }
}

#[derive(Clone, Default, Debug, PartialEq, Serialize, Deserialize)]
#[serde(from = "serde_json::Value")]
pub(crate) struct FolderViews(Vec<View>);

// Keep valid siblings and unrelated preferences when one record is damaged.
impl From<serde_json::Value> for FolderViews {
    fn from(value: serde_json::Value) -> Self {
        let mut views = Self::default();
        if let serde_json::Value::Array(entries) = value {
            for entry in entries.into_iter().rev().take(LIMIT).rev() {
                if let Ok(view) = serde_json::from_value(entry) {
                    views.insert(view);
                }
            }
        }
        views
    }
}

impl FolderViews {
    pub(crate) fn len(&self) -> usize {
        self.0.len()
    }

    fn insert(&mut self, view: View) {
        if !view.valid() {
            return;
        }
        self.0.retain(|v| !v.matches(&view.path));
        if self.len() == LIMIT {
            self.0.remove(0);
        }
        self.0.push(view);
    }

    pub(crate) fn remember(&mut self, tab: &Tab) {
        if tab.home() || tab.unavailable {
            return;
        }
        self.insert(View {
            path: tab.at.clone(),
            layout: tab.layout,
            tile_size: tab.tile_size,
            sort: tab.sort,
            reverse: tab.reverse,
        });
    }

    pub(crate) fn recent_layout(&self) -> Option<(usize, f32)> {
        self.0.last().map(|v| (v.layout, v.tile_size))
    }
    pub(crate) fn sorting(&self, path: &Path) -> (usize, bool) {
        self.0
            .iter()
            .find(|v| v.matches(path))
            .map(|v| (v.sort, v.reverse))
            .unwrap_or_default()
    }
    pub(crate) fn restore(&self, tab: &mut Tab) {
        if tab.home() {
            return;
        }
        let before = (tab.sort, tab.reverse);
        (tab.sort, tab.reverse) = self.sorting(&tab.at);
        if before != (tab.sort, tab.reverse) {
            let anchor = tab.anchor.and_then(|i| tab.visible.get(i)).copied();
            tab.order();
            tab.anchor = anchor.and_then(|i| tab.visible.iter().position(|&id| id == i));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::HOME;

    #[test]
    fn navigation_restores_sort_without_resetting_layout() {
        let mut views = FolderViews::default();
        let mut tab = Tab::new(r"C:\Music".into());
        tab.layout = 4;
        tab.tile_size = 165.;
        tab.sort = 2;
        tab.reverse = true;
        tab.query = "private query".into();
        views.remember(&tab);
        let json = serde_json::to_string(&views).unwrap();
        assert!(!json.contains("private query"));
        let restored: FolderViews = serde_json::from_str(&json).unwrap();
        assert_eq!(restored, views);
        tab.at = r"C:\Music\Albums".into();
        restored.restore(&mut tab);
        assert_eq!(
            (tab.layout, tab.tile_size, tab.sort, tab.reverse),
            (4, 165., 0, false)
        );
        assert_eq!(restored.recent_layout(), Some((4, 165.)));
        tab.layout = 1;
        tab.at = r"c:\MUSIC".into();
        restored.restore(&mut tab);
        assert_eq!(
            (tab.layout, tab.tile_size, tab.sort, tab.reverse),
            (1, 165., 2, true)
        );
        tab.at = HOME.into();
        views.remember(&tab);
        assert_eq!(views.len(), 1);
    }

    #[test]
    fn invalid_records_do_not_discard_valid_views() {
        let valid = serde_json::json!({"path":r"\\example.invalid\share\音楽","layout":3,"tile_size":90.,"sort":1,"reverse":false});
        let mut entries = vec![valid.clone(), serde_json::Value::Null];
        for (field, value) in [
            ("layout", serde_json::json!(5)),
            ("sort", serde_json::json!(7)),
            ("tile_size", serde_json::json!(500)),
            ("path", serde_json::json!("relative")),
        ] {
            let mut bad = valid.clone();
            bad[field] = value;
            entries.push(bad);
        }
        let views: FolderViews = serde_json::from_value(entries.into()).unwrap();
        assert_eq!(views.len(), 1);
        assert_eq!(views.0[0].sort, 1);
        assert_eq!(views.0[0].layout, 3);
        assert_eq!(views.0[0].tile_size, 90.);
    }

    #[test]
    fn eviction_keeps_most_recently_changed_paths() {
        let mut views = FolderViews::default();
        let tab = |i: usize| Tab::new(format!(r"D:\Project {i}").into());
        for i in 0..LIMIT {
            views.remember(&tab(i));
        }
        views.remember(&tab(0));
        views.remember(&tab(LIMIT));
        assert_eq!(views.len(), LIMIT);
        assert!(views.0.iter().any(|v| v.matches(&tab(0).at)));
        assert!(!views.0.iter().any(|v| v.matches(&tab(1).at)));
    }
}
