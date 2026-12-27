//! The details panel: what is selected, else the open folder. Under the list, or beside the icons when there is one pane.
use crate::{App, list, previews::{self, Picture}, parts::{properties, transfer::count}};
use eframe::egui::{self, Context, Frame, Label, RichText, ScrollArea, Ui, vec2};
use std::collections::HashSet;
use std::fs::{self, Metadata};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

const ROWS: usize = 3; // under the list

/// What the panel shows; read again when something else is selected or the folder changes.
pub struct Facts {
    dir: PathBuf,
    selected: Vec<PathBuf>,
    name: String,
    is_dir: bool,
    lines: Vec<(&'static str, String)>,
}

fn time(t: std::io::Result<SystemTime>) -> Option<String> {
    t.ok().map(|t| chrono::DateTime::<chrono::Local>::from(t).format("%Y-%m-%d %H:%M").to_string())
}

/// "rwxr-xr-x (755)"
pub fn mode_text(mode: u32) -> String {
    let bits: String = (0..9).map(|i| if mode & (0o400 >> i) != 0 { ['r', 'w', 'x'][i % 3] } else { '-' }).collect();
    format!("{bits} ({:03o})", mode & 0o7777)
}

/// At most `most` characters, without the middle.
fn short(text: &str, most: usize) -> String {
    let all: Vec<char> = text.chars().collect();
    if all.len() <= most { return text.into(); }
    let half = (most - 1) / 2;
    all[..half].iter().chain(&['…']).chain(&all[all.len() - half..]).collect()
}

fn lines(path: &Path, meta: &Metadata) -> Vec<(&'static str, String)> {
    let size = if meta.is_dir() { fs::read_dir(path).map_or_else(|_| "No access".into(), |d| count(d.count())) } else { list::human_size(meta.len()) };
    let mut lines = vec![("Type", properties::type_of(path, meta)), (if meta.is_dir() { "Contains" } else { "Size" }, size)];
    lines.extend(time(meta.created()).map(|t| ("Created", t)));
    lines.extend(time(meta.modified()).map(|t| ("Modified", t)));
    lines.push(("Owner", format!("{}, {}", properties::user(meta.uid()), properties::group(meta.gid()))));
    lines.push(("Permissions", mode_text(meta.mode())));
    lines
}

impl App {
    fn read_facts(&self) -> Facts {
        let mut facts = Facts { dir: self.dir.clone(), selected: self.selected.clone(), name: String::new(), is_dir: true, lines: vec![] };
        if self.selected.len() > 1 {
            let paths: HashSet<&PathBuf> = self.selected.iter().collect();
            let chosen = || self.entries.iter().filter(|e| paths.contains(&e.path));
            let folders = chosen().filter(|e| e.is_dir).count();
            let files = self.selected.len() - folders;
            (facts.name, facts.is_dir) = (format!("{} selected", count(self.selected.len())), files == 0);
            if folders > 0 { facts.lines.push(("Folders", folders.to_string())); }
            if files > 0 { facts.lines.extend([("Files", files.to_string()), ("Size of the files", list::human_size(chosen().filter(|e| !e.is_dir).map(|e| e.size).sum()))]); }
            return facts;
        }
        let one = self.selected.first();
        if one.is_none() && self.in_trash() {
            (facts.name, facts.lines) = ("Trash".into(), vec![("Contains", count(self.all.len()))]);
            return facts;
        }
        let path = one.unwrap_or(&self.dir);
        let entry = one.and_then(|p| self.entries.iter().find(|e| e.path == *p));
        facts.name = entry.map(|e| e.name.clone()).or_else(|| path.file_name().map(|n| n.to_string_lossy().into_owned())).unwrap_or_else(|| path.display().to_string());
        match path.symlink_metadata() {
            Ok(meta) => {
                // A link to a folder has the icon that the list gives it.
                facts.is_dir = entry.map_or(meta.is_dir(), |e| e.is_dir);
                facts.lines = lines(path, &meta);
            }
            Err(e) => facts.lines = vec![("Cannot be read", e.to_string())],
        }
        if let Some(e) = entry && let Some(from) = &e.from {
            facts.lines.splice(2.min(facts.lines.len()).., [("Deleted", e.modified.clone()), ("Deleted from", from.display().to_string())]);
        } else if self.search.is_some() && let Some(folder) = path.parent() && one.is_some() {
            facts.lines.push(("Folder", folder.display().to_string()));
        }
        facts
    }

