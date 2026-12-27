//! Delete: asks first, naming what goes, then moves the selected entries to the trash (crate trash).
use super::{Part, fail, open_dialog};
use crate::{App, trash_view, undo::{Step, remember}};
use eframe::egui::{self, RichText};

pub fn open(app: &mut App) {
    open_dialog(app, Part::Delete, app.selected.clone(), "");
}

/// What the question names: the file name of every target, or its whole path when it has none.
fn names(targets: &[std::path::PathBuf]) -> Vec<String> {
    targets.iter().map(|p| p.file_name().map_or_else(|| p.display().to_string(), |n| n.to_string_lossy().into_owned())).collect()
}

pub fn show(app: &mut App, ctx: &egui::Context) {
    let (targets, error, names) = app.dialog.as_ref().map_or((vec![], String::new(), vec![]), |d| (d.targets.clone(), d.error.clone(), names(&d.targets)));
    let (mut done, mut cancel) = (false, false);
    let modal = egui::Modal::new("delete".into()).show(ctx, |ui| {
        ui.set_width(320.0);
        ui.heading("Delete");
        ui.add_space(6.0);
        if names.is_empty() {
            ui.label("Nothing is selected");
        } else if names.len() == 1 {
            ui.label(format!("Move {} to the trash?", names[0]));
        } else {
            ui.label(format!("Move these {} items to the trash?", names.len()));
            egui::ScrollArea::vertical().max_height(140.0).show(ui, |ui| {
                for name in &names { ui.label(RichText::new(name).monospace()); }
            });
        }
        if !error.is_empty() { ui.label(RichText::new(&error).color(ui.visuals().error_fg_color)); }
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            done = ui.button("Delete").clicked();
            cancel = ui.button("Cancel").clicked();
        });
    });
    if cancel || modal.should_close() { app.dialog = None; return; }
    if !done { return; }
    let (before, real) = (trash_view::records(), trash_view::real(&targets));
    let result = trash::delete_all(&targets);
    // Also when it failed halfway: some of them are in the trash then.
    remember(&app.undo, Step::Delete(trash_view::arrived(real, &before)));
    match result {
        Ok(()) => {
            app.dialog = None;
            app.reload();
            app.status = match names.len() { 1 => format!("Moved {} to the trash", names[0]), _ => format!("Moved {} items to the trash", names.len()) };
        }
        Err(e) => fail(app, match names.len() {
            1 => format!("Cannot delete {}: {e}", names[0]),
            _ => format!("Cannot delete {} items: {e}", names.len()),
        }),
    }
}
