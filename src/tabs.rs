//! Tabs. The open tab lives in App itself; the others wait in App::tabs, and switching swaps them.
use crate::{App, Entry, Sort, groups::Group, search::Search};
use eframe::egui::{self, Align, FocusDirection, FontId, Key, Modifiers, PointerButton, Rect, Sense, Stroke, Ui, pos2, text::LayoutJob, vec2};
use std::path::{Path, PathBuf};

/// Swaps what a pane has for itself between App and a Tab.
macro_rules! swap_pane {
    ($app:expr, $tab:expr) => { $crate::tabs::swap_pane!($app, $tab; pane dir all entries groups selected anchor cursor icon_view sort descending filter search back forward) };
    ($app:expr, $tab:expr; $($field:ident)*) => { $(std::mem::swap(&mut $app.$field, &mut $tab.$field);)* };
}
pub(crate) use swap_pane;

/// What each tab has for itself; also the second pane of a split view. The place of the open tab holds nothing useful but its id.
pub struct Tab {
    id: u64,
    pub pane: u64, // keeps the scroll positions apart
    pub dir: PathBuf,
    pub all: Vec<Entry>,
    pub entries: Vec<Entry>,
    pub groups: Vec<Group>,
    pub selected: Vec<PathBuf>,
    pub anchor: Option<usize>,
    pub cursor: Option<usize>,
    pub icon_view: bool,
    pub sort: Sort,
    pub descending: bool,
    pub filter: String,
    pub search: Option<Search>,
    pub back: Vec<PathBuf>,
    pub forward: Vec<PathBuf>,
    other: Option<Box<Tab>>, // its second pane, see split.rs
    right: bool,
}

impl Tab {
    pub fn new(id: u64, dir: PathBuf, icon_view: bool, sort: Sort, descending: bool) -> Self {
        Tab { id, pane: id, dir, all: vec![], entries: vec![], groups: vec![], selected: vec![], anchor: None, cursor: None, icon_view, sort, descending, filter: String::new(), search: None, back: vec![], forward: vec![], other: None, right: false }
    }
}

impl App {
    pub fn tab_id(&self) -> u64 { self.tabs[self.tab].id }

    /// A number that no tab or pane has had.
    pub fn new_id(&mut self) -> u64 { self.made += 1; self.made }

    fn swap_tab(&mut self) {
        let t = &mut self.tabs[self.tab];
        swap_pane!(self, t);
        std::mem::swap(&mut self.other, &mut t.other);
        std::mem::swap(&mut self.right, &mut t.right);
    }

    pub fn switch_tab(&mut self, to: usize) {
        if to == self.tab || to >= self.tabs.len() { return; }
        self.swap_tab();
        self.tab = to;
        self.swap_tab();
        self.scroll = false;
        self.status.clear();
        self.reload(); // the disk may have changed since
    }

    /// Opens a folder in a new tab, with the view of this one. `front`: and goes there.
    pub fn open_tab(&mut self, dir: PathBuf, front: bool) {
        let id = self.new_id();
        self.tabs.push(Tab::new(id, dir, self.icon_view, self.sort, self.descending));
        if front { self.switch_tab(self.tabs.len() - 1); }
    }

    /// Takes every pane that is in a folder, or in something inside it, to the new place of that folder, and the bookmarks too.
    pub fn move_along(&mut self, old: &Path, new: &Path) {
        self.move_bookmarks(old, new);
        self.tree.follow(old, new);
        let tabs = self.tabs.iter_mut().flat_map(|t| std::iter::once(&mut t.dir).chain(t.other.as_mut().map(|o| &mut o.dir)));
        for dir in tabs.chain([&mut self.dir]).chain(self.other.as_mut().map(|o| &mut o.dir)) {
            if let Ok(inside) = dir.strip_prefix(old) { *dir = if inside.as_os_str().is_empty() { new.to_path_buf() } else { new.join(inside) }; }
        }
    }

    /// Closes a tab; the last one stays.
    pub fn close_tab(&mut self, i: usize) {
        if self.tabs.len() < 2 || i >= self.tabs.len() { return; }
        if i == self.tab { self.switch_tab(if i + 1 < self.tabs.len() { i + 1 } else { i - 1 }); }
        self.tabs.remove(i);
        if self.tab > i { self.tab -= 1; }
    }

