//! A file manager. Usage: rivet-fm [FOLDER]; rivet-fm --type FILE tells its type and the programs for it, the default first
//! main.rs: state, keys and window. menu.rs: menus and address bar. address.rs: typing an address. groups.rs: columns, sorting and groups. list.rs: the file list and selecting. icons.rs: the icon view. search.rs: search in folders. tabs.rs: tabs. split.rs: two panes side by side. drag.rs, drag_out.rs: dragging. sweep.rs: selecting with a box. trash_view.rs: the trash. tree.rs: the folder tree. terminal.rs: the terminal. jobs.rs: copying in the background. watch.rs: sees changes in the shown folders. programs.rs: types of files and the programs for them. parts/: one file for each thing it can do.
mod address;
mod details;
mod drag;
mod drag_out;
mod drives;
mod groups;
mod icons;
mod jobs;
mod list;
mod menu;
mod parts;
mod previews;
mod programs;
mod search;
mod contents;
mod documents;
mod split;
mod sweep;
mod tabs;
mod terminal;
mod trash_view;
mod tree;
mod undo;
mod bookmarks;
mod watch;

use eframe::egui::{self, Key, Modifiers, RichText};
use parts::Part;
use programs::Program;
use std::path::{Path, PathBuf};

#[derive(Clone)]
pub struct Entry {
    pub path: PathBuf,
    pub name: String,
    pub is_dir: bool,
    pub size: u64,
    pub modified: String, // "2026-12-27 14:05"; in the trash: when it was deleted
    pub created: String, // empty when the drive does not know
    pub uid: u32,
    pub mode: u32,
    pub link: Option<bool>, // it is one, and whether it leads anywhere
    pub from: Option<PathBuf>, // in the trash: the folder it was in
    pub hit: Option<String>, // found by its contents: "12: the line"
}

pub use groups::Sort;

/// The dialog that is open. A part fills it in open() and draws it in show().
pub struct Dialog {
    pub part: Part,
    pub targets: Vec<PathBuf>, // what it is about
    pub text: String,          // the text field, when it has one
    pub error: String,         // shown in red in the dialog
    pub fresh: bool,           // true until the text field got the focus
}

pub struct App {
    pub dir: PathBuf,
    all: Vec<Entry>,               // what is in the folder
    pub entries: Vec<Entry>,       // what the list shows, sorted and filtered
    pub groups: Vec<groups::Group>, // the headings between them
    pub group_by: groups::By,
    pub shown: Vec<Sort>,          // the columns beside the name
    pub selected: Vec<PathBuf>,    // the marked entries
    pub anchor: Option<usize>,     // where a Shift selection starts
    pub cursor: Option<usize>,     // the entry that the arrow keys go on from
    pub scroll: bool,              // the cursor has to be brought into view
    pub icon_view: bool,
    pub columns: usize,            // entries side by side, and how many fit in the window
    pub page: usize,
    pub sort: Sort,
    pub descending: bool,
    pub show_hidden: bool,
    pub filter: String,
    typed: Option<address::Typed>, // while an address is being typed
    pub search: Option<search::Search>, // while its bar is open, the list shows what it found
    pub status: String,            // the message in the bottom line
    pub dialog: Option<Dialog>,
    pub clipboard: Vec<PathBuf>,   // copied or cut entries
    pub clipboard_cut: bool,       // true: paste moves them
    pub choices: Vec<Program>,     // all programs, for the dialog Open With
    pub always: bool,              // and its check box
    pub fitting: Option<(PathBuf, Vec<Program>)>, // see fitting()
    pub format: parts::compress::Format, // of the last archive that was made
    pub unpacking: Vec<std::sync::mpsc::Receiver<Result<PathBuf, String>>>,
    tabs: Vec<tabs::Tab>,          // see tabs.rs
    tab: usize,                    // the open one
    tab_seen: Option<(u64, usize)>, // the open tab and the number of tabs when it was last brought into view
    made: u64,                     // the last number given to a tab or pane
    pane: u64,                     // the number of the pane in use
    other: Option<Box<tabs::Tab>>, // the other pane of a split view, see split.rs
    right: bool,                   // the pane in use is the right one
    share: f32,                    // how much of the width the left one has
    other_area: Option<egui::Rect>, // where the other one is
    drag: Option<drag::Drag>,      // see drag.rs
    dropped: Option<drag::Dropped>,
    sweep: Option<sweep::Sweep>,   // the box that is being drawn, see sweep.rs
    mouse: Option<drag::Mouse>,
    watch: std::sync::Arc<watch::Watch>,
    pub jobs: Vec<jobs::Job>,      // copying and moving that goes on
    side_jobs: Vec<std::sync::mpsc::Receiver<String>>, // short work on threads, each ends with a line for the bottom
    pub undo: undo::Undo,
    pub many: Option<parts::rename_many::Many>, // in the open Rename for several entries
    pub drives: drives::Drives,
    pub bookmarks: bookmarks::Bookmarks,
    pub tree: tree::Tree,
    pub terminal: terminal::Terminal,
    pub details: bool, // the details panel is shown
    pub facts: Option<details::Facts>, // what it shows
    pub previews: previews::Previews,
    pub permissions: Option<parts::permissions::Permissions>, // in the open Properties
    closing: bool,                 // the window closes when they are done
    back: Vec<PathBuf>,
    forward: Vec<PathBuf>,
}

