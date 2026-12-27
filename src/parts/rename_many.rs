//! Rename for several entries: one name for all with a number behind it, in the order of the list. What each will be called is shown
//! first. Nothing is overwritten, and either all of them get their new names or none.
use super::{Part, open_dialog, transfer::{count, file_name, free_name}};
use crate::{App, undo::{Step, remember}};
use eframe::egui::{self, Align, DragValue, Key, Label, Layout, RichText, ScrollArea, TextEdit};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

/// Old paths and new ones.
pub type Pairs = Vec<(PathBuf, PathBuf)>;

pub struct Many {
    ends: Vec<String>, // the extension each one keeps
    start: u32,
    digits: usize,
    plan: Pairs,
    taken: HashSet<usize>, // places in the plan whose new name belongs to something else
}

pub fn open(app: &mut App) {
    let chosen: HashSet<&PathBuf> = app.selected.iter().collect();
    let targets: Vec<PathBuf> = app.entries.iter().filter(|e| chosen.contains(&e.path)).map(|e| e.path.clone()).collect();
    if targets.is_empty() { return; }
    let names: Vec<(String, String)> = targets.iter().map(|p| split(&file_name(p), p.is_dir())).collect();
    let name = common(&names.iter().map(|(stem, _)| stem.as_str()).collect::<Vec<_>>());
    let mut many = Many { ends: names.into_iter().map(|(_, end)| end).collect(), start: 1, digits: targets.len().to_string().len(), plan: vec![], taken: HashSet::new() };
    many.make(&targets, &name);
    app.many = Some(many);
    open_dialog(app, Part::Rename, targets, &name);
}

/// "a.tar.gz" -> ("a", ".tar.gz"). A folder has no extension, and neither has ".bashrc".
fn split(name: &str, folder: bool) -> (String, String) {
    let at = match name.rfind('.') { Some(i) if i > 0 && !folder => i, _ => return (name.into(), String::new()) };
    let at = name[..at].strip_suffix(".tar").map_or(at, |s| if s.is_empty() { at } else { s.len() });
    (name[..at].into(), name[at..].into())
}

/// What the names begin with, without a number at its end: "IMG_0001" and "IMG_0002" -> "IMG". The first name when they share nothing.
fn common(names: &[&str]) -> String {
    let mut shared: Vec<char> = names[0].chars().collect();
    for name in names { shared.truncate(shared.iter().zip(name.chars()).take_while(|(a, b)| **a == *b).count()); }
    let shared: String = shared.into_iter().collect();
    let shared = shared.trim_end_matches(|c: char| c.is_ascii_digit() || " _-.(".contains(c));
    if shared.is_empty() { names[0].into() } else { shared.into() }
}

/// "Holiday" -> "Holiday 01.jpg", "Holiday_" -> "Holiday_01.jpg"
fn numbered(name: &str, number: u32, digits: usize, end: &str) -> String {
    let space = if name.chars().last().is_none_or(|c| " _-.(#".contains(c)) { "" } else { " " };
    format!("{name}{space}{number:0digits$}{end}")
}

impl Many {
    fn make(&mut self, targets: &[PathBuf], name: &str) {
        self.plan = targets.iter().zip(&self.ends).zip(self.start..).map(|((p, end), n)| (p.clone(), p.with_file_name(numbered(name, n, self.digits, end)))).collect();
        self.taken = taken(&self.plan);
    }
}

fn same(a: &Path, b: &Path) -> bool {
    matches!((a.symlink_metadata(), b.symlink_metadata()), (Ok(a), Ok(b)) if (a.dev(), a.ino()) == (b.dev(), b.ino()))
}

/// Which new names belong to something that is not renamed itself. On some drives a.txt and A.TXT are the same file.
fn taken(pairs: &[(PathBuf, PathBuf)]) -> HashSet<usize> {
    let leaving: HashSet<&PathBuf> = pairs.iter().map(|(from, _)| from).collect();
    pairs.iter().enumerate().filter(|(_, (from, to))| !leaving.contains(to) && to.symlink_metadata().is_ok() && !same(from, to)).map(|(i, _)| i).collect()
}

/// Takes out what cannot be renamed, as it is gone or its new name is taken, and tells why.
pub fn leave_out(pairs: &mut Pairs) -> Vec<String> {
    let mut why = vec![];
    // A folder that is not there yet comes back with the others.
    pairs.retain(|(from, _)| {
        let gone = from.symlink_metadata().is_err() && from.parent().is_some_and(Path::is_dir);
        if gone { why.push(format!("{}: it is gone", file_name(from))); }
        !gone
    });
    loop {
        let bad = taken(pairs);
        if bad.is_empty() { return why; }
        // What stays keeps its name, which another one may be waiting for.
        let mut i = 0;
        pairs.retain(|(_, to)| { i += 1; let bad = bad.contains(&(i - 1)); if bad { why.push(format!("{} already exists", file_name(to))); } !bad });
    }
}

