//! New Folder: asks for a name, makes the folder and selects it.
use super::{Part, ask_text, fail, name_problem, open_dialog};
use crate::App;
use eframe::egui;

pub fn open(app: &mut App) {
    open_dialog(app, Part::NewFolder, vec![], "New folder");
}

pub fn show(app: &mut App, ctx: &egui::Context) {
    let Some(name) = ask_text(app, ctx, "New folder", "Create", "New folder".len()) else { return };
    if let Some(problem) = name_problem(&app.dir, &name) { return fail(app, problem); }
    let path = app.dir.join(&name);
    match std::fs::create_dir(&path) {
        Ok(()) => {
            app.dialog = None;
            app.reload();
            app.select(&path);
            app.status = format!("Created {name}");
        }
        Err(e) => fail(app, format!("Cannot create {name}: {e}")),
    }
}
