//! What the file manager can do. Each part has its own file with open(), called by its key or menu entry,
//! and, when it has a dialog, show(), called for every frame while the dialog is open.
//! new_folder.rs is finished: it shows how a part with a dialog works.
pub mod compress;
mod delete;
pub mod link;
mod new_file;
mod new_folder;
mod open_with;
pub mod permissions;
pub mod properties;
mod purge;
mod rename;
pub mod rename_many;
pub mod transfer;
pub mod unpack;

use crate::{App, Dialog};
use eframe::egui::{self, Key, Modifiers, RichText};
use std::path::PathBuf;

#[derive(Clone, Copy, PartialEq)]
pub enum Part { NewFolder, NewFile, Rename, Copy, Cut, Paste, Delete, Properties, OpenWith, Unpack, Compress, Duplicate, Link, Restore, Purge, EmptyTrash, NameBookmark }

impl Part {
    pub const ALL: [Part; 9] = [Part::Duplicate, Part::NewFolder, Part::NewFile, Part::Rename, Part::Copy, Part::Cut, Part::Paste, Part::Delete, Part::Properties];

    pub fn label(self) -> &'static str {
        match self { Part::NewFolder => "New Folder", Part::NewFile => "New File", Part::Rename => "Rename", Part::Copy => "Copy", Part::Cut => "Cut", Part::Paste => "Paste", Part::Delete => "Delete", Part::Properties => "Properties", Part::OpenWith => "Other Program", Part::Unpack => "Unpack", Part::Compress => "Compress", Part::Duplicate => "Duplicate", Part::Link => "Create Link", Part::Restore => "Restore", Part::Purge => "Delete For Good", Part::EmptyTrash => "Empty Trash", Part::NameBookmark => "Rename Bookmark" }
    }

    pub fn key(self) -> Option<(Modifiers, Key)> {
        Some(match self {
            Part::NewFolder => (Modifiers::CTRL | Modifiers::SHIFT, Key::N),
            Part::NewFile => (Modifiers::CTRL, Key::N),
            Part::Duplicate => (Modifiers::CTRL | Modifiers::SHIFT, Key::D),
            Part::Rename => (Modifiers::NONE, Key::F2),
            Part::Delete => (Modifiers::NONE, Key::Delete),
            Part::Properties => (Modifiers::ALT, Key::Enter),
            Part::Copy | Part::Cut | Part::Paste => return None, // App::keys calls them
            Part::OpenWith | Part::Unpack | Part::Compress | Part::Link | Part::Restore | Part::Purge | Part::EmptyTrash | Part::NameBookmark => return None,
        })
    }

    /// Its keys as the menus show them.
    pub fn keys(self) -> &'static str {
        match self { Part::NewFolder => "Ctrl+Shift+N", Part::NewFile => "Ctrl+N", Part::Rename => "F2", Part::Copy => "Ctrl+C", Part::Cut => "Ctrl+X", Part::Paste => "Ctrl+V", Part::Delete => "Del", Part::Properties => "Alt+Enter", Part::Purge => "Del", Part::Duplicate => "Ctrl+Shift+D", Part::OpenWith | Part::Unpack | Part::Compress | Part::Link | Part::Restore | Part::EmptyTrash | Part::NameBookmark => "" }
    }

    /// Whether it can be chosen now.
    pub fn ready(self, app: &App) -> bool {
        if app.in_trash() {
            return match self { Part::Restore | Part::Purge | Part::Delete => !app.selected.is_empty(), Part::EmptyTrash => !app.all.is_empty(), _ => false };
        }
        match self {
            // Search results come from many folders: there is no place to put something new.
            Part::NewFolder | Part::NewFile => app.search.is_none(),
            Part::Restore | Part::Purge | Part::EmptyTrash | Part::NameBookmark => false,
            Part::OpenWith | Part::Unpack => app.selected.len() == 1 && app.selected[0].is_file(),
            Part::Rename | Part::Copy | Part::Cut | Part::Delete | Part::Properties | Part::Compress | Part::Duplicate | Part::Link => !app.selected.is_empty(),
            Part::Paste => app.search.is_none() && !app.clipboard.is_empty(),
        }
    }

    pub fn open(self, app: &mut App) {
        if !self.ready(app) { return; }
        match self {
            Part::NewFolder => new_folder::open(app),
            Part::NewFile => new_file::open(app),
            Part::Rename if app.selected.len() > 1 => rename_many::open(app),
            Part::Rename => { app.many = None; rename::open(app) }
            Part::Copy => transfer::copy(app, false),
            Part::Cut => transfer::copy(app, true),
            Part::Paste => transfer::paste(app),
            Part::Delete if !app.in_trash() => delete::open(app),
            Part::Delete | Part::Purge => purge::open(app, false),
            Part::EmptyTrash => purge::open(app, true),
            Part::Restore => app.restore_selected(),
            Part::Properties => properties::open(app),
            Part::OpenWith => open_with::open(app),
            Part::Unpack => unpack::open(app),
            Part::Compress => compress::open(app),
            Part::Duplicate => transfer::duplicate(app),
            Part::Link => link::open(app),
            Part::NameBookmark => {} // the bookmark opens it
        }
    }

    pub fn show(self, app: &mut App, ctx: &egui::Context) {
        match self {
            Part::NewFolder => new_folder::show(app, ctx),
            Part::NewFile => new_file::show(app, ctx),
            Part::Rename if app.many.is_some() => rename_many::show(app, ctx),
            Part::Rename => rename::show(app, ctx),
            Part::Delete => delete::show(app, ctx),
            Part::Purge | Part::EmptyTrash => purge::show(app, ctx),
            Part::Properties => properties::show(app, ctx),
            Part::OpenWith => open_with::show(app, ctx),
            Part::Unpack => unpack::show(app, ctx),
            Part::Compress => compress::show(app, ctx),
            Part::NameBookmark => crate::bookmarks::show(app, ctx),
            Part::Copy | Part::Cut | Part::Paste | Part::Duplicate | Part::Link | Part::Restore => {}
        }
    }
}

