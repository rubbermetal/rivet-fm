//! Undo of moves, renames, deletes and changes of permissions, the last one first, until the program closes. Nothing is overwritten:
//! what finds its old name taken comes back as "a (2).txt". Permissions of something that was changed again or replaced are left alone.
use crate::{App, jobs::{Job, Kind}, parts::{rename_many::{Pairs, leave_out, rename_all}, transfer::{Task, count, file_name, transfer}}};
use std::fs;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// One entry whose permissions were changed. The number and the drive tell whether it is still the same one.
pub struct Was { path: PathBuf, drive: u64, number: u64, folder: bool, old: u32, new: u32 }

/// One thing that went to the trash.
pub struct Gone {
    pub thing: PathBuf, // where it is now
    pub info: PathBuf,
    pub from: PathBuf,
    pub real: PathBuf, // from, without links on the way
    pub time: i64,
}

/// One thing the user did, in the order in which it was done.
pub enum Step {
    Modes(Vec<Was>), // folders after what is inside them
    Names(Pairs),
    Move(Vec<(PathBuf, PathBuf)>),
    Delete(Vec<Gone>),
}

/// The last steps, the newest at the end.
pub type Undo = Arc<Mutex<Vec<Step>>>;

const STEPS: usize = 100;
const ENTRIES: usize = 500_000; // in all steps together

/// Keeps a step for undo. An empty one is nothing to undo.
pub fn remember(undo: &Undo, step: Step) {
    let Ok(mut all) = undo.lock() else { return };
    if step.len() > 0 { all.push(step); }
    while all.len() > STEPS || all.len() > 1 && all.iter().map(Step::len).sum::<usize>() > ENTRIES { all.remove(0); }
}

impl Step {
    fn len(&self) -> usize { match self { Step::Modes(all) => all.len(), Step::Names(all) => all.len(), Step::Move(all) => all.len(), Step::Delete(all) => all.len() } }

    /// Only what is still at these places.
    pub fn keep(&mut self, places: &[PathBuf]) {
        match self {
            Step::Move(all) => all.retain(|(_, to)| places.contains(to)),
            Step::Delete(all) => all.retain(|g| places.contains(&g.thing)),
            _ => {}
        }
    }

    fn label(&self) -> String {
        let what = |first: &Path| if self.len() == 1 { short(&file_name(first)) } else { format!("{} Items", self.len()) };
        match self {
            Step::Modes(_) => "Undo Permission Change".into(),
            Step::Names(all) => format!("Undo Rename of {}", what(&all[0].1)),
            Step::Move(all) => format!("Undo Move of {}", what(&all[0].1)),
            Step::Delete(all) => format!("Undo Delete of {}", what(&all[0].from)),
        }
    }
}

/// A long name with its middle left out.
fn short(name: &str) -> String {
    let all: Vec<char> = name.chars().collect();
    if all.len() <= 24 { return name.into(); }
    all[..12].iter().chain(&['…']).chain(&all[all.len() - 10..]).collect()
}

/// Whether this very thing is still in the trash: the name can belong to another one by now.
fn still_there(gone: &Gone, trash: &[trash::TrashItem]) -> bool {
    trash.iter().any(|t| Path::new(&t.id) == gone.info && t.original_path() == gone.real && t.time_deleted == gone.time) && gone.thing.symlink_metadata().is_ok()
}

impl Was {
    /// info: how it was before.
    pub fn new(path: &Path, info: &fs::Metadata, new: u32) -> Self {
        Was { path: path.to_path_buf(), drive: info.dev(), number: info.ino(), folder: info.is_dir(), old: info.mode() & 0o7777, new }
    }

