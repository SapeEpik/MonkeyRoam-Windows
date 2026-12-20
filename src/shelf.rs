// SPDX-License-Identifier: MPL-2.0
//! Window-local references. Only a separate, confirmed copy writes to disk.
use super::*;

pub(super) struct Entry {
    path: PathBuf,
    selected: bool,
}
#[derive(Default)]
pub(super) struct Shelf {
    pub open: bool,
    pub(super) items: Vec<Entry>,
}
impl Shelf {
    fn add(&mut self, paths: Vec<PathBuf>) -> usize {
        let key = |p: &Path| p.as_os_str().to_ascii_lowercase();
        let mut existing: std::collections::HashMap<_, usize> = self
            .items
            .iter()
            .enumerate()
            .map(|(i, e)| (key(&e.path), i))
            .collect();
        let before = self.items.len();
        for path in paths {
            if let Some(&i) = existing.get(&key(&path)) {
                self.items[i].selected = true;
            } else {
                existing.insert(key(&path), self.items.len());
                self.items.push(Entry {
                    path,
                    selected: true,
                });
            }
        }
        self.items.len() - before
    }
    fn checked(&self) -> Vec<PathBuf> {
        self.items
            .iter()
            .filter(|e| e.selected)
            .map(|e| e.path.clone())
            .collect()
    }
}
impl App {
    pub(super) fn stage_selection(&mut self) {
        let t = &self.tabs[self.panes[self.active]];
        if t.pending.is_some() || t.unavailable || t.home() || t.selected.is_empty() {
            self.notice = "Select files or folders to add to the shelf.".into();
            return;
        }
        let count = self.shelf.add(t.paths());
        self.notice = format!("{count} added to the shelf. Open another folder to collect more.");
    }
    pub(super) fn shelf_ui(&mut self, ctx: &Context) {
        let t = &self.tabs[self.panes[self.active]];
        let can_copy = !t.home() && !t.unavailable && t.pending.is_none() && !self.busy;
        let mut close = false;
        let mut copy = false;
        let mut add = false;
        let shelf = &mut self.shelf;
        let modal=egui::Modal::new(egui::Id::new("temporary-shelf")).show(ctx,|ui|{
            ui.set_width(620.);
            ui.horizontal(|ui|{
                ui.heading("Shelf");
                ui.weak(format!("{} items",shelf.items.len()));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center),|ui|{close=ui.button("Close").clicked();});
            });
            ui.label("References stay in this window until you remove them or exit. Removing a reference leaves the original in place.");
            ui.horizontal(|ui|{
                add=ui.add_enabled(can_copy&&!t.selected.is_empty(),egui::Button::new("Add selection")).clicked();
                if ui.button("Select all").clicked(){for e in &mut shelf.items{e.selected=true;}}
                if ui.button("Select none").clicked(){for e in &mut shelf.items{e.selected=false;}}
                if ui.button("Remove checked").clicked(){shelf.items.retain(|e|!e.selected);}
            });
            ui.separator();
            if shelf.items.is_empty(){ui.label("Select items in any folder and press Ctrl+Shift+A.");}
            egui::ScrollArea::vertical().max_height((ctx.screen_rect().height()-270.).clamp(100.,390.)).show_rows(ui,46.,shelf.items.len(),|ui,range|{
                for i in range{
                    let e=&mut shelf.items[i];
                    ui.horizontal(|ui|{
                        ui.checkbox(&mut e.selected,"");
                        ui.vertical(|ui|{
                            ui.add(egui::Label::new(egui::RichText::new(label(&e.path)).strong()).truncate());
                            let full=e.path.display().to_string();
                            ui.add(egui::Label::new(egui::RichText::new(&full).small().weak()).truncate()).on_hover_text(full);
                        });
                    });
                }
            });
            ui.separator();
            let count=shelf.items.iter().filter(|e|e.selected).count();
            ui.horizontal(|ui|{
                copy=ui.add_enabled(can_copy&&count>0,egui::Button::new(format!("Copy {count} here…"))).clicked();
                if can_copy{ui.add(egui::Label::new(t.at.display().to_string()).truncate());}
                else{ui.weak("Open a destination folder first.");}
            });
        });
        if close || modal.should_close() {
            self.shelf.open = false;
        } else if copy {
            let paths = self.shelf.checked();
            self.shelf.open = false;
            self.offer(paths, t.at.clone(), Mode::Copy, Policy::Fail);
        } else if add {
            self.stage_selection();
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn readding_unchecked_reference_rechecks_without_duplicate() {
        let mut s = Shelf::default();
        s.add(vec![r"C:\Test\a".into(), r"C:\Test\b".into()]);
        s.items[0].selected = false;
        assert_eq!(s.checked(), [PathBuf::from(r"C:\Test\b")]);
        assert_eq!(s.add(vec![r"c:\test\A".into()]), 0);
        assert_eq!(s.checked().len(), 2);
    }
}
