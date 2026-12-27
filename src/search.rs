//! Search: looks for names, or for words inside the files (contents.rs), in the open folder and everything inside it, on a thread of its own. The list shows what it finds.
use crate::{App, Entry, contents, list};
use eframe::egui::{self, Align, Context, Key, Layout, RichText, Ui, vec2};
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, atomic::{AtomicBool, AtomicUsize, Ordering}, mpsc};
use std::time::{Duration, Instant};

const MOST: usize = 5000;
const READERS: usize = 4; // files that are read at the same time

pub struct Search {
    pub text: String,
    pub found: Vec<Entry>,
    inside: bool, // looks inside the files instead of at the names
    fresh: bool,  // the field still has to get the focus
    hidden: bool, // what show_hidden was when it started
    full: bool,   // stopped at MOST
    again: bool,  // has to start again, as `inside` changed
    news: Option<mpsc::Receiver<Entry>>, // None: nothing is running
    stop: Arc<AtomicBool>,
}

impl Drop for Search {
    fn drop(&mut self) { self.stop.store(true, Ordering::Relaxed); }
}

/// Whether every word is somewhere in the name, whatever the capitals. `words` are lower case.
fn matches(name: &str, words: &[String]) -> bool {
    let name = name.to_lowercase();
    words.iter().all(|w| name.contains(w))
}

/// Hands over everything it comes by, the nearest folders first, until `each` returns false. Links to folders are not followed.
fn walk(dir: PathBuf, hidden: bool, mut each: impl FnMut(&Path, &str) -> bool) {
    let mut folders = VecDeque::from([dir]);
    while let Some(folder) = folders.pop_front() {
        let Ok(items) = std::fs::read_dir(&folder) else { continue };
        for item in items.flatten() {
            let (path, name) = (item.path(), item.file_name().to_string_lossy().into_owned());
            if !hidden && name.starts_with('.') { continue; }
            if !each(&path, &name) { return; }
            // The kernel's own folders hold no files of the user, and change all the time.
            let kernel = ["/proc", "/sys", "/dev", "/run"].iter().any(|p| path == Path::new(p));
            if item.file_type().is_ok_and(|t| t.is_dir()) && !kernel { folders.push_back(path); }
        }
    }
}

/// Sends the entries whose names have all the words.
fn look_at_names(dir: PathBuf, words: &[String], hidden: bool, stop: &AtomicBool, out: &mpsc::Sender<Entry>, ctx: &Context) {
    let (mut left, mut shown) = (MOST, Instant::now());
    walk(dir, hidden, |path, name| {
        if stop.load(Ordering::Relaxed) { return false; }
        if matches(name, words) && let Some(entry) = list::entry(path) {
            if left == 0 || out.send(entry).is_err() { return false; }
            left -= 1;
        }
        if shown.elapsed() > Duration::from_millis(100) { ctx.request_repaint(); shown = Instant::now(); }
        true
    });
}

/// Sends the files that have all the words in them.
fn look_inside(dir: PathBuf, words: &[String], hidden: bool, stop: &AtomicBool, out: &mpsc::Sender<Entry>, ctx: &Context) {
    // The next letter may be on its way.
    std::thread::sleep(Duration::from_millis(250));
    let (queue, files) = mpsc::sync_channel::<PathBuf>(1000);
    let (files, count) = (Mutex::new(files), AtomicUsize::new(0));
    let stopped = || stop.load(Ordering::Relaxed) || count.load(Ordering::Relaxed) >= MOST;
    std::thread::scope(|threads| {
        for _ in 0..READERS {
            threads.spawn(|| loop {
                let next = files.lock().map(|f| f.recv());
                let Ok(Ok(path)) = next else { return };
                // The rest is still taken in: the walk must not wait for room.
                if stopped() { continue; }
                let Some(hit) = contents::find(&path, words, &stopped) else { continue };
                let Some(entry) = list::entry(&path) else { continue };
                if count.fetch_add(1, Ordering::Relaxed) < MOST { let _ = out.send(Entry { hit: Some(hit), ..entry }); ctx.request_repaint_after(Duration::from_millis(100)); }
            });
        }
        walk(dir, hidden, |path, _| !stopped() && queue.send(path.into()).is_ok());
        drop(queue);
    });
}

impl App {
    pub fn open_search(&mut self, inside: bool) {
        if self.in_trash() { return; }
        match &mut self.search {
            Some(s) => { s.again = s.inside != inside; (s.inside, s.fresh) = (inside, true); }
            None => self.search = Some(Search { text: String::new(), found: vec![], inside, again: false, fresh: true, hidden: self.show_hidden, full: false, news: None, stop: Default::default() }),
        }
    }