impl App {
    fn new(dir: PathBuf, ctx: &egui::Context) -> Self {
        let (shown, group_by, tree) = groups::chosen();
        let mut app = App { dir, all: vec![], entries: vec![], groups: vec![], group_by, shown, selected: vec![], anchor: None, cursor: None, scroll: false, icon_view: false, columns: 1, page: 1, sort: Sort::Name, descending: false, show_hidden: false, filter: String::new(), typed: None, search: None,
            status: String::new(), dialog: None, clipboard: vec![], clipboard_cut: false, choices: vec![], always: false, fitting: None, format: Default::default(), unpacking: vec![], tabs: vec![tabs::Tab::new(0, PathBuf::new(), false, Sort::Name, false)], tab: 0, tab_seen: None, made: 0, pane: 0, other: None, right: false, share: 0.5, other_area: None, drag: None, dropped: None, sweep: None, mouse: None, watch: Default::default(), jobs: vec![], side_jobs: vec![], permissions: None, undo: Default::default(), many: None, drives: Default::default(), bookmarks: Default::default(), tree: tree::Tree::new(tree), terminal: Default::default(), details: true, facts: None, previews: previews::Previews::new(ctx), closing: false, back: vec![], forward: vec![] };
        app.reload();
        app
    }

    /// Reads the folder again. Call it after every change on the disk. Entries that are gone are no longer selected.
    pub fn reload(&mut self) {
        self.watch.set(std::iter::once(&self.dir).chain(self.other.as_ref().map(|o| &o.dir)).map(|d| if d.is_absolute() { d.clone() } else { trash_view::home_files() }).collect());
        self.read();
        self.facts = None;
        self.previews.look_again();
        self.tree.look_again();
        self.with_other(App::read); // the change may be in both panes
    }

    fn read(&mut self) {
        self.fitting = None;
        if let Some(s) = &mut self.search {
            s.found = s.found.iter().filter_map(|e| Some(Entry { hit: e.hit.clone(), ..list::entry(&e.path)? })).collect();
        } else if self.in_trash() {
            self.all = trash_view::read().unwrap_or_else(|e| { self.status = format!("Cannot read the trash: {e}"); vec![] });
        } else {
            self.all = match std::fs::read_dir(&self.dir) {
                Ok(items) => items.flatten().filter_map(|i| list::entry(&i.path())).collect(),
                Err(e) => {
                    self.status = format!("Cannot read {}: {e}", self.dir.display());
                    vec![]
                }
            };
        }
        self.selected.retain(|p| p.symlink_metadata().is_ok());
        self.arrange();
    }

    /// Filters and sorts what was read or found.
    pub fn arrange(&mut self) {
        let filter = self.filter.to_lowercase();
        let from = self.search.as_ref().map_or(&self.all, |s| if s.text.trim().is_empty() { &self.all } else { &s.found });
        self.entries = from.iter().filter(|e| (self.show_hidden || e.from.is_some() || !e.name.starts_with('.')) && e.name.to_lowercase().contains(&filter)).cloned().collect();
        (self.entries, self.groups) = groups::sort(std::mem::take(&mut self.entries), self.group_by, self.sort, self.descending);
        // The numbers belong to the old list: follow the selected entry, or stay near the same place.
        let last = self.entries.len().checked_sub(1);
        self.cursor = match &self.selected[..] {
            [one] => self.entries.iter().position(|e| e.path == *one),
            _ => self.cursor.and_then(|i| last.map(|l| i.min(l))),
        };
        self.anchor = self.cursor;
    }

