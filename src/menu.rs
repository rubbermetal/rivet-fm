//! The menu bar, the bar with the address and the filter, and the right-click menus.
use crate::{App, Sort, parts::Part};
use eframe::egui::{self, Align, Button, Layout, Sense, Stroke, Ui, pos2, vec2};
use std::path::{Path, PathBuf};

/// One line of a menu. Returns true when it was chosen; the menu closes by itself.
pub fn item(ui: &mut Ui, enabled: bool, label: &str, keys: &str) -> bool {
    ui.add_enabled(enabled, Button::new(label).shortcut_text(keys)).clicked()
}

/// A flat button with a sign drawn from lines (on: it is the one in use), given in a square from -1 to 1.
pub fn arrow(ui: &mut Ui, enabled: bool, on: bool, hint: &str, lines: &[[(f32, f32); 2]]) -> bool {
    let (rect, r) = ui.allocate_exact_size(vec2(30.0, 28.0), if enabled { Sense::click() } else { Sense::hover() });
    let style = if enabled { *ui.style().interact(&r) } else { ui.visuals().widgets.noninteractive };
    if on { ui.painter().rect_filled(rect, 4.0, ui.visuals().selection.bg_fill); }
    else if enabled && (r.hovered() || r.has_focus()) { ui.painter().rect_filled(rect, 4.0, style.weak_bg_fill); }
    let color = if enabled { ui.visuals().text_color() } else { ui.visuals().weak_text_color().gamma_multiply(0.5) };
    for line in lines {
        ui.painter().line_segment(line.map(|(x, y)| rect.center() + vec2(x, y) * 6.0), Stroke::new(2.0_f32, color));
    }
    r.on_hover_text(hint).clicked()
}

impl App {
    fn part_items(&mut self, ui: &mut Ui, parts: &[Part]) {
        for part in parts {
            if item(ui, part.ready(self), part.label(), part.keys()) { part.open(self); }
        }
    }

    /// Only looks at the name first: this is asked for every frame.
    fn can_unpack(&self, path: &Path) -> bool {
        let name = path.to_string_lossy().to_lowercase();
        [".zip", ".tar", ".tgz", ".gz", ".xz", ".bz2", ".zst", ".7z", ".rar", ".tbz2", ".txz", ".cpio"].iter().any(|e| name.ends_with(e)) && crate::parts::unpack::can(path)
    }

    fn select_items(&mut self, ui: &mut Ui) {
        if item(ui, !self.entries.is_empty(), "Select All", "Ctrl+A") { self.select_all(); }
        if item(ui, !self.entries.is_empty(), "Invert Selection", "Ctrl+Shift+A") { self.invert_selection(); }
    }

