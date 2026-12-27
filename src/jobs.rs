//! Copying and moving in the background: how far each job is, above the bottom line, with a button to stop it.
use crate::{App, list::human_size, parts::transfer::{count, file_name}, undo::{Step, remember}};
use eframe::egui::{self, Align, Context, Layout, ProgressBar, RichText, Ui, ViewportCommand};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, atomic::{AtomicBool, AtomicU64, Ordering::Relaxed}, mpsc};
use std::time::{Duration, Instant};

/// Written by the thread that does the work, except `stop`.
#[derive(Default)]
pub struct Progress {
    pub done: AtomicU64, // bytes
    pub total: AtomicU64,
    pub measured: AtomicBool, // total is final
    pub name: Mutex<String>, // the file it is at
    stop: AtomicBool,
}

impl Progress {
    pub fn stopped(&self) -> bool { self.stop.load(Relaxed) }
    pub fn stop(&self) { self.stop.store(true, Relaxed); }
}

#[derive(Default)]
pub struct Outcome {
    pub arrived: Vec<PathBuf>,
    pub failed: Vec<String>,
    pub stopped: bool,
    pub moved: Vec<(PathBuf, PathBuf)>, // from and to, of what has left its old place
    pub numbered: usize, // how many of them got another name, as theirs was taken
    pub rest: Vec<PathBuf>, // not done, as it was stopped
    pub kept: bool, // a move that left the originals where they were, as not all of it arrived
}

/// Back and Restore undo a move and a delete.
#[derive(Clone, Copy, PartialEq)]
pub enum Kind { Copy, Duplicate, Move, Compress, Back, Restore }

pub struct Job {
    what: String, // "3 items"
    dir: PathBuf,
    kind: Kind,
    step: Option<Step>, // what it undoes
    start: Instant,
    measured: Option<Instant>, // when the copying itself began
    progress: Arc<Progress>,
    news: mpsc::Receiver<Outcome>,
}

impl Job {
    pub fn start(what: String, dir: &Path, kind: Kind, step: Option<Step>, work: impl FnOnce(&Progress) -> Outcome + Send + 'static) -> Job {
        let progress = Arc::new(Progress::default());
        let (out, news) = mpsc::channel();
        let its = progress.clone();
        std::thread::spawn(move || { let _ = out.send(work(&its)); });
        Job { what, dir: dir.to_path_buf(), kind, step, start: Instant::now(), measured: None, progress, news }
    }

    pub fn moves(&self) -> bool { !matches!(self.kind, Kind::Copy | Kind::Duplicate | Kind::Compress) }
}

/// "45 s", "3 min", "2 h 5 min"
fn duration(seconds: f64) -> String {
    let s = seconds.ceil() as u64;
    if s < 60 { format!("{s} s") } else if s < 3600 { format!("{} min", s.div_ceil(60)) } else { format!("{} h {} min", s / 3600, s % 3600 / 60) }
}

impl App {
    /// Takes in the jobs that have ended. Call it every frame.
    pub fn follow_jobs(&mut self, ctx: &Context) {
        let mut ended = vec![];
        self.jobs.retain_mut(|job| match job.news.try_recv() {
            Err(mpsc::TryRecvError::Empty) => true,
            news => { ended.push((job.dir.clone(), job.kind, job.step.take(), job.start.elapsed(), news.unwrap_or_else(|_| Outcome { failed: vec!["it broke off".into()], ..Default::default() }))); false }
        });
        for (dir, kind, step, took, mut end) in ended {
            let undo = matches!(kind, Kind::Back | Kind::Restore);
            for (old, new) in &end.moved { if undo { self.move_along(old, new); } else if kind == Kind::Move { self.move_bookmarks(old, new); self.tree.follow(old, new); } }
            // What a stopped undo has not put back can still be undone.
            if let Some(mut step) = step { step.keep(&end.rest); remember(&self.undo, step); }
            if kind == Kind::Move { remember(&self.undo, Step::Move(std::mem::take(&mut end.moved))); }
            self.reload();
            // After a long one the user is busy with something else.
            if took < Duration::from_secs(2) {
                let select = |app: &mut App| if (undo || app.dir == dir) && app.search.is_none() && !end.arrived.is_empty() {
                    app.selected = end.arrived.iter().filter(|p| p.parent() == Some(&app.dir) && p.symlink_metadata().is_ok()).cloned().collect();
                    app.anchor = app.selected.first().and_then(|p| app.entries.iter().position(|e| e.path == *p));
                };
                select(self);
                self.with_other(select);
            }
            let done = match (kind, &end.arrived[..]) {
                (Kind::Compress, []) => "No archive was made".into(),
                (Kind::Compress, [to, ..]) => format!("Compressed into {}", file_name(to)),
                (Kind::Duplicate, []) => "No copy was made".into(),
                (Kind::Duplicate, [to]) => format!("Made the copy {}", file_name(to)),
                (Kind::Duplicate, all) => format!("Made copies of {}", count(all.len())),
                (Kind::Back, []) => "Nothing was moved back".into(),
                (Kind::Restore, []) => "Nothing was restored".into(),
                (Kind::Back, [one]) => format!("Moved back to {}", one.display()),
                (Kind::Restore, [one]) => format!("Restored {}", one.display()),
                (Kind::Back, all) => format!("Moved {} back", count(all.len())),
                (Kind::Restore, all) => format!("Restored {}", count(all.len())),
                (_, all) => format!("{} {} into {}", if kind == Kind::Move && !end.kept { "Moved" } else { "Copied" }, count(all.len()), dir.display()),
            };
            self.status = format!("{}{done}", if end.stopped { "Stopped. " } else { "" });
            if undo && end.numbered > 0 && end.arrived.len() > 1 { self.status += &format!("; {} under another name, as the old one is taken", count(end.numbered)); }
            if let Some(first) = end.failed.first() { self.status += &format!("; {} failed: {first}", count(end.failed.len())); }
            if end.kept { self.status += "; the originals are still there"; }
        }
        if !self.jobs.is_empty() { ctx.request_repaint_after(Duration::from_millis(80)); }
        // Closing the window would break off the copying.
        if self.jobs.is_empty() { if self.closing { self.closing = false; ctx.send_viewport_cmd(ViewportCommand::Close); } }
        else if ctx.input(|i| i.viewport().close_requested()) { ctx.send_viewport_cmd(ViewportCommand::CancelClose); self.closing = true; }
    }

