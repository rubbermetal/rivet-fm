//! Open With: a list of all programs to choose from, and whether to use the choice always.
use super::{Part, fail, open_dialog};
use crate::{App, programs};
use eframe::egui::{self, Button, RichText};

pub fn open(app: &mut App) {
    let targets = app.selected.clone();
    open_dialog(app, Part::OpenWith, targets, "");
    app.choices = programs::all().into_iter().filter(|p| p.shown).collect();
    app.always = false;
}

pub fn show(app: &mut App, ctx: &egui::Context) {
    let Some(d) = &app.dialog else { return };
    let (path, error) = (d.targets[0].clone(), d.error.clone());
    let mime = programs::mime(&path);
    let (mut chosen, mut cancel) = (None, false);
    let modal = egui::Modal::new("open with".into()).show(ctx, |ui| {
        ui.set_width(340.0);
        ui.heading("Open With");
        ui.add_space(2.0);
        ui.label(path.file_name().unwrap_or_default().to_string_lossy());
        ui.label(RichText::new(&mime).weak());
        ui.add_space(6.0);
        egui::ScrollArea::vertical().max_height(260.0).auto_shrink([false, true]).show(ui, |ui| {
            for p in &app.choices {
                if ui.add(Button::new(&p.name).frame_when_inactive(false).min_size(egui::vec2(ui.available_width(), 0.0))).clicked() { chosen = Some(p.clone()); }
            }
        });
        if !error.is_empty() { ui.label(RichText::new(&error).color(ui.visuals().error_fg_color)); }
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            ui.checkbox(&mut app.always, "Always use it for this type");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| cancel = ui.button("Cancel").clicked());
        });
    });
    if let Some(p) = chosen {
        if app.always && let Err(e) = programs::set_default(&mime, &p.id) { return fail(app, format!("Cannot save the choice: {e}")); }
        app.dialog = None;
        app.fitting = None;
        app.launch(&p, &path);
    } else if cancel || modal.should_close() { app.dialog = None; }
}
