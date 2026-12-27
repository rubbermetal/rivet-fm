//! New File: asks for a name, makes an empty file and selects it. Never overwrites anything.
use super::{Part, ask_text, fail, name_problem, open_dialog};
use crate::App;
use eframe::egui;

pub fn open(app: &mut App) {
    open_dialog(app, Part::NewFile, vec![], "New file");
}

pub fn show(app: &mut App, ctx: &egui::Context) {
    let Some(name) = ask_text(app, ctx, "New file", "Create", "New file".len()) else { return };
    if let Some(problem) = name_problem(&app.dir, &name) { return fail(app, problem); }
    let path = app.dir.join(&name);
    // create_new: the file is made only when nothing else has that name, so an existing file is never overwritten.
    match std::fs::OpenOptions::new().write(true).create_new(true).open(&path) {
        Ok(_) => {
            app.dialog = None;
            app.reload();
            app.select(&path);
            app.status = format!("Created {name}");
        }
        Err(e) => fail(app, format!("Cannot create {name}: {e}")),
    }
}
