//! Bookmarks: the user's own folders in the left column, in an order of their own. They are kept in ~/.config/rivet-fm/bookmarks.json,
//! which every window reads again when it changes.
use crate::{App, menu::item, parts::{Part, ask_text, fail, open_dialog, transfer::file_name}, programs};
use eframe::egui::{self, Button, Context, RichText, Sense, Stroke, Ui};
use serde_json::{Value, json};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

#[derive(Clone, Debug, PartialEq)]
pub struct Bookmark { name: String, path: PathBuf }

#[derive(Default)]
pub struct Bookmarks {
    all: Vec<Bookmark>,
    seen: Option<SystemTime>, // the file, when it was read
    dragged: Option<usize>,
}

fn file() -> PathBuf { programs::config_home().join("rivet-fm/bookmarks.json") }

fn parse(text: &str) -> Result<Vec<Bookmark>, String> {
    let list: Vec<Value> = serde_json::from_str(text).map_err(|e| e.to_string())?;
    list.iter().map(|b| Some(Bookmark { name: b["name"].as_str()?.into(), path: b["path"].as_str()?.into() })).collect::<Option<_>>().ok_or("a bookmark without a name or a path".into())
}

fn text(all: &[Bookmark]) -> String {
    let list: Vec<Value> = all.iter().map(|b| json!({ "name": b.name, "path": b.path.to_string_lossy() })).collect();
    format!("{:#}\n", Value::from(list))
}

fn read(file: &Path) -> Result<Vec<Bookmark>, String> {
    match fs::read_to_string(file) {
        Ok(t) => parse(&t),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(vec![]),
        Err(e) => Err(e.to_string()),
    }
}

/// The new file takes the place of the old one in one step; when that is a link, of what it leads to.
fn write(file: &Path, all: &[Bookmark]) -> std::io::Result<()> {
    let file = file.canonicalize().unwrap_or(file.into());
    if let Some(dir) = file.parent() { fs::create_dir_all(dir)?; }
    let new = file.with_extension(format!("{}.new", std::process::id()));
    fs::write(&new, text(all)).and_then(|()| fs::rename(&new, &file)).inspect_err(|_| { let _ = fs::remove_file(&new); })
}

/// Takes one from its place and puts it before the one that is at `to`.
fn put(all: &mut Vec<Bookmark>, from: usize, to: usize) {
    if from >= all.len() { return; }
    let one = all.remove(from);
    all.insert(if to > from { to - 1 } else { to }.min(all.len()), one);
}

/// Follows folders that got another place. Whether there were any.
fn follow(all: &mut [Bookmark], old: &Path, new: &Path) -> bool {
    let mut any = false;
    for b in all {
        let Ok(rest) = b.path.strip_prefix(old) else { continue };
        let path = if rest.as_os_str().is_empty() { new.to_path_buf() } else { new.join(rest) };
        // The name stays when the user chose it.
        if b.name == file_name(&b.path) { b.name = file_name(&path); }
        b.path = path;
        any = true;
    }
    any
}

impl App {
    /// Changes the list as it is on the disk now: another window may have changed it.
    fn change_bookmarks(&mut self, change: impl FnOnce(&mut Vec<Bookmark>)) -> bool {
        let file = file();
        let result = read(&file).and_then(|mut all| { change(&mut all); write(&file, &all).map_err(|e| e.to_string()) });
        if let Err(e) = &result { self.status = format!("Cannot change the bookmarks: {e}"); }
        self.bookmarks.seen = None;
        result.is_ok()
    }

    fn look_at_bookmarks(&mut self) {
        let file = file();
        let now = fs::metadata(&file).and_then(|m| m.modified()).ok();
        if now.is_some() && now == self.bookmarks.seen { return; }
        self.bookmarks.seen = now;
        match read(&file) { Ok(all) => self.bookmarks.all = all, Err(e) => self.status = format!("Cannot read the bookmarks: {e}") }
    }

    pub fn add_bookmark(&mut self, path: &Path) {
        if !path.is_absolute() { return; } // the trash
        let name = file_name(path);
        if path.to_str().is_none() { self.status = format!("{name} cannot be a bookmark: its name is not proper text"); return; }
        self.look_at_bookmarks();
        if self.bookmarks.all.iter().any(|b| b.path == path) { self.status = format!("{name} is a bookmark already"); return; }
        let new = Bookmark { name: name.clone(), path: path.into() };
        if self.change_bookmarks(|all| all.push(new)) { self.status = format!("Added {name} to the bookmarks"); }
    }

    /// Something has moved or got another name.
    pub fn move_bookmarks(&mut self, old: &Path, new: &Path) {
        self.look_at_bookmarks();
        if self.bookmarks.all.iter().any(|b| b.path.starts_with(old)) { self.change_bookmarks(|all| { follow(all, old, new); }); }
    }

