//! Permissions of several entries at once, and of everything inside folders: files and folders apart, and only the bits that were
//! touched change. A bit that some have and others have not shows a line. Links are never followed.
use super::{Part, open_dialog};
use crate::{App, list::human_size, parts::transfer::count, undo::Was};
use eframe::egui::{self, Checkbox, Context, RichText, Ui};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, atomic::{AtomicBool, Ordering::Relaxed}};
use std::time::Duration;

/// The bits that all of them have, and that any of them has.
#[derive(Clone, Copy)]
struct Bits { all: u32, any: u32, number: usize }

impl Default for Bits { fn default() -> Self { Bits { all: 0o7777, any: 0, number: 0 } } }

impl Bits {
    fn add(&mut self, mode: u32) { self.all &= mode; self.any |= mode; self.number += 1; }
}

/// What was found so far.
#[derive(Clone, Default)]
pub struct Found {
    top: [Bits; 2], // the entries themselves: files, folders
    all: [Bits; 2], // with everything inside
    pub links: usize,
    pub size: u64,
    pub done: bool,
}

impl Found {
    /// Files and folders, with those inside.
    pub fn numbers(&self) -> (usize, usize) { (self.all[0].number, self.all[1].number) }
}

/// The bits to switch on and off.
#[derive(Clone, Copy, Default)]
struct Change { on: u32, off: u32 }

impl Change {
    fn of(self, mode: u32) -> u32 { mode & !self.off | self.on }
    fn any(self) -> bool { self.on | self.off != 0 }
}

pub struct Permissions {
    found: Arc<Mutex<Found>>,
    stop: Arc<AtomicBool>,
    inside: bool,
    change: [Change; 2],
}

impl Drop for Permissions { fn drop(&mut self) { self.stop.store(true, Relaxed); } }

fn walk(path: &Path, top: bool, found: &Mutex<Found>, stop: &AtomicBool) {
    if stop.load(Relaxed) { return; }
    let Ok(info) = path.symlink_metadata() else { return };
    if let Ok(mut f) = found.lock() {
        if info.is_symlink() { f.links += 1; return; }
        let (kind, mode) = (info.is_dir() as usize, info.permissions().mode() & 0o7777);
        f.all[kind].add(mode);
        if top { f.top[kind].add(mode); }
        if info.is_file() { f.size += info.len(); }
    }
    if info.is_dir() { for item in fs::read_dir(path).into_iter().flatten().flatten() { walk(&item.path(), false, found, stop); } }
}

impl Permissions {
    /// Starts to look at the entries, on a thread of its own.
    pub fn new(paths: Vec<PathBuf>) -> Self {
        let (found, stop) = (Arc::new(Mutex::new(Found::default())), Arc::new(AtomicBool::new(false)));
        let (its, end) = (found.clone(), stop.clone());
        std::thread::spawn(move || {
            for path in &paths { walk(path, true, &its, &end); }
            if let Ok(mut f) = its.lock() { f.done = true; }
        });
        Permissions { found, stop, inside: false, change: Default::default() }
    }

    pub fn found(&self, ctx: &Context) -> Found {
        let found = self.found.lock().map(|f| f.clone()).unwrap_or_default();
        if !found.done { ctx.request_repaint_after(Duration::from_millis(100)); }
        found
    }

    pub fn show(&mut self, ui: &mut Ui) {
        let found = self.found(ui.ctx());
        if found.top[1].number > 0 { ui.checkbox(&mut self.inside, "Include everything inside"); ui.add_space(4.0); }
        let ready = !self.inside || found.done;
        let bits = if self.inside { found.all } else { found.top };
        ui.add_enabled_ui(ready, |ui| for (kind, title, last) in [(1, "Folders", "Enter"), (0, "Files", "Execute")] {
            if bits[kind].number == 0 { continue; }
            ui.label(RichText::new(format!("{title} ({})", bits[kind].number)).strong());
            egui::Grid::new(title).num_columns(4).spacing([24.0, 4.0]).show(ui, |ui| {
                for name in ["", "Read", "Write", last] { ui.label(RichText::new(name).weak()); }
                ui.end_row();
                for (name, shift) in [("Owner", 6), ("Group", 3), ("Others", 0)] {
                    ui.label(RichText::new(name).weak());
                    for mask in [4u32 << shift, 2 << shift, 1 << shift] {
                        let change = &mut self.change[kind];
                        let touched = (change.on | change.off) & mask != 0;
                        let mut on = change.of(bits[kind].all) & mask != 0;
                        let mixed = !touched && !on && bits[kind].any & mask != 0;
                        if ui.add(Checkbox::new(&mut on, "").indeterminate(mixed)).changed() {
                            (change.on, change.off) = if on { (change.on | mask, change.off & !mask) } else { (change.on & !mask, change.off | mask) };
                        }
                    }
                    ui.end_row();
                }
            });
            ui.add_space(6.0);
        });
    }

