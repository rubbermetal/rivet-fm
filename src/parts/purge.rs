//! Delete For Good and Empty Trash: asks first, and then deletes exactly what the question was about.
use super::{Part, open_dialog};
use crate::{App, parts::transfer::count};
use eframe::egui;

pub fn open(app: &mut App, everything: bool) {
    let targets = if everything { app.all.iter().map(|e| e.path.clone()).collect() } else { app.selected.clone() };
    open_dialog(app, if everything { Part::EmptyTrash } else { Part::Purge }, targets, "");
}

pub fn show(app: &mut App, ctx: &egui::Context) {
    let Some(d) = &app.dialog else { return };
    let (targets, everything) = (d.targets.clone(), d.part == Part::EmptyTrash);
    let name = |path: &std::path::PathBuf| app.all.iter().find(|e| e.path == *path).map_or(String::new(), |e| e.name.clone());
    let (mut done, mut cancel) = (false, false);
    let modal = egui::Modal::new("purge".into()).show(ctx, |ui| {
        ui.set_width(340.0);
        ui.heading(if everything { "Empty Trash" } else { "Delete For Good" });
        ui.add_space(6.0);
        ui.label(match &targets[..] {
            _ if everything => format!("Delete everything in the trash for good, {}?", count(targets.len())),
            [one] => format!("Delete {} for good?", name(one)),
            many => format!("Delete these {} for good?", count(many.len())),
        });
        if !everything && targets.len() > 1 {
            egui::ScrollArea::vertical().max_height(140.0).show(ui, |ui| for t in &targets { ui.label(egui::RichText::new(name(t)).monospace()); });
        }
        ui.add_space(4.0);
        ui.label("This cannot be undone.");
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            done = ui.button(if everything { "Empty Trash" } else { "Delete For Good" }).clicked();
            cancel = ui.button("Cancel").clicked();
        });
    });
    if done { app.dialog = None; app.purge(targets); }
    else if cancel || modal.should_close() { app.dialog = None; }
}
