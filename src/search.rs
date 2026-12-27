//! Search: looks for names in the open folder and everything inside it, on a thread of its own. The list shows what it finds.
use crate::{App, Entry, list};
use eframe::egui::{self, Align, Context, Key, Layout, RichText, Ui, vec2};
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::{Arc, atomic::{AtomicBool, Ordering}, mpsc};
use std::time::{Duration, Instant};

const MOST: usize = 5000;

pub struct Search {
    pub text: String,
    pub found: Vec<Entry>,
    fresh: bool,  // the field still has to get the focus
    hidden: bool, // what show_hidden was when it started
    full: bool,   // stopped at MOST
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

/// Sends what it finds, the nearest folders first. Links to folders are found but not followed.
fn walk(dir: PathBuf, words: &[String], hidden: bool, stop: &AtomicBool, out: &mpsc::Sender<Entry>, ctx: &Context) {
    let (mut folders, mut left, mut shown) = (VecDeque::from([dir]), MOST, Instant::now());
    while let Some(folder) = folders.pop_front() {
        let Ok(items) = std::fs::read_dir(&folder) else { continue };
        for item in items.flatten() {
            if stop.load(Ordering::Relaxed) { return; }
            let (path, name) = (item.path(), item.file_name().to_string_lossy().into_owned());
            if !hidden && name.starts_with('.') { continue; }
            if matches(&name, words) && let Some(entry) = list::entry(&path) {
                if left == 0 || out.send(entry).is_err() { return; }
                left -= 1;
            }
            // The kernel's own folders hold no files of the user, and change all the time.
            let kernel = ["/proc", "/sys", "/dev", "/run"].iter().any(|p| path == Path::new(p));
            if item.file_type().is_ok_and(|t| t.is_dir()) && !kernel { folders.push_back(path); }
        }
        if shown.elapsed() > Duration::from_millis(100) { ctx.request_repaint(); shown = Instant::now(); }
    }
}

impl App {
    pub fn open_search(&mut self) {
        if self.in_trash() { return; }
        match &mut self.search {
            Some(s) => s.fresh = true,
            None => self.search = Some(Search { text: String::new(), found: vec![], fresh: true, hidden: self.show_hidden, full: false, news: None, stop: Default::default() }),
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
        (s.news, s.full, s.hidden) = (None, false, self.show_hidden);
        let words: Vec<String> = s.text.to_lowercase().split_whitespace().map(String::from).collect();
        if !words.is_empty() {
            let (out, news) = mpsc::channel();
            s.news = Some(news);
            let (dir, hidden, stop, ctx) = (self.dir.clone(), s.hidden, s.stop.clone(), ctx.clone());
            std::thread::spawn(move || {
                walk(dir, &words, hidden, &stop, &out, &ctx);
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
        if self.search.as_ref().is_some_and(|s| s.hidden != self.show_hidden) { self.start_search(ctx); }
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
                let field = ui.add(egui::TextEdit::singleline(&mut s.text).id(egui::Id::new("search field")).hint_text(format!("Search in {folder} and its folders")).desired_width(f32::INFINITY).margin(vec2(8.0, 6.0)));
                if s.fresh { field.request_focus(); s.fresh = false; }
                changed = field.changed();
                down = (field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter))) || (field.has_focus() && ui.input(|i| i.key_pressed(Key::ArrowDown)));
                close |= field.lost_focus() && ui.input(|i| i.key_pressed(Key::Escape));
                if down { field.surrender_focus(); }
            });
        });
        if changed { self.start_search(ui.ctx()); }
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