    fn view_items(&mut self, ui: &mut Ui) {
        for (label, keys, icons) in [("Icons", "Ctrl+1", true), ("Details", "Ctrl+2", false)] {
            if ui.add(Button::selectable(self.icon_view == icons, label).shortcut_text(keys)).clicked() { self.icon_view = icons; self.scroll = true; }
        }
        if ui.add(Button::selectable(self.other.is_some(), "Split View").shortcut_text("F3")).clicked() { self.toggle_split(); }
        if ui.add(Button::selectable(self.tree.on, "Folder Tree").shortcut_text("F7")).clicked() { self.toggle_tree(); }
        if ui.add(Button::selectable(self.terminal.on, "Terminal").shortcut_text("F4")).clicked() { self.toggle_terminal(ui.ctx()); }
        if ui.add(Button::selectable(self.details, "Details Panel").shortcut_text("F11")).clicked() { self.details = !self.details; }
        if ui.add(Button::selectable(self.previews.on, "Show Previews").shortcut_text("F12")).clicked() { self.previews.on = !self.previews.on; }
        ui.separator();
        ui.menu_button("Sort By", |ui| {
            let old = (self.sort, self.descending);
            let trash = self.in_trash();
            for by in Sort::ALL { ui.radio_value(&mut self.sort, by, by.title(trash)); }
            ui.separator();
            ui.radio_value(&mut self.descending, false, "Ascending");
            ui.radio_value(&mut self.descending, true, "Descending");
            if old != (self.sort, self.descending) { self.reload(); }
        });
        ui.menu_button("Group By", |ui| self.group_items(ui));
        ui.add_enabled_ui(!self.icon_view, |ui| {
            // Open until a click elsewhere, to choose several.
            let stay = egui::containers::menu::MenuConfig::new().close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside);
            egui::containers::menu::SubMenuButton::new("Columns").config(stay).ui(ui, |ui| self.column_items(ui));
        });
        if ui.checkbox(&mut self.show_hidden, "Show Hidden Files").changed() { self.reload(); ui.close(); }
        if item(ui, true, "Refresh", "F5") { self.reload(); }
    }

    pub fn menu_bar(&mut self, ui: &mut Ui) {
        egui::MenuBar::new().ui(ui, |ui| {
            ui.menu_button("File", |ui| {
                ui.set_min_width(210.0);
                if item(ui, true, "New Tab", "Ctrl+T") { self.open_tab(self.dir.clone(), true); }
                if item(ui, self.tabs.len() > 1, "Close Tab", "Ctrl+W") { self.close_tab(self.tab); }
                ui.separator();
                self.part_items(ui, &[Part::NewFolder, Part::NewFile]);
                ui.separator();
                self.part_items(ui, &[Part::Rename, Part::Duplicate, Part::Link, Part::Compress, Part::Delete, Part::Properties]);
                ui.separator();
                if item(ui, true, "Quit", "Ctrl+Q") { ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close); }
            });
            ui.menu_button("Edit", |ui| {
                ui.set_min_width(210.0);
                if item(ui, self.can_undo(), &self.undo_label(), "Ctrl+Z") { self.undo(); }
                ui.separator();
                self.part_items(ui, &[Part::Cut, Part::Copy, Part::Paste]);
                ui.separator();
                self.select_items(ui);
                ui.separator();
                if item(ui, !self.in_trash(), "Search", "Ctrl+F") { self.open_search(false); }
                if item(ui, !self.in_trash(), "Search Inside Files", "Ctrl+Shift+F") { self.open_search(true); }
            });
            ui.menu_button("View", |ui| {
                ui.set_min_width(210.0);
                self.view_items(ui);
            });
            ui.menu_button("Go", |ui| {
                ui.set_min_width(210.0);
                if item(ui, !self.back.is_empty(), "Back", "Alt+Left") { self.step(true); }
                if item(ui, !self.forward.is_empty(), "Forward", "Alt+Right") { self.step(false); }
                if item(ui, self.above().is_some(), "Up", "Alt+Up") { self.up(); }
                if item(ui, true, "Home", "Alt+Home") { self.go(crate::home()); }
                ui.separator();
                if item(ui, true, "Type an Address", "Ctrl+L") { self.type_address(); }
                if item(ui, !self.in_trash(), "Bookmark This Folder", "Ctrl+D") { self.add_bookmark(&self.dir.clone()); }
            });
        });
    }

    pub fn address_bar(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            if arrow(ui, !self.back.is_empty(), false, "Back", &[[(0.4, -0.9), (-0.5, 0.0)], [(-0.5, 0.0), (0.4, 0.9)]]) { self.step(true); }
            if arrow(ui, !self.forward.is_empty(), false, "Forward", &[[(-0.4, -0.9), (0.5, 0.0)], [(0.5, 0.0), (-0.4, 0.9)]]) { self.step(false); }
            if arrow(ui, self.above().is_some(), false, "Up", &[[(-0.9, 0.4), (0.0, -0.5)], [(0.0, -0.5), (0.9, 0.4)]]) { self.up(); }
            ui.add_space(6.0);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let filter = egui::TextEdit::singleline(&mut self.filter).hint_text("Filter").desired_width(170.0).margin(vec2(8.0, 6.0));
                if ui.add(filter).changed() { self.reload(); }
                ui.add_space(6.0);
                let lines = |y: f32| [(-0.9, y), (0.9, y)];
                let down = |x: f32| [(x, -0.8), (x, 0.8)];
                if arrow(ui, true, self.other.is_some(), "Split View", &[lines(-0.8), lines(0.8), down(-0.9), down(0.0), down(0.9)]) { self.toggle_split(); }
                ui.add_space(6.0);
                if arrow(ui, true, !self.icon_view, "Details", &[lines(-0.7), lines(0.0), lines(0.7)]) { self.icon_view = false; self.scroll = true; }
                let across = |x: f32| [(x, -0.9), (x, 0.9)];
                if arrow(ui, true, self.icon_view, "Icons", &[lines(-0.9), lines(0.0), lines(0.9), across(-0.9), across(0.0), across(0.9)]) { self.icon_view = true; self.scroll = true; }
                ui.add_space(6.0);
                if self.typed.is_some() { return self.address_field(ui); }
                // The steps lie on top of it and take their own clicks.
                let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), 28.0), Sense::click());
                if r.on_hover_cursor(egui::CursorIcon::Text).clicked() { self.type_address(); }
                ui.painter().rect_filled(rect, 4.0, ui.visuals().extreme_bg_color);
                let inner = rect.shrink2(vec2(6.0, 0.0));
                ui.scope_builder(egui::UiBuilder::new().max_rect(inner).layout(Layout::left_to_right(Align::Center)), |ui| {
                    egui::ScrollArea::horizontal().stick_to_right(true).scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden).show(ui, |ui| self.address(ui));
                });
            });
        });
    }

    fn address(&mut self, ui: &mut Ui) {
        ui.spacing_mut().button_padding.x = 4.0;
        let steps: Vec<PathBuf> = self.dir.ancestors().filter(|p| !p.as_os_str().is_empty()).map(Path::to_path_buf).collect();
        for (i, step) in steps.into_iter().rev().enumerate() {
            if i > 0 {
                let (rect, _) = ui.allocate_exact_size(vec2(8.0, 20.0), Sense::hover());
                let (c, stroke) = (rect.center(), Stroke::new(1.5_f32, ui.visuals().weak_text_color()));
                ui.painter().line_segment([pos2(c.x - 1.5, c.y - 4.0), pos2(c.x + 2.0, c.y)], stroke);
                ui.painter().line_segment([pos2(c.x + 2.0, c.y), pos2(c.x - 1.5, c.y + 4.0)], stroke);
            }
            let name = step.file_name().map_or("/".into(), |n| n.to_string_lossy().into_owned());
            let r = ui.add(Button::new(name).frame_when_inactive(false));
            self.drop_here(r.interact_rect, &step);
            if r.middle_clicked() { self.open_tab(step, false); } else if r.clicked() { if step == self.dir { self.type_address(); } else { self.go(step); } }
        }
    }

    /// The menu for the selected entries. Returns true when Open was chosen.
    pub fn entry_menu(&mut self, ui: &mut Ui) -> bool {
        ui.set_min_width(210.0);
        if self.in_trash() { self.part_items(ui, &[Part::Restore, Part::Purge]); return false; }
        let open = item(ui, self.selected.len() == 1, "Open", "Enter");
        if let [path] = &self.selected[..] && path.is_dir() && item(ui, true, "Open in New Tab", "") { self.open_tab(path.clone(), true); }
        if let [path] = &self.selected[..] && path.is_dir() && item(ui, true, "Add to Bookmarks", "") { self.add_bookmark(&path.clone()); }
        if let [path] = &self.selected[..] && path.is_file() {
            let path = path.clone();
            ui.menu_button("Open With", |ui| {
                ui.set_min_width(170.0);
                for program in self.fitting(&path) { if item(ui, true, &program.name, "") { self.launch(&program, &path); } }
                ui.separator();
                self.part_items(ui, &[Part::OpenWith]);
            });
            if self.can_unpack(&path) { self.part_items(ui, &[Part::Unpack]); }
        }
        self.part_items(ui, &[Part::Compress]);
        if self.search.is_some() && item(ui, self.selected.len() == 1, "Show in Its Folder", "") {
            let path = self.selected[0].clone();
            if let Some(folder) = path.parent() { self.go(folder.to_path_buf()); self.select(&path); }
        }
        ui.separator();
        self.part_items(ui, &[Part::Cut, Part::Copy, Part::Paste]);
        ui.separator();
        self.part_items(ui, &[Part::Rename, Part::Duplicate, Part::Link, Part::Delete]);
        ui.separator();
        self.part_items(ui, &[Part::Properties]);
        open
    }

    /// The menu for the empty space in a folder.
    pub fn folder_menu(&mut self, ui: &mut Ui) {
        ui.set_min_width(210.0);
        if self.in_trash() { self.part_items(ui, &[Part::EmptyTrash]); } else {
            self.part_items(ui, &[Part::NewFolder, Part::NewFile]);
            ui.separator();
            self.part_items(ui, &[Part::Paste]);
            ui.separator();
            if item(ui, true, "Bookmark This Folder", "Ctrl+D") { self.add_bookmark(&self.dir.clone()); }
            ui.separator();
        }
        self.select_items(ui);
        ui.separator();
        self.view_items(ui);
    }
}
