//! Copy, Cut and Paste, from the menus or with Ctrl+C, Ctrl+X and Ctrl+V, and what is dropped. Nothing is overwritten: a second a.txt
//! becomes "a (2).txt". The work is done on a thread of its own; jobs.rs shows how far it is. An entry arrives as a whole or not at all:
//! when it is stopped, what was made of it is taken away again, and a moved entry leaves its old place only when all of it has arrived.
use crate::{App, jobs::{Job, Outcome, Progress}};
use std::fs::{self, File, FileTimes};
use std::io::{self, ErrorKind, Read};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering::Relaxed;

/// Remembers the selected entries. cut: paste will move them.
pub fn copy(app: &mut App, cut: bool) {
    app.clipboard = app.selected.clone();
    app.clipboard_cut = cut;
    app.status = format!("{} {}", count(app.clipboard.len()), if cut { "cut" } else { "copied" });
}

/// Puts what copy() remembered into the folder that is open.
pub fn paste(app: &mut App) {
    let (sources, cut, dir) = (app.clipboard.clone(), app.clipboard_cut, app.dir.clone());
    if cut { app.clipboard.clear(); } // a copy can be pasted again, a move only once
    if !sources.is_empty() { bring(app, &sources, &dir, cut); }
}

/// Starts to copy entries into a folder, or to move them, under names nothing has yet.
pub fn bring(app: &mut App, sources: &[PathBuf], dir: &Path, cut: bool) {
    // Moving an entry into the folder it is already in would only make a second copy of it.
    let sources: Vec<PathBuf> = sources.iter().filter(|s| !cut || s.parent() != Some(dir)).cloned().collect();
    if sources.is_empty() { return; }
    let to = dir.to_path_buf();
    app.jobs.push(Job::start(count(sources.len()), dir, cut, move |progress| transfer(&sources, &to, cut, progress)));
}

fn transfer(sources: &[PathBuf], dir: &Path, cut: bool, progress: &Progress) -> Outcome {
    let mut out = Outcome::default();
    let mut left = vec![];
    for source in sources {
        if source.symlink_metadata().is_err() { out.failed.push(format!("{}: it is gone", file_name(source))); }
        else if source.is_dir() && dir.starts_with(source) { out.failed.push(format!("{}: a folder cannot go into itself", file_name(source))); }
        else {
            // On the same drive a move is one step, whatever the size.
            let to = free_name(dir, &file_name(source));
            if cut && fs::rename(source, &to).is_ok() { out.arrived.push(to); } else { left.push(source); }
        }
    }
    for source in &left { measure(source, progress); }
    progress.measured.store(true, Relaxed);
    for source in left {
        let mut work = Work { progress, made: vec![], failed: vec![] };
        let to = loop {
            let to = free_name(dir, &file_name(source));
            match work.put(source, &to) {
                // Another job took the name in the meantime.
                Err(e) if e.kind() == ErrorKind::AlreadyExists && work.made.is_empty() => continue,
                Err(e) => { work.undo(); if !progress.stopped() { out.failed.push(format!("{}: {e}", file_name(source))); } break None; }
                Ok(()) => break Some(to),
            }
        };
        if let Some(to) = to {
            // When something inside could not be read, the rest has arrived, but nothing leaves the old place.
            if cut { if work.failed.is_empty() { work.leave(); } else { out.kept = true; } }
            out.failed.append(&mut work.failed);
            out.arrived.push(to);
        }
        if progress.stopped() { break; }
    }
    out.stopped = progress.stopped();
    out
}

/// Moves one entry into `dir` under a name of its own, or that name with a number when it is taken.
pub fn move_as(source: &Path, dir: &Path, name: &str) -> io::Result<PathBuf> {
    let to = free_name(dir, name);
    if fs::rename(source, &to).is_ok() { return Ok(to); }
    let progress = Progress::default();
    let mut work = Work { progress: &progress, made: vec![], failed: vec![] };
    let result = work.put(source, &to).and_then(|()| work.failed.first().map_or(Ok(()), |f| Err(io::Error::other(f.clone()))));
    if let Err(e) = result { work.undo(); return Err(e); }
    work.leave();
    Ok(to)
}

/// Adds the size of an entry, with everything inside, to what there is to do.
fn measure(path: &Path, progress: &Progress) {
    if progress.stopped() { return; }
    let Ok(info) = path.symlink_metadata() else { return };
    if info.is_dir() { for item in fs::read_dir(path).into_iter().flatten().flatten() { measure(&item.path(), progress); } }
    else if info.is_file() { progress.total.fetch_add(info.len(), Relaxed); }
}