    /// The selected file was changed: its line in the list follows, without reading the whole folder again.
    fn reread_selected(&mut self) {
        self.facts = None;
        self.previews.look_again();
        if self.in_trash() { return; }
        let [path] = &self.selected[..] else { return };
        let Some(new) = list::entry(path) else { return };
        for e in self.all.iter_mut().chain(&mut self.entries).filter(|e| e.path == *path) { (e.size, e.modified, e.uid, e.mode) = (new.size, new.modified.clone(), new.uid, new.mode); }
    }

    pub fn details_panel(&mut self, ctx: &Context) {
        if !self.details { return; }
        if self.watch.file_changed() { self.reread_selected(); }
        if self.facts.as_ref().is_none_or(|f| f.dir != self.dir || f.selected != self.selected) {
            self.watch.set_file(match &self.selected[..] { [one] => Some(one.clone()), _ => None });
            self.facts = Some(self.read_facts());
        }
        let picture = match (&self.facts, &self.selected[..]) { (Some(f), [one]) if !f.is_dir => self.previews.get(one, &f.name), _ => None };
        let picture = picture.as_deref();
        let Some(facts) = &self.facts else { return };
        let frame = Frame::side_top_panel(&ctx.style()).inner_margin(10.0);
        if self.icon_view && self.other.is_none() {
            egui::SidePanel::right("details beside").default_width(210.0).width_range(150.0..=420.0).frame(frame).show(ctx, |ui| beside(ui, facts, picture));
        } else {
            egui::TopBottomPanel::bottom("details below").exact_height(100.0).frame(frame).show(ctx, |ui| below(ui, facts, picture));
        }
    }
}

/// The lines, and how big the picture is.
fn all_lines(facts: &Facts, picture: Option<&Picture>) -> Vec<(&'static str, String)> {
    let mut lines = facts.lines.clone();
    if let Some(p) = picture { lines.push(("Dimensions", format!("{} x {}", p.size.0, p.size.1))); }
    lines
}

fn beside(ui: &mut Ui, facts: &Facts, picture: Option<&Picture>) {
    ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
        ui.vertical_centered(|ui| {
            match picture {
                Some(p) => { let (place, _) = ui.allocate_exact_size(vec2(ui.available_width(), 180.0), egui::Sense::hover()); previews::draw(ui, place, p); }
                None => { let (place, _) = ui.allocate_exact_size(vec2(90.0, 80.0), egui::Sense::hover()); list::draw_icon(ui, place, facts.is_dir); }
            }
            ui.add_space(4.0);
            ui.add(Label::new(RichText::new(&facts.name).strong()).wrap());
        });
        ui.add_space(8.0);
        ui.separator();
        for (what, value) in &all_lines(facts, picture) {
            ui.add_space(6.0);
            ui.label(RichText::new(*what).weak().small());
            ui.add(Label::new(value).wrap());
        }
    });
}

fn below(ui: &mut Ui, facts: &Facts, picture: Option<&Picture>) {
    let lines = all_lines(facts, picture);
    ui.horizontal_top(|ui| {
        let (place, _) = ui.allocate_exact_size(vec2(if picture.is_some() { 110.0 } else { 68.0 }, 78.0), egui::Sense::hover());
        match picture { Some(p) => previews::draw(ui, place, p), None => list::draw_icon(ui, place.shrink(5.0), facts.is_dir) }
        ui.add_space(8.0);
        ui.vertical(|ui| {
            ui.add(Label::new(RichText::new(&facts.name).strong()).truncate());
            ui.add_space(2.0);
            ScrollArea::horizontal().auto_shrink(false).show(ui, |ui| {
                egui::Grid::new("details").spacing([10.0, 2.0]).min_row_height(16.0).show(ui, |ui| for row in 0..ROWS {
                    for (what, value) in lines.iter().skip(row).step_by(ROWS) {
                        ui.label(RichText::new(*what).weak());
                        let r = ui.label(short(value, 40));
                        if value.chars().count() > 40 { r.on_hover_text(value); }
                        ui.allocate_space(vec2(6.0, 1.0));
                    }
                    ui.end_row();
                });
            });
        });
    });
}
