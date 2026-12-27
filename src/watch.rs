//! Looks after the folders that are shown: when something in them changes, from this program or another one, the list follows.
//! The selected file is looked after too: writing in a file does not change its folder.
use eframe::egui::Context;
use std::os::unix::fs::MetadataExt;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, atomic::{AtomicBool, Ordering::Relaxed}};
use std::time::{Duration, SystemTime};

#[derive(Default)]
pub struct Watch {
    folders: Mutex<Vec<(PathBuf, Option<SystemTime>)>>, // and when each was last changed
    changed: AtomicBool,
    tree: Mutex<Vec<(PathBuf, Option<SystemTime>)>>, // the ones that are open in the folder tree
    tree_changed: AtomicBool,
    file: Mutex<Option<(PathBuf, Stamp)>>, // the selected one
    file_changed: AtomicBool,
}

/// When the contents, the permissions or the owner were last changed.
type Stamp = Option<(i64, i64)>;

fn stamp(file: &PathBuf) -> Stamp { file.symlink_metadata().ok().map(|m| (m.ctime(), m.ctime_nsec())) }

fn time(dir: &PathBuf) -> Option<SystemTime> { dir.metadata().ok()?.modified().ok() }

impl Watch {
    pub fn start(self: &Arc<Self>, ctx: &Context) {
        let (watch, ctx) = (self.clone(), ctx.clone());
        std::thread::spawn(move || loop {
            std::thread::sleep(Duration::from_millis(700));
            let folders = watch.folders.lock().map(|f| f.clone()).unwrap_or_default();
            if folders.iter().any(|(dir, old)| time(dir) != *old) && !watch.changed.swap(true, Relaxed) { ctx.request_repaint(); }
            let tree = watch.tree.lock().map(|f| f.clone()).unwrap_or_default();
            if tree.iter().any(|(dir, old)| time(dir) != *old) && !watch.tree_changed.swap(true, Relaxed) { ctx.request_repaint(); }
            let file = watch.file.lock().map(|f| f.clone()).unwrap_or_default();
            if file.is_some_and(|(path, old)| stamp(&path) != old) && !watch.file_changed.swap(true, Relaxed) { ctx.request_repaint(); }
        });
    }

    /// Call it before the folders are read: a change during the reading then counts.
    pub fn set(&self, dirs: Vec<PathBuf>) {
        if let Ok(mut folders) = self.folders.lock() { *folders = dirs.into_iter().map(|d| { let t = time(&d); (d, t) }).collect(); }
        self.changed.store(false, Relaxed);
    }

    pub fn set_tree(&self, dirs: Vec<PathBuf>) {
        if let Ok(mut tree) = self.tree.lock() { *tree = dirs.into_iter().map(|d| { let t = time(&d); (d, t) }).collect(); }
        self.tree_changed.store(false, Relaxed);
    }

    pub fn tree_changed(&self) -> bool { self.tree_changed.load(Relaxed) }

    /// Call it before the file is read.
    pub fn set_file(&self, path: Option<PathBuf>) {
        if let Ok(mut file) = self.file.lock() { *file = path.map(|p| { let s = stamp(&p); (p, s) }); }
        self.file_changed.store(false, Relaxed);
    }

    pub fn file_changed(&self) -> bool { self.file_changed.load(Relaxed) }

    pub fn changed(&self) -> bool { self.changed.load(Relaxed) }
}