    /// Whether Apply can be chosen: with everything inside, all of it has to be known first.
    pub fn ready(&self) -> bool { !self.inside || self.found.lock().is_ok_and(|f| f.done) }

    pub fn apply(self, app: &mut App, paths: Vec<PathBuf>) -> bool {
        if !self.change.iter().any(|c| c.any()) { return false; }
        let (change, inside) = (self.change, self.inside);
        let undo = app.undo.clone();
        app.side_job("Changing the permissions", move || {
            let mut work = Work { change, inside, home: crate::home(), changed: vec![], failed: vec![], spared: false };
            for path in &paths { work.set(path, true); }
            let mut text = format!("Changed the permissions of {}", count(work.changed.len()));
            if work.spared { text += "; ~/.ssh left as it was"; }
            if let Some(first) = work.failed.first() { text += &format!("; {} failed: {first}", count(work.failed.len())); }
            if !work.changed.is_empty() && let Ok(mut u) = undo.lock() { *u = work.changed; }
            text
        });
        true
    }
}

struct Work { change: [Change; 2], inside: bool, home: PathBuf, changed: Vec<Was>, failed: Vec<String>, spared: bool }

impl Work {
    fn set(&mut self, path: &Path, top: bool) {
        // sshd takes no key when others can write there. Chosen by itself it can be changed.
        if !top && path == self.home.join(".ssh") { self.spared = true; return; }
        let info = match path.symlink_metadata() { Ok(i) => i, Err(e) => return self.failed.push(format!("{}: {e}", path.display())) };
        if info.is_symlink() { return; }
        let old = info.permissions().mode() & 0o7777;
        let new = self.change[info.is_dir() as usize].of(old);
        let mut now = old;
        if info.is_dir() && self.inside {
            // What is added comes first and what is taken away last: the way in has to be open in between.
            if old | new != old && self.write(path, old | new) { now = old | new; }
            match fs::read_dir(path) {
                Ok(items) => for item in items.flatten() { self.set(&item.path(), false); },
                Err(e) => self.failed.push(format!("{}: {e}", path.display())),
            }
        }
        if now != new && !self.write(path, new) { return; }
        if old != new { self.changed.push(Was::new(path, &info, new)); }
    }

    fn write(&mut self, path: &Path, mode: u32) -> bool {
        match fs::set_permissions(path, fs::Permissions::from_mode(mode)) {
            Ok(()) => true,
            Err(e) => { let text = format!("{}: {e}", path.display()); if self.failed.last() != Some(&text) { self.failed.push(text); } false }
        }
    }
}

/// Properties of several entries.
pub fn open(app: &mut App) {
    let targets = app.selected.clone();
    app.permissions = Some(Permissions::new(targets.clone()));
    open_dialog(app, Part::Properties, targets, "");
}

pub fn show(app: &mut App, ctx: &Context) {
    let (Some(d), Some(p)) = (&app.dialog, &mut app.permissions) else { return };
    let targets = d.targets.clone();
    let found = p.found(ctx);
    let (mut done, mut cancel) = (false, false);
    let modal = egui::Modal::new("properties of several".into()).show(ctx, |ui| {
        ui.set_width(380.0);
        ui.heading("Properties");
        ui.add_space(6.0);
        ui.label(format!("{} selected", count(targets.len())));
        ui.label(RichText::new(inside_text(&found)).weak());
        ui.add_space(6.0);
        ui.separator();
        ui.add_space(6.0);
        p.show(ui);
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            done = ui.add_enabled(p.ready(), egui::Button::new("Apply")).clicked();
            cancel = ui.button("Close").clicked();
        });
    });
    if !done && !cancel && !modal.should_close() { return; }
    app.dialog = None;
    let p = app.permissions.take();
    if done && let Some(p) = p && !p.apply(app, targets) { app.status = "Nothing changed".into(); }
}

/// "1.5 MB, 3 folders, 12 files"
pub fn inside_text(found: &Found) -> String {
    let (files, folders) = found.numbers();
    let parts: Vec<String> = [(folders, "folder"), (files, "file"), (found.links, "link")].into_iter().filter(|(n, _)| *n > 0).map(|(n, what)| format!("{n} {what}{}", if n == 1 { "" } else { "s" })).collect();
    format!("{}{}{}{}", human_size(found.size), if parts.is_empty() { "" } else { ", " }, parts.join(", "), if found.done { "" } else { ", counting" })
}
