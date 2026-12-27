//! Properties: name, folder, type, size (folders: everything inside), modified, owner and permissions, which can be changed.
use super::{Part, fail, permissions::{self, Found, Permissions}};
use crate::{App, Dialog, list::human_size};
use eframe::egui::{self, RichText};
use std::cell::RefCell;
use std::ffi::CString;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};

#[derive(Clone)]
struct Info {
    name: String,
    folder: PathBuf,
    is_folder: bool,
    kind: String,
    size: u64,
    modified: String,
    owner: String,
    group: String,
    mode: u32,
    problem: String, // why the entry cannot be read
}

#[derive(Clone)]
struct Edit {
    name: String,
    owner: String,
    group: String,
    mode: u32,
}

// The state of the open dialog. It lives here and not in Dialog, which only carries the path, the text field and
// the error. It is dropped when the dialog closes.
thread_local! {
    static STATE: RefCell<Option<(PathBuf, Info, Edit)>> = const { RefCell::new(None) };
}

pub fn open(app: &mut App) {
    if app.selected.len() > 1 { return permissions::open(app); }
    let Some(path) = app.selected.first().cloned() else { return };
    let info = read(&path);
    if info.is_folder { app.permissions = Some(Permissions::new(vec![path.clone()])); }
    let edit = Edit { name: info.name.clone(), owner: info.owner.clone(), group: info.group.clone(), mode: info.mode };
    STATE.with(|s| *s.borrow_mut() = Some((path.clone(), info, edit)));
    app.dialog = Some(Dialog { part: Part::Properties, targets: vec![path], text: String::new(), error: String::new(), fresh: true });
}

pub fn show(app: &mut App, ctx: &egui::Context) {
    if app.dialog.as_ref().is_some_and(|d| d.targets.len() > 1) { return permissions::show(app, ctx); }
    let Some(path) = app.dialog.as_ref().and_then(|d| d.targets.first().cloned()) else { close(app); return };
    let mut state = STATE.with(|s| s.borrow_mut().take()).unwrap_or_else(|| (path.clone(), read(&path), Edit { name: String::new(), owner: String::new(), group: String::new(), mode: 0 }));
    let info = state.1.clone();
    let error = app.dialog.as_ref().map_or(String::new(), |d| d.error.clone());
    let mut inside = app.permissions.take();
    let found = inside.as_ref().map(|p| p.found(ctx));
    let (mut done, mut cancel) = (false, false);
    let modal = egui::Modal::new("properties".into()).show(ctx, |ui| {
        ui.set_width(470.0);
        ui.heading("Properties");
        ui.add_space(6.0);
        egui::ScrollArea::vertical().max_height(430.0).show(ui, |ui| {
            if !info.problem.is_empty() {
                ui.colored_label(ui.visuals().error_fg_color, &info.problem);
                ui.add_space(6.0);
            }
            general(ui, &info, found.as_ref(), &mut state.2);
            ui.add_space(8.0);
            ui.separator();
            ui.add_space(8.0);
            owner(ui, &mut state.2, &mut inside);
        });
        if !error.is_empty() { ui.colored_label(ui.visuals().error_fg_color, &error); }
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            done = ui.add_enabled(inside.as_ref().is_none_or(Permissions::ready), egui::Button::new("Apply")).clicked();
            cancel = ui.button("Close").clicked();
        });
    });
    if cancel || modal.should_close() { close(app); return; }
    if !done { app.permissions = inside; STATE.with(|s| *s.borrow_mut() = Some(state)); return; }
    let (mut path, info, edit) = state;
    let mut changed = vec![];
    if edit.name != info.name {
        match rename(&path, &edit.name) {
            Ok(to) => { changed.push(format!("renamed to {}", file_name(&to))); crate::undo::remember(&app.undo, crate::undo::Step::Names(vec![(path.clone(), to.clone())])); app.renamed(&path, &to); path = to; }
            Err(problem) => { fail(app, problem); app.permissions = inside; STATE.with(|s| *s.borrow_mut() = Some((path, info, edit))); return; }
        }
    }
    if edit.mode != info.mode {
        let before = path.metadata();
        match std::fs::set_permissions(&path, PermissionsExt::from_mode(edit.mode)) {
            Ok(()) => {
                changed.push("permissions changed".into());
                if let Ok(before) = before { crate::undo::remember(&app.undo, crate::undo::Step::Modes(vec![crate::undo::Was::new(&path, &before, edit.mode)])); }
            }
            Err(e) => { fail(app, format!("Cannot change the permissions: {e}")); app.permissions = inside; STATE.with(|s| *s.borrow_mut() = Some((path, info, edit))); return; }
        }
    }
    if edit.owner != info.owner || edit.group != info.group {
        match chown(&path, &edit.owner, &edit.group) {
            Ok(()) => changed.push("owner changed".into()),
            Err(problem) => { fail(app, problem); app.permissions = inside; STATE.with(|s| *s.borrow_mut() = Some((path, info, edit))); return; }
        }
    }
    app.reload();
    app.select(&path);
    app.status = match changed.is_empty() {
        true => format!("{}: nothing changed", info.name),
        false => format!("{}: {}", info.name, changed.join(", ")),
    };
    if let Some(inside) = inside { inside.apply(app, vec![path]); }
    close(app);
}