/// One entry on its way.
struct Work<'a> {
    progress: &'a Progress,
    made: Vec<(PathBuf, PathBuf, bool)>, // from, to, and whether it is a folder; a folder comes before what is in it
    failed: Vec<String>,
}

impl Work<'_> {
    /// Copies `source` to `to`. A folder brings everything inside; a link stays a link. An error here ends the entry: stopped, or no more room.
    fn put(&mut self, source: &Path, to: &Path) -> io::Result<()> {
        if self.progress.stopped() { return Err(io::Error::other("stopped")); }
        let info = source.symlink_metadata()?;
        if info.is_symlink() {
            std::os::unix::fs::symlink(fs::read_link(source)?, to)?;
            self.made.push((source.into(), to.into(), false));
        } else if info.is_dir() {
            let items = fs::read_dir(source)?;
            fs::create_dir(to)?;
            self.made.push((source.into(), to.into(), true));
            for item in items {
                let from = item?.path();
                if let Err(e) = self.put(&from, &to.join(from.file_name().unwrap_or_default())) {
                    if self.progress.stopped() || matches!(e.kind(), ErrorKind::StorageFull | ErrorKind::QuotaExceeded | ErrorKind::ReadOnlyFilesystem) { return Err(e); }
                    self.failed.push(format!("{}: {e}", from.display()));
                }
            }
            let _ = fs::set_permissions(to, info.permissions());
            let _ = File::open(to).and_then(|f| f.set_times(times(&info)));
        } else if info.is_file() {
            if let Ok(mut name) = self.progress.name.lock() { *name = file_name(source); }
            let from = File::open(source)?;
            let into = File::create_new(to)?;
            self.made.push((source.into(), to.into(), false));
            if let Err(e) = self.fill(&from, &into) {
                self.made.pop();
                let _ = fs::remove_file(to);
                return Err(e);
            }
            let _ = into.set_permissions(info.permissions());
            let _ = into.set_times(times(&info));
        } else { return Err(io::Error::other("not a file or a folder")); }
        Ok(())
    }

    fn fill(&self, mut from: &File, mut into: &File) -> io::Result<()> {
        loop {
            if self.progress.stopped() { return Err(io::Error::other("stopped")); }
            let n = io::copy(&mut Read::take(&mut from, 4 << 20), &mut into)?;
            if n == 0 { return Ok(()); }
            self.progress.done.fetch_add(n, Relaxed);
        }
    }

    /// Takes away what was made, and nothing that somebody else put there meanwhile.
    fn undo(&mut self) { for (_, to, folder) in self.made.drain(..).rev() { remove(&to, folder); } }

    /// The end of a move: takes away what was copied, and nothing that came to the old place meanwhile.
    fn leave(&self) { for (from, _, folder) in self.made.iter().rev() { remove(from, *folder); } }
}

/// A folder only when it is empty.
fn remove(path: &Path, folder: bool) { let _ = if folder { fs::remove_dir(path) } else { fs::remove_file(path) }; }

fn times(info: &fs::Metadata) -> FileTimes {
    let mut times = FileTimes::new();
    if let Ok(t) = info.modified() { times = times.set_modified(t); }
    if let Ok(t) = info.accessed() { times = times.set_accessed(t); }
    times
}

/// A name in `dir` that nothing has yet: when a.txt is taken, a (2).txt, then a (3).txt.
pub fn free_name(dir: &Path, name: &str) -> PathBuf {
    let (stem, end) = split(name);
    let mut n = 1;
    loop {
        let path = dir.join(if n == 1 { name.to_string() } else { format!("{stem} ({n}){end}") });
        if path.symlink_metadata().is_err() { return path; }
        n += 1;
    }
}

/// "notes.txt" -> ("notes", ".txt"). A name that is only an extension, such as ".bashrc", is numbered as a whole.
fn split(name: &str) -> (&str, &str) {
    match name.rfind('.') {
        Some(i) if i > 0 => (&name[..i], &name[i..]),
        _ => (name, ""),
    }
}

/// The name of an entry, or its whole path when it has none.
fn file_name(path: &Path) -> String {
    path.file_name().map_or_else(|| path.display().to_string(), |n| n.to_string_lossy().into_owned())
}

/// "1 item" or "3 items".
pub fn count(n: usize) -> String { format!("{n} {}", if n == 1 { "item" } else { "items" }) }