/// Renames all or, when one fails, none. `inside_first`: what is in a folder before the folder itself; the other way round to undo that.
/// Returns them in the order in which it was done.
pub fn rename_all(pairs: &[(PathBuf, PathBuf)], inside_first: bool) -> Result<Pairs, String> {
    let mut order: Vec<usize> = (0..pairs.len()).filter(|i| pairs[*i].0 != pairs[*i].1).collect();
    let depth = |i: &usize| pairs[*i].0.components().count();
    if inside_first { order.sort_by_key(|i| std::cmp::Reverse(depth(i))); } else { order.sort_by_key(depth); }
    let waiting: HashMap<&Path, usize> = order.iter().map(|i| (pairs[*i].0.as_path(), *i)).collect();
    let (mut done, mut made, mut out) = (HashSet::new(), vec![], vec![]);
    let work = || -> Result<(), String> {
        for first in order {
            if done.contains(&first) { continue; }
            // 1 becomes 2, which becomes 3: the last one goes first.
            let mut chain = vec![first];
            let mut from = pairs[first].0.clone();
            while let Some(next) = waiting.get(pairs[chain[chain.len() - 1]].1.as_path()).copied().filter(|n| !done.contains(n)) {
                if next == first { from = aside(&from, &mut made)?; break; } // they change places
                chain.push(next);
            }
            for i in chain.into_iter().rev() {
                step(if i == first { &from } else { &pairs[i].0 }, &pairs[i].1, &mut made)?;
                done.insert(i);
                out.push(pairs[i].clone());
            }
        }
        Ok(())
    };
    if let Err(e) = work() {
        let stuck: Vec<String> = made.iter().rev().filter(|(from, to)| from.symlink_metadata().is_ok() || fs::rename(to, from).is_err()).map(|(_, to)| to.display().to_string()).collect();
        return Err(if stuck.is_empty() { e } else { format!("{e}; still under a new name: {}", stuck.join(", ")) });
    }
    Ok(out)
}

fn step(from: &Path, to: &Path, made: &mut Pairs) -> Result<(), String> {
    let mut from = from.to_path_buf();
    if same(&from, to) { from = aside(&from, made)?; } // only capitals change, on a drive that does not tell them apart
    if to.symlink_metadata().is_ok() { return Err(format!("{} already exists", file_name(to))); }
    fs::rename(&from, to).map_err(|e| format!("{}: {e}", file_name(to)))?;
    made.push((from, to.into()));
    Ok(())
}

/// Gives it a name in between.
fn aside(from: &Path, made: &mut Pairs) -> Result<PathBuf, String> {
    let to = free_name(from.parent().unwrap_or(Path::new("/")), ".renaming");
    fs::rename(from, &to).map_err(|e| format!("{}: {e}", file_name(from)))?;
    made.push((from.into(), to.clone()));
    Ok(to)
}