    /// The keys for tabs, which work in a text field too.
    pub fn tab_keys(&mut self, ctx: &egui::Context) {
        let pressed = |m, k| ctx.input_mut(|i| i.consume_key(m, k));
        let (before, count) = (self.tab_id(), self.tabs.len());
        // With Shift first: Ctrl+Tab fits Ctrl+Shift+Tab too.
        let back = pressed(Modifiers::CTRL | Modifiers::SHIFT, Key::Tab) || pressed(Modifiers::CTRL, Key::PageUp);
        let on = pressed(Modifiers::CTRL, Key::Tab) || pressed(Modifiers::CTRL, Key::PageDown);
        if back { self.switch_tab((self.tab + count - 1) % count); }
        if on { self.switch_tab((self.tab + 1) % count); }
        if pressed(Modifiers::CTRL, Key::T) { self.open_tab(self.dir.clone(), true); }
        if pressed(Modifiers::CTRL, Key::W) { self.close_tab(self.tab); }
        if back || on || self.tab_id() != before {
            // The field of the old tab must not go on typing in the new one, and egui takes Tab as "next field".
            ctx.memory_mut(|m| {
                m.move_focus(FocusDirection::None);
                if let Some(id) = m.focused() { m.surrender_focus(id); }
            });
        }
    }

    pub fn tab_bar(&mut self, ui: &mut Ui) {
        let (mut go, mut close, mut new) = (None, None, false);
        let count = self.tabs.len();
        ui.spacing_mut().item_spacing.x = 2.0;
        ui.horizontal(|ui| {
            let width = ((ui.available_width() - 34.0) / count as f32 - 2.0).clamp(90.0, 200.0);
            egui::ScrollArea::horizontal().max_width(ui.available_width() - 34.0).scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden).show(ui, |ui| {
                for i in 0..count {
                    let open = i == self.tab;
                    let dir = if open { &self.dir } else { &self.tabs[i].dir };
                    let name = dir.file_name().map_or("/".into(), |n| n.to_string_lossy().into_owned());
                    let (rect, _) = ui.allocate_exact_size(vec2(width, 28.0), Sense::hover());
                    let id = ui.id().with(("tab", self.tabs[i].id));
                    let r = ui.interact(rect, id, Sense::click()).on_hover_text(dir.display().to_string());
                    let cross = Rect::from_center_size(pos2(rect.right() - 15.0, rect.center().y), vec2(18.0, 18.0));
                    let x = ui.interact(cross, id.with("close"), Sense::click());
                    let dir = dir.clone();
                    self.drop_here(r.interact_rect, &dir);
                    let v = ui.visuals();
                    if open {
                        ui.painter().rect_filled(rect, 4.0, v.widgets.inactive.weak_bg_fill);
                        ui.painter().hline(rect.x_range().shrink(4.0), rect.bottom() - 1.0, Stroke::new(2.0_f32, v.selection.bg_fill));
                    } else if r.hovered() || x.hovered() { ui.painter().rect_filled(rect, 4.0, v.widgets.noninteractive.bg_stroke.color.gamma_multiply(0.5)); }
                    let color = if open { v.strong_text_color() } else { v.text_color() };
                    let mut job = LayoutJob::simple(name, FontId::proportional(13.0), color, width - 38.0);
                    (job.wrap.max_rows, job.wrap.break_anywhere) = (1, true);
                    let text = ui.painter().layout_job(job);
                    ui.painter().galley(pos2(rect.left() + 10.0, rect.center().y - text.size().y / 2.0), text, color);
                    if open || r.hovered() || x.hovered() {
                        if x.hovered() { ui.painter().rect_filled(cross, 4.0, v.widgets.hovered.bg_fill); }
                        let (c, stroke) = (cross.center(), Stroke::new(1.5_f32, if x.hovered() { v.strong_text_color() } else { v.weak_text_color() }));
                        for d in [vec2(4.0, 4.0), vec2(4.0, -4.0)] { ui.painter().line_segment([c - d, c + d], stroke); }
                    }
                    if open && self.tab_seen != Some((self.tabs[i].id, count)) { r.scroll_to_me(Some(Align::Center)); self.tab_seen = Some((self.tabs[i].id, count)); }
                    if x.clicked() || r.clicked_by(PointerButton::Middle) || x.clicked_by(PointerButton::Middle) { close = Some(i); }
                    else if r.clicked() { go = Some(i); }
                }
            });
            let plus = [[(-0.8, 0.0), (0.8, 0.0)], [(0.0, -0.8), (0.0, 0.8)]];
            new = crate::menu::arrow(ui, true, false, "New Tab", &plus);
        });
        if let Some(i) = go { self.switch_tab(i); }
        if let Some(i) = close { self.close_tab(i); }
        if new { self.open_tab(self.dir.clone(), true); }
    }
}