    /// Sets the mode if it is the same entry and still has the mode `now`.
    fn set(&self, now: u32, mode: u32) -> Result<(), String> {
        let text = |e: std::io::Error| format!("{}: {e}", self.path.display());
        let info = self.path.symlink_metadata().map_err(text)?;
        if info.is_symlink() || (info.dev(), info.ino()) != (self.drive, self.number) { return Err(format!("{}: replaced since", self.path.display())); }
        if info.mode() & 0o7777 != now { return Err(format!("{}: changed since", self.path.display())); }
        if now == mode { return Ok(()); }
        fs::set_permissions(&self.path, fs::Permissions::from_mode(mode)).map_err(text)
    }
}

/// Puts the old permissions back. Returns how many, and what was left alone.
fn put_back(all: &[Was]) -> (usize, Vec<String>) {
    let (mut done, mut left) = (0, vec![]);
    // Folders are opened from the outside in, and get their old permissions from the inside out: the way in stays open.
    let mut open = vec![true; all.len()];
    for (i, was) in all.iter().enumerate().rev().filter(|(_, w)| w.folder) {
        if let Err(why) = was.set(was.new, was.old | was.new) { open[i] = false; left.push(why); }
    }
    for (i, was) in all.iter().enumerate().filter(|(i, _)| open[*i]) {
        let now = if all[i].folder { was.old | was.new } else { was.new };
        match was.set(now, was.old) { Ok(()) => done += 1, Err(why) => left.push(why) }
    }
    (done, left)
}

impl App {
    /// Whether there is something to undo and nothing is being changed right now.
    pub fn can_undo(&self) -> bool { self.side_jobs.is_empty() && !self.jobs.iter().any(Job::moves) && self.undo.lock().is_ok_and(|u| !u.is_empty()) }

    /// For the menu: "Undo Rename of a.txt".
    pub fn undo_label(&self) -> String { self.undo.lock().ok().and_then(|u| u.last().map(Step::label)).unwrap_or("Undo".into()) }

    pub fn undo(&mut self) {
        if !self.can_undo() { return; }
        let Some(step) = self.undo.lock().ok().and_then(|mut u| u.pop()) else { return };
        let step = match step { Step::Names(all) => return self.names_back(all), other => other };
        // The last one first: a folder has to be back before what was taken out of it earlier.
        let (kind, tasks) = match &step {
            Step::Move(all) => (Kind::Back, all.iter().rev().map(|(from, to)| Task { source: to.clone(), to: from.clone(), back: true, info: None }).collect::<Vec<_>>()),
            Step::Delete(all) => (Kind::Restore, all.iter().rev().map(|g| Task { source: g.thing.clone(), to: g.from.clone(), back: true, info: Some(g.info.clone()) }).collect()),
            Step::Modes(_) | Step::Names(_) => (Kind::Back, vec![]),
        };
        if let Step::Modes(all) = step {
            return self.side_job("Putting the permissions back", move || {
                let (done, left) = put_back(&all);
                let mut text = format!("Put back the permissions of {}", count(done));
                if let Some(first) = left.first() { text += &format!("; {} left alone: {first}", count(left.len())); }
                text
            });
        }
        let what = if let [one] = &tasks[..] { file_name(&one.to) } else { count(tasks.len()) };
        let dir = tasks[0].to.parent().unwrap_or(Path::new("/")).to_path_buf();
        let mut gone = vec![];
        if let Step::Delete(all) = &step {
            let trash = trash::os_limited::list().unwrap_or_default();
            gone = all.iter().filter(|g| !still_there(g, &trash)).map(|g| g.thing.clone()).collect();
        }
        self.jobs.push(Job::start(what, &dir, kind, Some(step), move |progress| {
            let (missing, tasks): (Vec<Task>, Vec<Task>) = tasks.into_iter().partition(|t| gone.contains(&t.source));
            let mut out = transfer(tasks, true, progress);
            out.failed.extend(missing.iter().map(|t| format!("{}: it is no longer in the trash", file_name(&t.to))));
            out
        }));
    }

