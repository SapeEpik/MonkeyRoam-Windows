// SPDX-License-Identifier: MPL-2.0
use crate::model::Tab;
use eframe::egui::{Context, Event, Key};
use std::time::Duration;

#[derive(Default)]
pub struct Jump {
    prefix: String,
    until: f64,
    missing: bool,
    pub(crate) reveal: bool,
}

impl Jump {
    pub fn missing(&self) -> bool {
        self.missing
    }
    pub fn status(&self, ctx: &Context) -> Option<String> {
        let left = self.until - ctx.input(|i| i.time);
        if self.prefix.is_empty() || left <= 0. {
            return None;
        }
        ctx.request_repaint_after(Duration::from_secs_f64(left));
        Some(format!(
            "{}   {}",
            if self.missing {
                "No match for"
            } else {
                "Jump to"
            },
            self.prefix
        ))
    }
}
impl Tab {
    pub fn reveal_match(&mut self) -> Option<usize> {
        if !std::mem::take(&mut self.jump.reveal) {
            return None;
        }
        self.cursor
            .filter(|&pos| {
                self.visible
                    .get(pos)
                    .is_some_and(|i| self.selected.contains(i))
            })
            .or_else(|| self.visible.iter().position(|i| self.selected.contains(i)))
    }
    pub fn typeahead(&mut self, ctx: &Context) -> bool {
        if self.home()
            || self.unavailable
            || self.pending.is_some()
            || self.selected.is_empty()
            || self.visible.is_empty()
        {
            return false;
        }
        ctx.input(|i| {
            if i.modifiers.ctrl || i.modifiers.alt || i.modifiers.command || !i.focused {
                return false;
            }
            if i.time >= self.jump.until || i.key_pressed(Key::Escape) {
                self.jump = Jump::default();
            }
            if i.key_pressed(Key::Backspace) && !self.jump.prefix.is_empty() {
                self.jump.prefix.pop();
                if !self.jump.prefix.is_empty() {
                    self.match_prefix(false, i.time);
                } else {
                    self.jump = Jump::default();
                }
                return true;
            }
            let mut typed = false;
            for event in &i.events {
                if let Event::Text(s) = event {
                    for ch in s.chars().filter(|c| !c.is_control()) {
                        if self.jump.prefix.is_empty() && ch == ' ' {
                            continue;
                        }
                        let letter = ch.to_lowercase().to_string();
                        let cycle = self.jump.prefix == letter;
                        if !cycle {
                            self.jump.prefix.push_str(&letter)
                        }
                        self.match_prefix(cycle, i.time);
                        typed = true;
                    }
                }
            }
            typed
        })
    }
    fn match_prefix(&mut self, cycle: bool, time: f64) {
        let n = self.visible.len();
        let first = self
            .visible
            .iter()
            .position(|i| self.selected.contains(i))
            .unwrap_or(0);
        let hit = (0..n)
            .map(|k| (first + k + usize::from(cycle)) % n)
            .find(|&pos| {
                self.rows[self.visible[pos]]
                    .lower
                    .starts_with(&self.jump.prefix)
            });
        self.jump.until = time + 1.;
        self.jump.missing = hit.is_none();
        if let Some(pos) = hit {
            self.select(pos, false, false);
            self.jump.reveal = true;
        }
    }
}
