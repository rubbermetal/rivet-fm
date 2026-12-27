//! The trash as a folder of its own: what was deleted, from where and when; restoring it and deleting it for good.
//! The rules are those of freedesktop.org: Trash/files/NAME is the thing, Trash/info/NAME.trashinfo tells where it came from.
use crate::{App, Entry, list, parts::{Part, transfer::{self, count}}, programs, undo::Gone};
use eframe::egui::{self, Align, Context, Layout};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::sync::mpsc;
use std::time::Duration;

/// The open "folder" when the trash is shown. Real ones start with a slash.
pub const TRASH: &str = "Trash";

/// Where most deleted things are; other drives have their own trash folders.
pub fn home_files() -> PathBuf { programs::data_home().join("Trash/files") }

pub fn read() -> Result<Vec<Entry>, String> {
    let items = trash::os_limited::list().map_err(|e| e.to_string())?;
    Ok(items.into_iter().filter_map(|item| {
        let mut entry = list::entry(&thing(Path::new(&item.id))?)?;
        entry.name = item.name.to_string_lossy().into_owned();
        entry.modified = chrono::DateTime::from_timestamp(item.time_deleted, 0).filter(|_| item.time_deleted > 0).map(|t| t.with_timezone(&chrono::Local).format("%Y-%m-%d %H:%M").to_string()).unwrap_or_default();
        entry.from = Some(item.original_parent);
        Some(entry)
    }).collect())
}

/// The records of everything in the trash, to tell afterwards which are new.
pub fn records() -> HashSet<PathBuf> {
    trash::os_limited::trash_folders().unwrap_or_default().iter().filter_map(|t| fs::read_dir(t.join("info")).ok()).flatten().flatten().map(|i| i.path()).collect()
}

/// Each target with its path without links on the way. To be asked while they are there: one can be inside another.
pub fn real(targets: &[PathBuf]) -> Vec<(PathBuf, PathBuf)> {
    targets.iter().filter_map(|t| Some((t.clone(), t.parent()?.canonicalize().ok()?.join(t.file_name()?)))).collect()
}

/// Which of the targets went to the trash since `before`, in their order.
pub fn arrived(targets: Vec<(PathBuf, PathBuf)>, before: &HashSet<PathBuf>) -> Vec<Gone> {
    let mut new: HashMap<PathBuf, trash::TrashItem> = trash::os_limited::list().unwrap_or_default().into_iter().filter(|t| !before.contains(Path::new(&t.id))).map(|t| (t.original_path(), t)).collect();
    targets.into_iter().filter_map(|(from, real)| {
        let item = new.remove(&real)?;
        let info = PathBuf::from(&item.id);
        Some(Gone { thing: thing(&info)?, info, from, real, time: item.time_deleted })
    }).collect()
}

/// .../Trash/info/a.txt.trashinfo -> .../Trash/files/a.txt
fn thing(info: &Path) -> Option<PathBuf> {
    let folder = info.parent().filter(|p| p.ends_with("info"))?;
    let name = info.file_name()?.to_str().map(|n| n.strip_suffix(".trashinfo").map(PathBuf::from)).unwrap_or_else(|| info.file_stem().map(PathBuf::from))?;
    plain(&name).then(|| folder.with_file_name("files").join(name))
}

/// .../Trash/files/a.txt -> .../Trash/info/a.txt.trashinfo. None for anything that is not directly in a trash folder.
fn info(thing: &Path) -> Option<PathBuf> {
    let folder = thing.parent().filter(|p| p.ends_with("files"))?;
    let name = thing.file_name()?;
    let mut file = name.to_os_string();
    file.push(".trashinfo");
    let info = folder.with_file_name("info").join(file);
    (plain(Path::new(name)) && info.is_file()).then_some(info)
}

/// One name, not "..", which would lead out of the trash.
fn plain(name: &Path) -> bool { matches!(name.components().collect::<Vec<_>>()[..], [Component::Normal(_)]) }

fn restore(thing: &Path, dir: &Path, name: &str) -> Result<PathBuf, String> {
    let info = info(thing).ok_or("it is no longer in the trash")?;
    fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let to = transfer::move_as(thing, dir, name).map_err(|e| e.to_string())?;
    let _ = fs::remove_file(info);
    Ok(to)
}

fn purge(thing: &Path) -> Result<(), String> {
    let info = info(thing).ok_or("it is no longer in the trash")?;
    let kind = thing.symlink_metadata().map_err(|e| e.to_string())?;
    // A link goes, never what it leads to.
    if kind.is_dir() { fs::remove_dir_all(thing) } else { fs::remove_file(thing) }.map_err(|e| e.to_string())?;
    fs::remove_file(info).map_err(|e| e.to_string())
}

impl App {
    pub fn in_trash(&self) -> bool { self.dir == Path::new(TRASH) }

    /// Runs on a thread of its own; follow_side_jobs() shows what came out.
    pub fn side_job(&mut self, doing: &str, work: impl FnOnce() -> String + Send + 'static) {
        let (out, news) = mpsc::channel();
        std::thread::spawn(move || { let _ = out.send(work()); });
        self.status = doing.into();
        self.side_jobs.push(news);
    }

    /// Puts the selected things back where they were; when the name is taken there, as "a (2).txt".
    pub fn restore_selected(&mut self) {
        let things: Vec<(PathBuf, PathBuf, String)> = self.all.iter().filter(|e| self.selected.contains(&e.path)).filter_map(|e| Some((e.path.clone(), e.from.clone()?, e.name.clone()))).collect();
        if things.is_empty() { return; }
        self.side_job("Restoring", move || {
            let (mut done, mut failed) = (vec![], vec![]);
            for (thing, dir, name) in &things {
                match restore(thing, dir, name) { Ok(to) => done.push(to), Err(e) => failed.push(format!("{name}: {e}")) }
            }
            let what = match &done[..] { [one] => one.display().to_string(), _ => count(done.len()) };
            format!("Restored {what}{}", problems(&failed))
        });
    }

    pub fn purge(&mut self, things: Vec<PathBuf>) {
        self.side_job("Deleting", move || {
            let failed: Vec<String> = things.iter().filter_map(|t| purge(t).err().map(|e| format!("{}: {e}", t.file_name().unwrap_or_default().to_string_lossy()))).collect();
            format!("Deleted {} for good{}", count(things.len() - failed.len()), problems(&failed))
        });
    }

    pub fn follow_side_jobs(&mut self, ctx: &Context) {
        let mut ended = vec![];
        self.side_jobs.retain(|news| match news.try_recv() {
            Err(mpsc::TryRecvError::Empty) => true,
            result => { ended.push(result.unwrap_or_else(|_| "It broke off".into())); false }
        });
        for text in ended { self.reload(); self.status = text; }
        if !self.side_jobs.is_empty() { ctx.request_repaint_after(Duration::from_millis(80)); }
    }

    pub fn trash_bar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            for part in [Part::Restore, Part::Purge] { if ui.add_enabled(part.ready(self), egui::Button::new(part.label())).clicked() { part.open(self); } }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.add_enabled(Part::EmptyTrash.ready(self), egui::Button::new(Part::EmptyTrash.label())).clicked() { Part::EmptyTrash.open(self); }
            });
        });
    }
}

fn problems(failed: &[String]) -> String {
    failed.first().map_or(String::new(), |first| format!("; {} failed: {first}", count(failed.len())))
}
