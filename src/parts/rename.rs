//! Rename: asks for the new name of the selected entry and renames it. The name without its extension starts out selected.
use super::{Part, ask_text, fail, name_problem, open_dialog};
use crate::{App, undo::{Step, remember}};
use eframe::egui;

pub fn open(app: &mut App) {
    let Some(path) = app.selected.first().cloned() else { return };
    let name = path.file_name().map_or(String::new(), |n| n.to_string_lossy().into_owned());
    open_dialog(app, Part::Rename, vec![path], &name);
}

/// How many characters at the start of `name` are selected: the name without its extension. A name that is only an
/// extension, such as ".bashrc", and a name without one are selected whole.
fn mark_len(name: &str) -> usize {
    match name.rfind('.') {
        Some(i) if i > 0 => i,
        _ => name.chars().count(),
    }
}

pub fn show(app: &mut App, ctx: &egui::Context) {
    let mark = app.dialog.as_ref().map_or(0, |d| mark_len(&d.text));
    let Some(name) = ask_text(app, ctx, "Rename", "Rename", mark) else { return };
    let Some(path) = app.dialog.as_ref().and_then(|d| d.targets.first().cloned()) else { app.dialog = None; return };
    let old = path.file_name().map_or(String::new(), |n| n.to_string_lossy().into_owned());
    let folder = path.parent().unwrap_or(&app.dir).to_path_buf(); // not always the open one: search finds entries in others
    if name == old { app.dialog = None; return; }
    if let Some(problem) = name_problem(&folder, &name) { return fail(app, problem); }
    let target = folder.join(&name);
    match std::fs::rename(&path, &target) {
        Ok(()) => {
            app.dialog = None;
            remember(&app.undo, Step::Rename(path.clone(), target.clone()));
            app.renamed(&path, &target);
            app.reload();
            app.select(&target);
            app.status = format!("Renamed {old} to {name}");
        }
        Err(e) => fail(app, format!("Cannot rename {old} to {name}: {e}")),
    }
}
