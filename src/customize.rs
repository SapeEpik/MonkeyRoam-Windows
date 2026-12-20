// SPDX-License-Identifier: MPL-2.0
//! Stable one-based command IDs. Negative IDs keep hidden entries in place.
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Custom {
    pub home: [i8; 4],
    pub sidebar: [i8; 5],
    pub shortcuts: [i8; 8],
    pub tools: [i8; 5],
    pub items: [i8; 15],
    pub background: [i8; 10],
    pub greeting: bool,
    pub name: [char; 24],
}
impl Default for Custom {
    fn default() -> Self {
        Self {
            home: [1, 2, 3, 4],
            sidebar: [1, 2, 3, 4, 5],
            shortcuts: [1, 2, 3, -4, -5, -6, -7, -8],
            tools: [1, 2, 3, 4, 5],
            items: [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15],
            background: [1, 2, 3, 4, 5, 6, 7, 8, 9, 10],
            greeting: true,
            name: ['\0'; 24],
        }
    }
}

pub(crate) fn visible(order: &[i8]) -> impl Iterator<Item = usize> + '_ {
    order.iter().copied().filter(|v| *v > 0).map(|v| v as usize)
}

fn repair<const N: usize>(order: &mut [i8; N], default: [i8; N]) {
    let mut ids = order.map(i8::unsigned_abs);
    ids.sort_unstable();
    if ids.iter().enumerate().any(|(i, id)| *id as usize != i + 1) {
        *order = default;
    }
}

impl Custom {
    pub fn normalize(&mut self) {
        let d = Self::default();
        repair(&mut self.home, d.home);
        repair(&mut self.sidebar, d.sidebar);
        repair(&mut self.shortcuts, d.shortcuts);
        repair(&mut self.tools, d.tools);
        repair(&mut self.items, d.items);
        repair(&mut self.background, d.background);
    }
    pub fn display_name(&self) -> String {
        self.name
            .iter()
            .copied()
            .filter(|c| !c.is_control())
            .collect()
    }
    pub fn set_name(&mut self, value: &str) {
        self.name.fill('\0');
        for (out, c) in self
            .name
            .iter_mut()
            .zip(value.chars().filter(|c| !c.is_control()))
        {
            *out = c;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_damaged_orders_reset() {
        let mut c = Custom {
            home: [-2, 1, 3, 4],
            sidebar: [1, 2, 3, 4, -4],
            tools: [i8::MIN, 2, 3, 4, 5],
            ..Custom::default()
        };
        c.normalize();
        assert_eq!(c.sidebar, Custom::default().sidebar);
        assert_eq!(c.tools, Custom::default().tools);
        assert_eq!(visible(&c.home).collect::<Vec<_>>(), [1, 3, 4]);
    }
    #[test]
    fn legacy_defaults_and_personalized_orders_round_trip() {
        use super::super::Settings;
        let mut s = serde_json::from_str::<Settings>(r#"{"zip_menu":false}"#)
            .unwrap()
            .normalized();
        assert!(!visible(&s.custom.items).any(|id| id == 6));
        assert_eq!(visible(&s.custom.shortcuts).collect::<Vec<_>>(), [1, 2, 3]);
        s.custom.set_name("Zoë 🐒\n");
        s.custom.shortcuts.swap(0, 2);
        s.custom.background[2] = -3;
        let read = serde_json::from_str::<Settings>(&serde_json::to_string(&s).unwrap())
            .unwrap()
            .normalized();
        assert_eq!(read.custom, s.custom);
        assert_eq!(read.custom.display_name(), "Zoë 🐒");
    }
}