    /// The jobs that take long enough to be seen.
    pub fn jobs_panel(&mut self, ctx: &Context) {
        if !self.jobs.iter().any(|j| j.start.elapsed() > Duration::from_millis(500)) { return; }
        egui::TopBottomPanel::bottom("jobs").frame(egui::Frame::side_top_panel(&ctx.style()).inner_margin(8.0)).show(ctx, |ui| {
            egui::ScrollArea::vertical().max_height(150.0).show(ui, |ui| for (i, job) in self.jobs.iter_mut().enumerate() {
                if i > 0 { ui.add_space(6.0); }
                job.show(ui);
            });
        });
    }

    pub fn closing_dialog(&mut self, ctx: &Context) {
        if !self.closing { return; }
        let stopping = self.jobs.iter().all(|j| j.progress.stopped());
        let packing = self.jobs.iter().all(|j| j.kind == Kind::Compress);
        let (mut stop, mut stay) = (false, false);
        let modal = egui::Modal::new("closing".into()).show(ctx, |ui| {
            ui.set_width(340.0);
            ui.heading(if packing { "Files Are Still Being Compressed" } else { "Files Are Still Being Copied" });
            ui.add_space(6.0);
            ui.label("The window closes when it is done.");
            ui.add_space(8.0);
            ui.add_enabled_ui(!stopping, |ui| ui.horizontal(|ui| {
                stop = ui.button("Stop and Close").clicked();
                stay = ui.button("Keep Window Open").clicked();
            }));
        });
        if stop { for job in &self.jobs { job.progress.stop(); } }
        else if !stopping && (stay || modal.should_close()) { self.closing = false; }
    }
}

impl Job {
    fn show(&mut self, ui: &mut Ui) {
        let p = &self.progress;
        let (done, total) = (p.done.load(Relaxed), p.total.load(Relaxed));
        let into = file_name(&self.dir);
        let measured = p.measured.load(Relaxed);
        if measured && self.measured.is_none() { self.measured = Some(Instant::now()); }
        ui.horizontal(|ui| {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.add_enabled(!p.stopped(), egui::Button::new("Cancel")).clicked() { p.stop(); }
                let seconds = self.measured.map_or(0.0, |m| m.elapsed().as_secs_f64());
                let mut text = if p.stopped() { "Stopping".into() } else if !measured { format!("Counting, {}", human_size(total)) } else { format!("{} of {}", human_size(done), human_size(total)) };
                if measured && !p.stopped() && seconds > 1.0 && done > 0 {
                    let speed = done as f64 / seconds;
                    text += &format!(", {}/s, {} left", human_size(speed as u64), duration(total.saturating_sub(done) as f64 / speed));
                }
                ui.label(RichText::new(text).weak());
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    ui.label(match self.kind {
                        Kind::Compress => format!("Compressing {}", self.what),
                        Kind::Duplicate => format!("Copying {}", self.what),
                        Kind::Copy => format!("Copying {} into {into}", self.what),
                        Kind::Move => format!("Moving {} into {into}", self.what),
                        Kind::Back => format!("Moving {} back", self.what),
                        Kind::Restore => format!("Restoring {}", self.what),
                    });
                    let name = p.name.lock().map(|n| n.clone()).unwrap_or_default();
                    ui.add(egui::Label::new(RichText::new(name).weak()).truncate());
                });
            });
        });
        let part = if !measured || total == 0 { 0.0 } else { (done as f64 / total as f64).min(1.0) as f32 };
        ui.add(ProgressBar::new(part).desired_height(6.0).fill(ui.visuals().selection.bg_fill));
    }
}