    /// Marks one entry, such as a new or renamed one. Call it after reload().
    pub fn select(&mut self, path: &Path) {
        self.selected = vec![path.to_path_buf()];
        self.anchor = self.entries.iter().position(|e| e.path == path);
        self.cursor = self.anchor;
        self.scroll = true;
    }

    pub fn go(&mut self, dir: PathBuf) {
        let old = std::mem::replace(&mut self.dir, dir);
        self.back.push(old);
        self.forward.clear();
        self.arrived();
    }

    fn arrived(&mut self) {
        self.selected.clear();
        self.anchor = None;
        self.cursor = None;
        self.filter.clear();
        self.search = None;
        self.status.clear();
        self.reload();
    }

    fn step(&mut self, backwards: bool) {
        let from = if backwards { self.back.pop() } else { self.forward.pop() };
        if let Some(dir) = from {
            let old = std::mem::replace(&mut self.dir, dir);
            if backwards { self.forward.push(old) } else { self.back.push(old) }
            self.arrived();
        }
    }

    /// The folder that this one is in.
    fn above(&self) -> Option<PathBuf> { self.dir.parent().filter(|p| p.is_absolute()).map(Path::to_path_buf) }

    fn up(&mut self) {
        if let Some(parent) = self.above() {
            let from = self.dir.clone();
            self.go(parent);
            self.select(&from);
        }
    }

    /// Opens a folder here, asks about an archive, and gives any other file to the program for its type.
    pub fn open_entry(&mut self, path: PathBuf) {
        if self.in_trash() { self.status = "Restore it first to open it".into(); return; }
        if path.is_dir() { return self.go(path); }
        if let Ok(to) = std::fs::read_link(&path) && !path.exists() { self.status = format!("This link leads to {}, which is not there", to.display()); return; }
        self.select(&path);
        self.scroll = false;
        self.fitting = None; // a program may have been installed since
        if parts::unpack::can(&path) { return Part::Unpack.open(self); }
        match self.fitting(&path).first() {
            Some(program) => self.launch(&program.clone(), &path),
            None => {
                Part::OpenWith.open(self);
                if let Some(d) = &mut self.dialog { d.error = "No installed program says that it opens this type".into(); }
            }
        }
    }

    /// The programs for a file, the default first. Kept until another file is asked for, as menus ask for every frame.
    pub fn fitting(&mut self, path: &Path) -> Vec<Program> {
        if self.fitting.as_ref().is_none_or(|(p, _)| p != path) { self.fitting = Some((path.to_path_buf(), programs::for_type(&programs::mime(path)))); }
        self.fitting.as_ref().map_or(vec![], |(_, programs)| programs.clone())
    }

    pub fn launch(&mut self, program: &Program, path: &Path) {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        self.status = match programs::launch(program, path) {
            Ok(()) => format!("Opened {name} in {}", program.name),
            Err(e) => format!("Cannot start {}: {e}", program.name),
        };
    }