fn close(app: &mut App) {
    app.permissions = None;
    app.dialog = None;
    STATE.with(|s| *s.borrow_mut() = None);
}

/// Name, folder, type, size and when it was last changed.
fn general(ui: &mut egui::Ui, info: &Info, found: Option<&Found>, edit: &mut Edit) {
    ui.strong("General");
    ui.add_space(4.0);
    egui::Grid::new("general").num_columns(2).spacing([12.0, 4.0]).show(ui, |ui| {
        row(ui, "Name", |ui| { ui.add(egui::TextEdit::singleline(&mut edit.name).desired_width(f32::INFINITY)); });
        row(ui, "Folder", |ui| { ui.label(info.folder.display().to_string()); });
        row(ui, "Type", |ui| { ui.label(&info.kind); });
        row(ui, "Size", |ui| { ui.label(found.map_or_else(|| format!("{} ({} bytes)", human_size(info.size), info.size), permissions::inside_text)); });
        row(ui, "Modified", |ui| { ui.label(&info.modified); });
    });
}

/// The owner, the group and the permissions, which can be changed. A folder has more of them: permissions.rs.
fn owner(ui: &mut egui::Ui, edit: &mut Edit, inside: &mut Option<Permissions>) {
    ui.strong("Permissions");
    ui.add_space(4.0);
    egui::Grid::new("owner").num_columns(2).spacing([12.0, 4.0]).show(ui, |ui| {
        row(ui, "Owner", |ui| { ui.add(egui::TextEdit::singleline(&mut edit.owner).desired_width(180.0)); });
        row(ui, "Group", |ui| { ui.add(egui::TextEdit::singleline(&mut edit.group).desired_width(180.0)); });
        if inside.is_none() { row(ui, "Mode", |ui| { ui.label(RichText::new(format!("{:04o}", edit.mode)).monospace()); }); }
    });
    ui.add_space(4.0);
    if let Some(inside) = inside { return inside.show(ui); }
    egui::Grid::new("bits").num_columns(4).spacing([24.0, 4.0]).show(ui, |ui| {
        for name in ["", "Read", "Write", "Execute"] { ui.label(RichText::new(name).weak()); }
        ui.end_row();
        for (name, shift) in [("Owner", 6u32), ("Group", 3), ("Others", 0)] {
            ui.label(RichText::new(name).weak());
            for mask in [4u32, 2, 1] { bit(ui, edit, mask, shift); }
            ui.end_row();
        }
    });
}

/// One row: the name on the left, the widget on the right.
fn row(ui: &mut egui::Ui, label: &str, add: impl FnOnce(&mut egui::Ui)) {
    ui.label(RichText::new(label).weak());
    add(ui);
    ui.end_row();
}

/// One permission bit, as a checkbox that changes the mode.
fn bit(ui: &mut egui::Ui, edit: &mut Edit, mask: u32, shift: u32) {
    let mut on = edit.mode & (mask << shift) != 0;
    if ui.checkbox(&mut on, "").changed() {
        edit.mode = if on { edit.mode | (mask << shift) } else { edit.mode & !(mask << shift) };
    }
}

/// Reads everything about one entry. A folder is counted with everything inside it.
fn read(path: &Path) -> Info {
    let meta = match std::fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(e) => return Info { name: file_name(path), folder: folder(path), is_folder: false, kind: String::new(), size: 0,
            modified: String::new(), owner: String::new(), group: String::new(), mode: 0, problem: format!("Cannot read {}: {e}", path.display()) },
    };
    let is_dir = meta.file_type().is_dir();
    Info {
        name: file_name(path),
        folder: folder(path),
        is_folder: is_dir,
        kind: type_of(path, &meta),
        size: meta.len(),
        modified: chrono::DateTime::<chrono::Local>::from(meta.modified().unwrap_or_else(|_| std::time::SystemTime::now())).format("%Y-%m-%d %H:%M").to_string(),
        owner: user(meta.uid()),
        group: group(meta.gid()),
        mode: meta.mode() & 0o7777,
        problem: String::new(),
    }
}

