//! Undo of the last change of permissions. Nothing is touched that was changed again or replaced since.
use crate::{App, parts::transfer::count};
use std::fs;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// One entry whose permissions were changed. The number and the drive tell whether it is still the same one.
pub struct Was { path: PathBuf, drive: u64, number: u64, folder: bool, old: u32, new: u32 }

/// The last change, folders after what is inside them.
pub type Undo = Arc<Mutex<Vec<Was>>>;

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
    pub fn can_undo(&self) -> bool { self.side_jobs.is_empty() && self.undo.lock().is_ok_and(|u| !u.is_empty()) }

    pub fn undo(&mut self) {
        if !self.can_undo() { return; }
        let all = self.undo.lock().map(|mut u| std::mem::take(&mut *u)).unwrap_or_default();
        self.side_job("Putting the permissions back", move || {
            let (done, left) = put_back(&all);
            let mut text = format!("Put back the permissions of {}", count(done));
            if let Some(first) = left.first() { text += &format!("; {} left alone: {first}", count(left.len())); }
            text
        });
    }
}