    pub fn bookmarks_list(&mut self, ui: &mut Ui) {
        self.look_at_bookmarks();
        if self.bookmarks.all.is_empty() { return; }
        ui.add_space(12.0);
        ui.label(RichText::new("BOOKMARKS").small().weak());
        let (all, mut rows) = (self.bookmarks.all.clone(), vec![]);
        ui.with_layout(egui::Layout::top_down_justified(egui::Align::Min), |ui| for (i, b) in all.iter().enumerate() {
            let there = b.path.is_dir();
            let name = if there { RichText::new(&b.name) } else { RichText::new(&b.name).weak() };
            let r = ui.push_id(("bookmark", i), |ui| ui.add(Button::selectable(self.dir == b.path, name).truncate().sense(Sense::click_and_drag()))).inner;
            rows.push(r.rect);
            if there { self.drop_here(r.rect, &b.path); }
            if r.drag_started_by(egui::PointerButton::Primary) { self.bookmarks.dragged = Some(i); }
            r.context_menu(|ui| {
                ui.set_min_width(170.0);
                if item(ui, there, "Open", "") { self.go(b.path.clone()); }
                if item(ui, there, "Open in New Tab", "") { self.open_tab(b.path.clone(), true); }
                ui.separator();
                if item(ui, true, "Rename Bookmark", "") { open_dialog(self, Part::NameBookmark, vec![b.path.clone()], &b.name); }
                if item(ui, true, "Remove Bookmark", "") && self.change_bookmarks(|all| all.retain(|x| x.path != b.path)) { self.status = format!("Removed the bookmark {}", b.name); }
            });
            if r.clicked() || r.middle_clicked() {
                if !there { self.status = format!("{} is not there now", b.path.display()); }
                else if r.clicked() { self.go(b.path.clone()); } else { self.open_tab(b.path.clone(), false); }
            }
            if self.bookmarks.dragged.is_none() && self.can_hint() { r.on_hover_text(b.path.display().to_string()); }
        });
        self.sort_bookmarks(ui, &all, &rows);
    }

    /// A bookmark is being dragged to another place in the list.
    fn sort_bookmarks(&mut self, ui: &Ui, all: &[Bookmark], rows: &[egui::Rect]) {
        let Some(from) = self.bookmarks.dragged else { return };
        let (at, down) = ui.input(|i| (i.pointer.latest_pos(), i.pointer.primary_down()));
        let list = rows.iter().fold(egui::Rect::NOTHING, |a, b| a.union(*b));
        let to = at.filter(|p| list.expand(20.0).contains(*p)).map(|p| rows.iter().filter(|r| r.center().y < p.y).count());
        if let Some(to) = to {
            let y = if to == 0 { list.top() - 1.0 } else { rows[to - 1].bottom() + 1.0 };
            ui.painter().hline(list.x_range(), y, Stroke::new(2.0_f32, ui.visuals().selection.bg_fill));
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
        }
        if down { return; }
        self.bookmarks.dragged = None;
        // from and to count in the list that was shown.
        if let (Some(to), Some(one)) = (to, all.get(from)) && to != from && to != from + 1 {
            let (one, before) = (one.path.clone(), all.get(to).map(|b| b.path.clone()));
            self.change_bookmarks(|all| {
                let place = |p: &Path| all.iter().position(|b| b.path == p);
                if let Some(from) = place(&one) { let to = before.and_then(|b| place(&b)).unwrap_or(all.len()); put(all, from, to); }
            });
        }
    }
}

/// The dialog Rename Bookmark.
pub fn show(app: &mut App, ctx: &Context) {
    let mark = app.dialog.as_ref().map_or(0, |d| d.text.chars().count());
    let Some(name) = ask_text(app, ctx, "Rename Bookmark", "Rename", mark) else { return };
    let name = name.trim().to_string();
    if name.is_empty() { return fail(app, "Enter a name".into()); }
    let Some(path) = app.dialog.take().and_then(|d| d.targets.into_iter().next()) else { return };
    app.change_bookmarks(|all| for b in all.iter_mut().filter(|b| b.path == path) { b.name = name.clone(); });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn some(names: &[&str]) -> Vec<Bookmark> { names.iter().map(|n| Bookmark { name: n.to_string(), path: Path::new("/d").join(n) }).collect() }
    fn names(all: &[Bookmark]) -> String { all.iter().map(|b| b.name.as_str()).collect::<Vec<_>>().join(" ") }

    #[test]
    fn written_and_read_again() {
        let all = some(&["a \"b\"", "é", "c\nd"]);
        assert_eq!(parse(&text(&all)).unwrap(), all);
        assert!(parse("").is_err() && parse("{}").is_err() && parse("[{\"name\":1}]").is_err());
        let dir = std::env::temp_dir().join(format!("rivet-bookmarks-{}", std::process::id()));
        let (file, link) = (dir.join("x/real.json"), dir.join("link.json"));
        assert_eq!(read(&file).unwrap(), []);
        write(&file, &all).unwrap();
        std::os::unix::fs::symlink(&file, &link).unwrap();
        write(&link, &all[..1]).unwrap();
        assert_eq!(read(&file).unwrap(), all[..1]);
        assert!(link.is_symlink() && fs::read_dir(dir.join("x")).unwrap().count() == 1);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn put_elsewhere() {
        for (from, to, right) in [(0, 3, "b c a"), (2, 0, "c a b"), (0, 2, "b a c"), (1, 1, "a b c"), (1, 2, "a b c"), (5, 0, "a b c")] {
            let mut all = some(&["a", "b", "c"]);
            put(&mut all, from, to);
            assert_eq!(names(&all), right, "{from} {to}");
        }
    }

    #[test]
    fn a_folder_that_moves_takes_its_bookmarks_along() {
        let mut all = some(&["a", "a/in", "ab"]);
        all[1].name = "Mine".into();
        assert!(follow(&mut all, Path::new("/d/a"), Path::new("/e/z")));
        assert_eq!(all.iter().map(|b| format!("{}={}", b.name, b.path.display())).collect::<Vec<_>>(), ["z=/e/z", "Mine=/e/z/in", "ab=/d/ab"]);
        assert!(!follow(&mut all, Path::new("/x"), Path::new("/y")));
    }
}
