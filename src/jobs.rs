//! Copying and moving in the background: how far each job is, above the bottom line, with a button to stop it.
use crate::{App, list::human_size, parts::transfer::count};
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
}

#[derive(Default)]
pub struct Outcome {
    pub arrived: Vec<PathBuf>,
    pub failed: Vec<String>,
    pub stopped: bool,
    pub kept: bool, // a move that left the originals where they were, as not all of it arrived
}

pub struct Job {
    what: String, // "3 items"
    dir: PathBuf,
    cut: bool,
    start: Instant,
    measured: Option<Instant>, // when the copying itself began
    progress: Arc<Progress>,
    news: mpsc::Receiver<Outcome>,
}

impl Job {
    pub fn start(what: String, dir: &Path, cut: bool, work: impl FnOnce(&Progress) -> Outcome + Send + 'static) -> Job {
        let progress = Arc::new(Progress::default());
        let (out, news) = mpsc::channel();
        let its = progress.clone();
        std::thread::spawn(move || { let _ = out.send(work(&its)); });
        Job { what, dir: dir.to_path_buf(), cut, start: Instant::now(), measured: None, progress, news }
    }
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
        self.jobs.retain(|job| match job.news.try_recv() {
            Err(mpsc::TryRecvError::Empty) => true,
            news => { ended.push((job.dir.clone(), job.cut, job.start.elapsed(), news.unwrap_or_else(|_| Outcome { failed: vec!["it broke off".into()], ..Default::default() }))); false }
        });
        for (dir, cut, took, end) in ended {
            self.reload();
            // After a long one the user is busy with something else.
            if took < Duration::from_secs(2) {
                let select = |app: &mut App| if app.dir == dir && app.search.is_none() && !end.arrived.is_empty() {
                    app.selected = end.arrived.iter().filter(|p| p.symlink_metadata().is_ok()).cloned().collect();
                    app.anchor = app.entries.iter().position(|e| e.path == end.arrived[0]);
                };
                select(self);
                self.with_other(select);
            }
            self.status = format!("{}{} {} into {}", if end.stopped { "Stopped. " } else { "" }, if cut && !end.kept { "Moved" } else { "Copied" }, count(end.arrived.len()), dir.display());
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
        let (mut stop, mut stay) = (false, false);
        let modal = egui::Modal::new("closing".into()).show(ctx, |ui| {
            ui.set_width(340.0);
            ui.heading("Files Are Still Being Copied");
            ui.add_space(6.0);
            ui.label("The window closes when they have all arrived.");
            ui.add_space(8.0);
            ui.add_enabled_ui(!stopping, |ui| ui.horizontal(|ui| {
                stop = ui.button("Stop and Close").clicked();
                stay = ui.button("Keep Window Open").clicked();
            }));
        });
        if stop { for job in &self.jobs { job.progress.stop.store(true, Relaxed); } }
        else if !stopping && (stay || modal.should_close()) { self.closing = false; }
    }
}

impl Job {
    fn show(&mut self, ui: &mut Ui) {
        let p = &self.progress;
        let (done, total) = (p.done.load(Relaxed), p.total.load(Relaxed));
        let into = self.dir.file_name().map_or("/".into(), |n| n.to_string_lossy().into_owned());
        let measured = p.measured.load(Relaxed);
        if measured && self.measured.is_none() { self.measured = Some(Instant::now()); }
        ui.horizontal(|ui| {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.add_enabled(!p.stopped(), egui::Button::new("Cancel")).clicked() { p.stop.store(true, Relaxed); }
                let seconds = self.measured.map_or(0.0, |m| m.elapsed().as_secs_f64());
                let mut text = if p.stopped() { "Stopping".into() } else if !measured { format!("Counting, {}", human_size(total)) } else { format!("{} of {}", human_size(done), human_size(total)) };
                if measured && !p.stopped() && seconds > 1.0 && done > 0 {
                    let speed = done as f64 / seconds;
                    text += &format!(", {}/s, {} left", human_size(speed as u64), duration(total.saturating_sub(done) as f64 / speed));
                }
                ui.label(RichText::new(text).weak());
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    ui.label(format!("{} {} into {into}", if self.cut { "Moving" } else { "Copying" }, self.what));
                    let name = p.name.lock().map(|n| n.clone()).unwrap_or_default();
                    ui.add(egui::Label::new(RichText::new(name).weak()).truncate());
                });
            });
        });
        let part = if !measured || total == 0 { 0.0 } else { (done as f64 / total as f64).min(1.0) as f32 };
        ui.add(ProgressBar::new(part).desired_height(6.0).fill(ui.visuals().selection.bg_fill));
    }
}