pub fn show(app: &mut App, ctx: &egui::Context) {
    let (Some(d), Some(many)) = (&mut app.dialog, &mut app.many) else { app.dialog = None; return };
    let (mut done, mut cancel, mut changed) = (false, false, false);
    let slash = d.text.contains('/');
    let ready = !slash && many.taken.is_empty();
    let modal = egui::Modal::new("rename many".into()).show(ctx, |ui| {
        ui.set_width(480.0);
        ui.heading(format!("Rename {}", if d.targets.len() == 1 { "1 Item".into() } else { format!("{} Items", d.targets.len()) }));
        ui.add_space(6.0);
        ui.horizontal(|ui| ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            changed |= ui.add(DragValue::new(&mut many.digits).range(1..=9).speed(0.05)).changed();
            ui.label(RichText::new("Digits").weak());
            ui.add_space(6.0);
            changed |= ui.add(DragValue::new(&mut many.start).range(0..=99_999_999).speed(0.1)).changed();
            ui.label(RichText::new("Start at").weak());
            ui.add_space(6.0);
            let mut field = TextEdit::singleline(&mut d.text).desired_width(f32::INFINITY).show(ui);
            if d.fresh {
                use egui::text::{CCursor, CCursorRange};
                field.response.request_focus();
                field.state.cursor.set_char_range(Some(CCursorRange::two(CCursor::new(0), CCursor::new(d.text.chars().count()))));
                field.state.store(ctx, field.response.id);
                d.fresh = false;
            }
            changed |= field.response.changed();
            done = field.response.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
        }));
        ui.add_space(8.0);
        let half = (ui.available_width() - 24.0) / 2.0;
        let row = |ui: &mut egui::Ui, old: RichText, new: RichText| {
            ui.horizontal(|ui| for text in [old, new] {
                ui.allocate_ui_with_layout(egui::vec2(half, 18.0), Layout::left_to_right(Align::Center), |ui| { ui.set_min_width(half); ui.add(Label::new(text).truncate()); });
            });
        };
        row(ui, RichText::new("Name").small().weak(), RichText::new("New Name").small().weak());
        ScrollArea::vertical().max_height(220.0).auto_shrink([false, true]).show_rows(ui, 18.0, many.plan.len(), |ui, rows| for i in rows {
            let (from, to) = &many.plan[i];
            let new = RichText::new(file_name(to));
            row(ui, RichText::new(file_name(from)).weak(), if many.taken.contains(&i) { new.color(ui.visuals().error_fg_color) } else { new });
        });
        ui.add_space(4.0);
        let problem = if slash { "A name cannot contain /".into() }
            else if !many.taken.is_empty() { let first = many.taken.iter().min().map_or(String::new(), |i| file_name(&many.plan[*i].1)); if many.taken.len() == 1 { format!("{first} already exists") } else { format!("{first} and {} more already exist", many.taken.len() - 1) } }
            else { d.error.clone() };
        if !problem.is_empty() { ui.label(RichText::new(problem).color(ui.visuals().error_fg_color)); }
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            done |= ui.add_enabled(ready, egui::Button::new("Rename")).clicked();
            cancel = ui.button("Cancel").clicked();
        });
    });
    if changed {
        d.error.clear();
        many.digits = many.digits.clamp(1, 9);
        let name = if d.text.contains('/') { String::new() } else { d.text.clone() };
        many.make(&d.targets, &name);
    }
    if cancel || modal.should_close() { app.dialog = None; app.many = None; return; }
    if !done { return; }
    if d.text.contains('/') { d.fresh = true; return; }
    many.make(&d.targets, &d.text); // the folder may have changed since
    if !many.taken.is_empty() { d.fresh = true; return; }
    match rename_all(&many.plan, true) {
        Err(e) => { d.error = format!("Nothing was renamed. {e}"); d.fresh = true; }
        Ok(pairs) => {
            app.dialog = None;
            app.many = None;
            app.have_moved(&pairs);
            app.status = if pairs.is_empty() { "Nothing to rename".into() } else { format!("Renamed {}", count(pairs.len())) };
            remember(&app.undo, Step::Names(pairs));
        }
    }
}