    fn names_back(&mut self, step: Pairs) {
        let mut pairs: Pairs = step.into_iter().map(|(from, to)| (to, from)).collect();
        let mut left = leave_out(&mut pairs);
        let done = rename_all(&pairs, false).unwrap_or_else(|e| { left.insert(0, e); vec![] });
        self.reload();
        self.have_moved(&done);
        self.status = match &done[..] {
            [] => "Nothing was renamed back".into(),
            [(new, old)] => format!("Renamed {} back to {}", file_name(new), file_name(old)),
            all => format!("Renamed {} back", count(all.len())),
        };
        if let Some(first) = left.first() { self.status += &if left.len() == 1 { format!("; {first}") } else { format!("; {} left alone: {first}", count(left.len())) }; }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::jobs::Progress;

    fn place(root: &str, name: &str) -> PathBuf {
        let dir = Path::new(root).join(format!("rivet-test-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn task(source: &Path, to: &Path) -> Task { Task { source: source.into(), to: to.into(), back: true, info: None } }

    /// x was taken out of the folder a, then a itself was moved; here and to another drive.
    #[test]
    fn a_folder_is_back_before_what_was_in_it() {
        for other in ["/tmp", "/dev/shm"] {
            let (home, away) = (place("/tmp", "home"), place(other, "away"));
            fs::write(away.join("x"), "x").unwrap();
            fs::create_dir(away.join("a")).unwrap();
            fs::write(away.join("a/y"), "y").unwrap();
            let out = transfer(vec![task(&away.join("a"), &home.join("a")), task(&away.join("x"), &home.join("a/x"))], true, &Progress::default());
            assert!(out.failed.is_empty() && out.numbered == 0, "{:?}", out.failed);
            assert_eq!(fs::read_to_string(home.join("a/x")).unwrap() + &fs::read_to_string(home.join("a/y")).unwrap(), "xy");
            assert_eq!(fs::read_dir(&away).unwrap().count(), 0);
            for d in [home, away] { fs::remove_dir_all(d).unwrap(); }
        }
    }

    #[test]
    fn a_folder_that_is_gone_is_made_again_and_nothing_is_overwritten() {
        for other in ["/tmp", "/dev/shm"] {
            let (home, away) = (place("/tmp", "gone"), place(other, "gone-away"));
            fs::write(away.join("x"), "old").unwrap();
            fs::write(away.join("z.txt"), "old").unwrap();
            fs::write(home.join("z.txt"), "new").unwrap();
            let out = transfer(vec![task(&away.join("x"), &home.join("b/c/x")), task(&away.join("z.txt"), &home.join("z.txt"))], true, &Progress::default());
            assert_eq!((out.failed.len(), out.numbered, out.moved.len()), (0, 1, 2));
            assert!(home.join("b/c/x").is_file());
            assert_eq!(fs::read_to_string(home.join("z.txt")).unwrap() + &fs::read_to_string(home.join("z (2).txt")).unwrap(), "newold");
            for d in [home, away] { fs::remove_dir_all(d).unwrap(); }
        }
    }

    #[test]
    fn what_a_stopped_undo_left_can_be_undone_again() {
        let (home, away) = (place("/tmp", "stop"), place("/dev/shm", "stop-away"));
        for n in ["1", "2"] { fs::write(away.join(n), n).unwrap(); }
        let progress = Progress::default();
        progress.stop();
        let out = transfer(["1", "2"].iter().map(|n| task(&away.join(n), &home.join(n))).collect(), true, &progress);
        assert!(out.stopped && out.moved.is_empty() && out.failed.is_empty());
        let mut step = Step::Move(["1", "2", "3"].iter().map(|n| (home.join(n), away.join(n))).collect());
        step.keep(&out.rest);
        assert_eq!(step.len(), 2);
        assert!(away.join("1").is_file() && away.join("2").is_file() && fs::read_dir(&home).unwrap().count() == 0);
        for d in [home, away] { fs::remove_dir_all(d).unwrap(); }
    }
}