/// Gives the new name to the entry and says where it is now.
fn rename(path: &Path, name: &str) -> Result<PathBuf, String> {
    if name.is_empty() || name == "." || name == ".." { return Err("Enter a name".into()); }
    if name.contains('/') { return Err("A name cannot contain /".into()); }
    let dir = folder(path);
    let to = dir.join(name);
    if to == path { return Ok(path.to_path_buf()); }
    if to.symlink_metadata().is_ok() { return Err(format!("{name} already exists")); }
    std::fs::rename(path, &to).map_err(|e| format!("Cannot rename {} to {name}: {e}", file_name(path)))?;
    Ok(to)
}

/// Gives the entry to another owner or group. Empty names leave it as it is.
fn chown(path: &Path, owner: &str, group: &str) -> Result<(), String> {
    let uid = if owner.is_empty() { None } else { Some(id(owner, users()).ok_or(format!("No such user: {owner}"))?) };
    let gid = if group.is_empty() { None } else { Some(id(group, groups()).ok_or(format!("No such group: {group}"))?) };
    if uid.is_none() && gid.is_none() { return Ok(()); }
    let path = CString::new(path.as_os_str().as_bytes()).map_err(|_| "The path cannot be changed")?;
    // chown(2): -1 leaves the owner or the group as it is.
    unsafe extern "C" { fn chown(path: *const std::os::raw::c_char, uid: u32, gid: u32) -> i32; }
    let result = unsafe { chown(path.as_ptr(), uid.unwrap_or(u32::MAX), gid.unwrap_or(u32::MAX)) };
    if result == 0 { Ok(()) } else { Err(format!("Cannot change the owner: {}", std::io::Error::last_os_error())) }
}

/// The names of the users and groups on this machine, from /etc/passwd and /etc/group.
fn users() -> Vec<(String, u32)> {
    ids("/etc/passwd", 2)
}

fn groups() -> Vec<(String, u32)> {
    ids("/etc/group", 2)
}

/// The names and numbers of a file of names and numbers, such as /etc/passwd.
fn ids(file: &str, column: usize) -> Vec<(String, u32)> {
    std::fs::read_to_string(file).map_or(vec![], |text| text.lines().filter_map(|line| {
        let fields: Vec<&str> = line.split(':').collect();
        let (name, number) = (fields.first()?.to_string(), fields.get(column)?.parse().ok()?);
        Some((name, number))
    }).collect())
}

/// The number of a name, when the machine knows it.
fn id(name: &str, all: Vec<(String, u32)>) -> Option<u32> {
    all.iter().find(|(n, _)| n == name).map(|(_, id)| *id)
}

/// The name of a user number, or the number itself when the machine does not know it.
pub fn user(id: u32) -> String {
    users().iter().find(|(_, n)| *n == id).map_or(id.to_string(), |(name, _)| name.clone())
}

pub fn group(id: u32) -> String {
    groups().iter().find(|(_, n)| *n == id).map_or(id.to_string(), |(name, _)| name.clone())
}

/// What kind of entry it is.
pub fn type_of(path: &Path, meta: &std::fs::Metadata) -> String {
    let kind = meta.file_type();
    if kind.is_symlink() { return format!("Symbolic link to {}", std::fs::read_link(path).map_or(String::new(), |t| t.display().to_string())); }
    if kind.is_dir() { return "Folder".into(); }
    file_type(path)
}

/// "txt file"
pub fn file_type(path: &Path) -> String {
    match path.extension().map(|e| e.to_string_lossy().to_lowercase()) {
        Some(ext) => format!("{ext} file"),
        None => "File".into(),
    }
}

/// The name of an entry, or its whole path when it has none.
fn file_name(path: &Path) -> String {
    path.file_name().map_or_else(|| path.display().to_string(), |n| n.to_string_lossy().into_owned())
}

/// The folder an entry is in.
fn folder(path: &Path) -> PathBuf {
    path.parent().map_or_else(|| PathBuf::from("/"), Path::to_path_buf)
}