    fn keys(&mut self, ctx: &egui::Context) {
        if self.dialog.is_none() && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::F4)) { return self.toggle_terminal(ctx); }
        if self.in_terminal(ctx) { return; } // all other keys are for it
        if self.dialog.is_none() {
            // With Shift first: Ctrl+F fits Ctrl+Shift+F too.
            if ctx.input_mut(|i| i.consume_key(Modifiers::CTRL | Modifiers::SHIFT, Key::F)) { self.open_search(true); }
            if ctx.input_mut(|i| i.consume_key(Modifiers::CTRL, Key::F)) { self.open_search(false); }
            if ctx.input_mut(|i| i.consume_key(Modifiers::CTRL, Key::L) || i.consume_key(Modifiers::ALT, Key::D)) { self.type_address(); }
        }
        if self.dialog.is_none() { self.tab_keys(ctx); }
        if self.dialog.is_some() || ctx.wants_keyboard_input() {
            return;
        }
        for part in Part::ALL {
            if let Some((modifiers, key)) = part.key() && ctx.input_mut(|i| i.consume_key(modifiers, key)) {
                part.open(self);
                return;
            }
        }
        // egui reports Ctrl+C, X and V as events, and Ctrl+V only when the system clipboard has text: the paths go there.
        let events = ctx.input(|i| i.events.clone());
        for event in events {
            match event {
                egui::Event::Copy | egui::Event::Cut if !self.selected.is_empty() => {
                    if event == egui::Event::Cut { Part::Cut.open(self) } else { Part::Copy.open(self) }
                    ctx.copy_text(self.selected.iter().map(|p| p.display().to_string()).collect::<Vec<_>>().join("\n"));
                }
                egui::Event::Paste(_) => Part::Paste.open(self),
                _ => {}
            }
        }
        let pressed = |m, k| ctx.input_mut(|i| i.consume_key(m, k));
        if pressed(Modifiers::CTRL | Modifiers::SHIFT, Key::A) { self.invert_selection(); }
        if pressed(Modifiers::CTRL, Key::Z) { self.undo(); }
        if pressed(Modifiers::CTRL, Key::D) { self.add_bookmark(&self.dir.clone()); }
        if pressed(Modifiers::CTRL, Key::A) { self.select_all(); }
        if pressed(Modifiers::CTRL, Key::H) { self.show_hidden = !self.show_hidden; self.reload(); }
        if pressed(Modifiers::CTRL, Key::Q) { ctx.send_viewport_cmd(egui::ViewportCommand::Close); }
        if pressed(Modifiers::ALT, Key::ArrowUp) { self.up(); }
        if pressed(Modifiers::ALT, Key::Home) { self.go(home()); }
        if pressed(Modifiers::ALT, Key::ArrowLeft) { self.step(true); }
        if pressed(Modifiers::ALT, Key::ArrowRight) { self.step(false); }
        if pressed(Modifiers::CTRL, Key::Num1) { self.icon_view = true; self.scroll = true; }
        if pressed(Modifiers::CTRL, Key::Num2) { self.icon_view = false; self.scroll = true; }
        if pressed(Modifiers::NONE, Key::Backspace) { self.up(); }
        if pressed(Modifiers::NONE, Key::F3) { self.toggle_split(); }
        if pressed(Modifiers::NONE, Key::F7) { self.toggle_tree(); }
        if pressed(Modifiers::NONE, Key::F11) { self.details = !self.details; }
        if pressed(Modifiers::NONE, Key::F12) { self.previews.on = !self.previews.on; }
        if pressed(Modifiers::NONE, Key::F5) { self.reload(); }
        // An open menu takes Escape itself.
        if !egui::Popup::is_any_open(ctx) && pressed(Modifiers::NONE, Key::Escape) { if self.selected.is_empty() { self.close_search(); } else { self.selected.clear(); } }
        if pressed(Modifiers::NONE, Key::Enter) && let [one] = &self.selected[..] { self.open_entry(one.clone()); }
        self.move_keys(ctx);
    }

    pub fn select_all(&mut self) {
        self.selected = self.entries.iter().map(|e| e.path.clone()).collect();
    }

    pub fn invert_selection(&mut self) {
        self.selected = self.entries.iter().map(|e| e.path.clone()).filter(|p| !self.selected.contains(p)).collect();
    }

    fn places(&mut self, ui: &mut egui::Ui) {
        let home = home();
        let mut places = vec![("Home", home.clone())];
        places.extend(["Desktop", "Documents", "Downloads", "Music", "Pictures", "Videos"].map(|n| (n, home.join(n))).into_iter().filter(|p| p.1.is_dir()));
        places.push(("Computer", "/".into()));
        places.push(("Trash", trash_view::TRASH.into()));
        ui.add_space(8.0);
        ui.label(RichText::new("PLACES").small().weak());
        ui.with_layout(egui::Layout::top_down_justified(egui::Align::Min), |ui| {
            for (name, path) in places {
                let r = ui.selectable_label(self.dir == path, name);
                self.drop_here(r.rect, &path);
                if r.clicked() { self.go(path); } else if r.middle_clicked() { self.open_tab(path, false); }
            }
        });
        self.bookmarks_list(ui);
        self.drives_list(ui);
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        self.take_found(ctx);
        self.with_other(|app| app.take_found(ctx));
        parts::unpack::finished(self);
        self.follow_jobs(ctx);
        self.follow_side_jobs(ctx);
        if self.watch.changed() { self.reload(); }
        self.follow_terminal(ctx);
        self.follow_drag(ctx);
        self.follow_sweep(ctx);
        if self.drag.is_none() && self.dropped.is_none() && self.sweep.is_none() && !self.closing {
            self.choose_pane(ctx);
            self.keys(ctx);
        }
        egui::TopBottomPanel::top("menu").show(ctx, |ui| self.menu_bar(ui));
        if self.tabs.len() > 1 { egui::TopBottomPanel::top("tabs").show(ctx, |ui| self.tab_bar(ui)); }
        egui::TopBottomPanel::top("address").frame(egui::Frame::side_top_panel(&ctx.style()).inner_margin(6.0)).show(ctx, |ui| self.address_bar(ui));
        if self.search.is_some() {
            egui::TopBottomPanel::top("search").frame(egui::Frame::side_top_panel(&ctx.style()).inner_margin(6.0)).show(ctx, |ui| self.search_bar(ui));
        }
        egui::TopBottomPanel::bottom("status").show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.label(format!("{} item{}, {} selected", self.entries.len(), if self.entries.len() == 1 { "" } else { "s" }, self.selected.len()));
                ui.separator();
                ui.label(&self.status);
            });
        });
        self.jobs_panel(ctx);
        egui::SidePanel::left("places").default_width(150.0).show(ctx, |ui| {
            self.tree_panel(ui);
            egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| self.places(ui));
        });
        if self.in_trash() {
            egui::TopBottomPanel::top("trash").frame(egui::Frame::side_top_panel(&ctx.style()).inner_margin(6.0)).show(ctx, |ui| self.trash_bar(ui));
        }
        self.terminal_panel(ctx);
        self.details_panel(ctx);
        egui::CentralPanel::default().show(ctx, |ui| self.panes(ui));
        self.finish_drag(ctx);
        self.previews.follow();
        self.closing_dialog(ctx);
        if let Some(part) = self.dialog.as_ref().map(|d| d.part) { part.show(self, ctx); }
    }
}