    pub fn close_search(&mut self) {
        // The selected entry stays selected when it is in the open folder.
        if self.search.take().is_some() { self.reload(); self.selected.retain(|p| p.parent() == Some(&self.dir)); self.scroll = true; }
    }

    /// Starts looking for the text in the field; what ran before stops.
    fn start_search(&mut self, ctx: &Context) {
        let Some(s) = &mut self.search else { return };
        s.stop.store(true, Ordering::Relaxed);
        s.stop = Default::default();
        s.found.clear();
        (s.news, s.full, s.again, s.hidden) = (None, false, false, self.show_hidden);
        let words: Vec<String> = if s.inside { contents::words(&s.text) } else { s.text.to_lowercase().split_whitespace().map(String::from).collect() };
        if !words.is_empty() {
            let (out, news) = mpsc::channel();
            s.news = Some(news);
            let (dir, inside, hidden, stop, ctx) = (self.dir.clone(), s.inside, s.hidden, s.stop.clone(), ctx.clone());
            std::thread::spawn(move || {
                if inside { look_inside(dir, &words, hidden, &stop, &out, &ctx); } else { look_at_names(dir, &words, hidden, &stop, &out, &ctx); }
                drop(out);
                ctx.request_repaint();
            });
        }
        self.selected.clear();
        self.cursor = None;
        self.arrange();
    }

    /// Takes in what was found since the last frame.
    pub fn take_found(&mut self, ctx: &Context) {
        if self.search.as_ref().is_some_and(|s| s.again || s.hidden != self.show_hidden) { self.start_search(ctx); }
        let Some(s) = &mut self.search else { return };
        let Some(news) = &s.news else { return };
        let before = s.found.len();
        let ended = loop {
            match news.try_recv() {
                Ok(entry) => s.found.push(entry),
                Err(e) => break e == mpsc::TryRecvError::Disconnected,
            }
        };
        if ended { s.news = None; s.full = s.found.len() == MOST; }
        if s.found.len() > before { self.arrange(); }
    }

    pub fn search_bar(&mut self, ui: &mut Ui) {
        let folder = self.dir.file_name().map_or("/".into(), |n| n.to_string_lossy().into_owned());
        let Some(s) = &mut self.search else { return };
        let (mut changed, mut close, mut down) = (false, false, false);
        ui.horizontal(|ui| {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                close = ui.button("Close").clicked();
                if s.news.is_some() { ui.add(egui::Spinner::new().size(16.0)); }
                if !s.text.trim().is_empty() {
                    ui.label(RichText::new(format!("{}{} found", if s.full { "First " } else { "" }, s.found.len())).weak());
                }
                ui.add_space(4.0);
                for (inside, name, about) in [(true, "Contents", "Words inside text files and documents"), (false, "Names", "Names of files and folders")] {
                    if ui.selectable_label(s.inside == inside, name).on_hover_text(about).clicked() && s.inside != inside { (s.inside, s.again, s.fresh) = (inside, true, true); }
                }
                ui.add_space(4.0);
                let field = ui.add(egui::TextEdit::singleline(&mut s.text).id(egui::Id::new("search field")).hint_text(if s.inside { format!("Search inside the files in {folder} and its folders") } else { format!("Search in {folder} and its folders") }).desired_width(f32::INFINITY).margin(vec2(8.0, 6.0)));
                if s.fresh { field.request_focus(); s.fresh = false; }
                changed = field.changed();
                down = (field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter))) || (field.has_focus() && ui.input(|i| i.key_pressed(Key::ArrowDown)));
                close |= field.lost_focus() && ui.input(|i| i.key_pressed(Key::Escape));
                if down { field.surrender_focus(); }
            });
        });
        if changed || self.search.as_ref().is_some_and(|s| s.again) { self.start_search(ui.ctx()); }
        if down && !self.entries.is_empty() { self.mark(0, Default::default()); self.scroll = true; }
        if close { self.close_search(); }
    }

    /// The folder of a found entry, seen from the open one: "Docs/deep"; or where something in the trash was. Nothing when there is no search.
    pub fn found_in(&self, e: &Entry) -> Option<String> {
        if let Some(from) = &e.from { return Some(from.display().to_string()); }
        self.search.as_ref()?;
        Some(e.path.parent()?.strip_prefix(&self.dir).ok()?.display().to_string())
    }

    /// An entry has a new name: the search goes on showing it, and what is in it.
    pub fn renamed(&mut self, old: &Path, new: &Path) {
        if let Some(s) = &mut self.search { for e in &mut s.found { if e.path == old { e.path = new.to_path_buf(); } else if let Ok(rest) = e.path.strip_prefix(old) { e.path = new.join(rest); } } }
    }
}