/// Opens the dialog of a part. text: what its text field starts with.
pub fn open_dialog(app: &mut App, part: Part, targets: Vec<PathBuf>, text: &str) {
    app.dialog = Some(Dialog { part, targets, text: text.to_string(), error: String::new(), fresh: true });
}

/// Draws a dialog with one text field. Returns the text when the user pressed Enter or the button `ok`. Escape and
/// Cancel close it. The first `mark` characters are selected when it opens, so typing replaces them.
pub fn ask_text(app: &mut App, ctx: &egui::Context, title: &str, ok: &str, mark: usize) -> Option<String> {
    let dialog = app.dialog.as_mut()?;
    let (mut done, mut cancel) = (false, false);
    let modal = egui::Modal::new("dialog".into()).show(ctx, |ui| {
        ui.set_width(320.0);
        ui.heading(title);
        ui.add_space(6.0);
        let mut field = egui::TextEdit::singleline(&mut dialog.text).desired_width(f32::INFINITY).show(ui);
        if dialog.fresh {
            use egui::text::{CCursor, CCursorRange};
            field.response.request_focus();
            field.state.cursor.set_char_range(Some(CCursorRange::two(CCursor::new(0), CCursor::new(mark))));
            field.state.store(ctx, field.response.id);
            dialog.fresh = false;
        }
        done = field.response.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
        if !dialog.error.is_empty() { ui.label(RichText::new(&dialog.error).color(ui.visuals().error_fg_color)); }
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            done |= ui.button(ok).clicked();
            cancel = ui.button("Cancel").clicked();
        });
    });
    let text = dialog.text.clone();
    if cancel || modal.should_close() { app.dialog = None; return None; }
    done.then_some(text)
}

/// Shows an error in the open dialog, which stays open with the text field active.
pub fn fail(app: &mut App, message: String) {
    if let Some(d) = &mut app.dialog { d.error = message; d.fresh = true; }
}

/// What is wrong with a new name in the current folder, if anything.
pub fn name_problem(folder: &std::path::Path, name: &str) -> Option<String> {
    if name.is_empty() || name == "." || name == ".." { return Some("Enter a name".into()); }
    if name.contains('/') { return Some("A name cannot contain /".into()); }
    folder.join(name).symlink_metadata().is_ok().then(|| format!("{name} already exists"))
}