pub fn home() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or("/".into())
}

fn main() -> eframe::Result {
    let all: Vec<_> = std::env::args_os().collect();
    if let [_, what, file, words @ ..] = &all[..] && what == "--find-inside" {
        documents::answer(Path::new(file), &words.iter().map(|w| w.to_string_lossy().to_lowercase()).collect::<Vec<_>>());
        return Ok(());
    }
    if std::env::args().nth(1).is_some_and(|a| a == "--type") {
        for file in std::env::args_os().skip(2) {
            let mime = programs::mime(Path::new(&file));
            let names: Vec<String> = programs::for_type(&mime).into_iter().map(|p| p.name).collect();
            println!("{}: {mime}: {}", file.display(), if names.is_empty() { "no program".into() } else { names.join(", ") });
        }
        return Ok(());
    }
    let words: Vec<String> = std::env::args().skip(1).collect();
    match &words.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["--drives"] => { drives::print(); return Ok(()); }
        [what @ ("--mount" | "--unmount"), device] => match drives::by_name(device, *what == "--mount") {
            Ok(text) => { println!("{text}"); return Ok(()); }
            Err(e) => { eprintln!("{e}"); std::process::exit(1); }
        },
        _ => {}
    }
    let dir = std::env::args_os().nth(1).or_else(|| std::env::var_os("HOME")).map(PathBuf::from).unwrap_or("/".into());
    let dir = dir.canonicalize().unwrap_or("/".into());
    let options = eframe::NativeOptions { viewport: egui::ViewportBuilder::default().with_inner_size([960.0, 620.0]).with_min_inner_size([640.0, 400.0]), ..Default::default() };
    eframe::run_native("Rivet", options, Box::new(|cc| {
        cc.egui_ctx.set_theme(egui::Theme::Dark);
        cc.egui_ctx.all_styles_mut(|s| { s.spacing.item_spacing = [6.0, 4.0].into(); s.spacing.button_padding = [9.0, 4.0].into(); s.interaction.selectable_labels = false; });
        let mut app = App::new(dir, &cc.egui_ctx);
        app.mouse = drag::Mouse::new(cc);
        app.watch.start(&cc.egui_ctx);
        drives::follow(&app.drives, &cc.egui_ctx);
        Ok(Box::new(app))
    }))
}
