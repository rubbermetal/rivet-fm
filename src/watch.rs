//! Looks after the folders that are shown: when something in them changes, from this program or another one, the list follows.
use eframe::egui::Context;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, atomic::{AtomicBool, Ordering::Relaxed}};
use std::time::{Duration, SystemTime};

#[derive(Default)]
pub struct Watch {
    folders: Mutex<Vec<(PathBuf, Option<SystemTime>)>>, // and when each was last changed
    changed: AtomicBool,
}

fn time(dir: &PathBuf) -> Option<SystemTime> { dir.metadata().ok()?.modified().ok() }

impl Watch {
    pub fn start(self: &Arc<Self>, ctx: &Context) {
        let (watch, ctx) = (self.clone(), ctx.clone());
        std::thread::spawn(move || loop {
            std::thread::sleep(Duration::from_millis(700));
            let folders = watch.folders.lock().map(|f| f.clone()).unwrap_or_default();
            if folders.iter().any(|(dir, old)| time(dir) != *old) && !watch.changed.swap(true, Relaxed) { ctx.request_repaint(); }
        });
    }

    /// Call it before the folders are read: a change during the reading then counts.
    pub fn set(&self, dirs: Vec<PathBuf>) {
        if let Ok(mut folders) = self.folders.lock() { *folders = dirs.into_iter().map(|d| { let t = time(&d); (d, t) }).collect(); }
        self.changed.store(false, Relaxed);
    }

    pub fn changed(&self) -> bool { self.changed.load(Relaxed) }
}