impl App {
    /// Shows entries under their new names and selects them. pairs: in the order in which it was done.
    pub fn have_moved(&mut self, pairs: &[(PathBuf, PathBuf)]) {
        if pairs.is_empty() { return; }
        // Something inside a folder that was renamed too is at yet another place.
        let mut now: Vec<PathBuf> = vec![];
        let folders: Vec<&(PathBuf, PathBuf)> = pairs.iter().filter(|(_, to)| to.is_dir() || to.symlink_metadata().is_err()).collect();
        for (from, to) in pairs {
            self.renamed(from, to);
            let mut path = to.clone();
            for (old, new) in &folders { if old != from && let Ok(rest) = path.strip_prefix(old) && !rest.as_os_str().is_empty() { path = new.join(rest); } }
            now.push(path);
        }
        for (old, new) in &folders { self.move_along(old, new); }
        self.reload();
        let now: HashSet<PathBuf> = now.into_iter().collect();
        let shown: Vec<PathBuf> = self.entries.iter().filter(|e| now.contains(&e.path)).map(|e| e.path.clone()).collect();
        if let Some(first) = shown.first().cloned() { self.select(&first); self.selected = shown; }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn place(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("rivet-names-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }
    fn files(dir: &Path, names: &[&str]) { for n in names { fs::write(dir.join(n), n).unwrap(); } }
    fn pairs(dir: &Path, names: &[(&str, &str)]) -> Pairs { names.iter().map(|(a, b)| (dir.join(a), dir.join(b))).collect() }
    fn back(done: &Pairs) -> Pairs { done.iter().map(|(a, b)| (b.clone(), a.clone())).collect() }
    /// Each file holds its first name: "new=old".
    fn state(dir: &Path) -> Vec<String> {
        let mut all: Vec<String> = fs::read_dir(dir).unwrap().flatten().map(|i| format!("{}={}", i.file_name().to_string_lossy(), fs::read_to_string(i.path()).unwrap_or("folder".into()))).collect();
        all.sort();
        all
    }

    #[test]
    fn names() {
        assert_eq!(numbered("Holiday", 7, 3, ".jpg"), "Holiday 007.jpg");
        assert_eq!(numbered("Holiday_", 12, 1, ""), "Holiday_12");
        assert_eq!(numbered("", 1, 2, ".jpg"), "01.jpg");
        assert_eq!(split("a.tar.gz", false), ("a".into(), ".tar.gz".into()));
        assert_eq!(split(".tar.gz", false), (".tar".into(), ".gz".into()));
        assert_eq!(split(".bashrc", false), (".bashrc".into(), "".into()));
        assert_eq!(split("v1.2", true), ("v1.2".into(), "".into()));
        assert_eq!(common(&["IMG_0001", "IMG_0002"]), "IMG");
        assert_eq!(common(&["é1", "è2"]), "é1");
    }

    #[test]
    fn shifted_and_swapped_names_and_back() {
        let dir = place("shift");
        files(&dir, &["1", "2", "3", "a", "b"]);
        let done = rename_all(&pairs(&dir, &[("1", "2"), ("2", "3"), ("3", "4"), ("a", "b"), ("b", "a")]), true).unwrap();
        assert_eq!(state(&dir), ["2=1", "3=2", "4=3", "a=b", "b=a"]);
        rename_all(&back(&done), false).unwrap();
        assert_eq!(state(&dir), ["1=1", "2=2", "3=3", "a=a", "b=b"]);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn all_or_nothing() {
        let dir = place("fail");
        files(&dir, &["1", "2", "3", "x"]);
        let all = pairs(&dir, &[("1", "2"), ("2", "1"), ("3", "x")]);
        assert_eq!(taken(&all), HashSet::from([2]));
        assert!(rename_all(&all, true).is_err());
        assert_eq!(state(&dir), ["1=1", "2=2", "3=3", "x=x"]);
        assert!(rename_all(&pairs(&dir, &[("1", "5"), ("gone", "6")]), true).is_err());
        assert_eq!(state(&dir), ["1=1", "2=2", "3=3", "x=x"]);
        // 1 stays, so 2 cannot have its name either.
        let mut some = pairs(&dir, &[("1", "x"), ("2", "1"), ("3", "4"), ("gone", "6")]);
        assert_eq!(leave_out(&mut some).len(), 3);
        assert_eq!(some, pairs(&dir, &[("3", "4")]));
        // The other name of the same file is a name that is taken.
        fs::hard_link(dir.join("1"), dir.join("link")).unwrap();
        assert!(rename_all(&pairs(&dir, &[("1", "link")]), true).is_err());
        assert_eq!(state(&dir), ["1=1", "2=2", "3=3", "link=1", "x=x"]);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_folder_and_what_is_in_it() {
        let dir = place("inside");
        fs::create_dir(dir.join("d")).unwrap();
        files(&dir, &["d/in"]);
        let done = rename_all(&pairs(&dir, &[("d", "n 1"), ("d/in", "d/n 2")]), true).unwrap();
        assert!(dir.join("n 1/n 2").is_file());
        let mut undo = back(&done);
        assert!(leave_out(&mut undo).is_empty());
        rename_all(&undo, false).unwrap();
        assert!(dir.join("d/in").is_file());
        fs::remove_dir_all(dir).unwrap();
    }

    /// Says more with TMPDIR on a FAT drive, where both are the same name.
    #[test]
    fn only_capitals_change() {
        let dir = place("capitals");
        files(&dir, &["img 1.txt", "img 2.txt"]);
        let all = pairs(&dir, &[("img 1.txt", "IMG 1.txt"), ("img 2.txt", "IMG 2.txt")]);
        assert!(taken(&all).is_empty());
        let done = rename_all(&all, true).unwrap();
        assert_eq!(state(&dir), ["IMG 1.txt=img 1.txt", "IMG 2.txt=img 2.txt"]);
        rename_all(&back(&done), false).unwrap();
        assert_eq!(state(&dir), ["img 1.txt=img 1.txt", "img 2.txt=img 2.txt"]);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn many() {
        let dir = place("many");
        let all: Pairs = (0..5000).map(|i| (dir.join(format!("{i}")), dir.join(format!("{}", i + 1)))).collect();
        for (from, _) in &all { fs::write(from, "").unwrap(); }
        let start = std::time::Instant::now();
        rename_all(&all, true).unwrap();
        assert!(!dir.join("0").exists() && dir.join("5000").exists() && start.elapsed().as_secs() < 5);
        fs::remove_dir_all(dir).unwrap();
    }
}
