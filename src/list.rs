//! The file list with its columns; selecting with clicks and keys, for the icon view too. The right-click menus are in menu.rs.
use crate::{App, Entry, Sort, groups};
use eframe::egui::{self, Color32, Key, Rect, RichText, Sense, vec2};
use egui_extras::{Column, TableBuilder};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

const ROW: f32 = 30.0; // from one row to the next

pub fn entry(path: &Path) -> Option<Entry> {
    let info = path.metadata().or_else(|_| path.symlink_metadata()).ok()?;
    let time = |t: std::io::Result<std::time::SystemTime>| t.map(|t| chrono::DateTime::<chrono::Local>::from(t).format("%Y-%m-%d %H:%M").to_string()).unwrap_or_default();
    Some(Entry { name: path.file_name()?.to_string_lossy().into_owned(), path: path.to_path_buf(), is_dir: info.is_dir(), size: if info.is_dir() { 0 } else { info.len() }, modified: time(info.modified()), created: time(info.created()), uid: info.uid(), mode: info.mode(), link: path.is_symlink().then(|| path.exists()), from: None, hit: None })
}

/// 1536 -> "1.5 KB"
pub fn human_size(bytes: u64) -> String {
    let (mut size, mut unit) = (bytes as f64, 0);
    while size >= 1024.0 && unit < 4 { size /= 1024.0; unit += 1; }
    if unit == 0 { format!("{bytes} B") } else { format!("{size:.1} {}", ["", "KB", "MB", "GB", "TB"][unit]) }
}

/// A folder or a sheet of paper in the middle of `place`, which is 18 x 16 or a multiple of it.
pub fn draw_icon(ui: &egui::Ui, place: egui::Rect, is_dir: bool) {
    let k = place.width() / 18.0;
    let r = egui::Rect::from_center_size(place.center(), k * if is_dir { vec2(16.0, 11.0) } else { vec2(10.0, 13.0) });
    let color = if is_dir { Color32::from_rgb(92, 155, 224) } else { Color32::from_gray(150) };
    ui.painter().rect_filled(r, 1.0 + k, color);
    if is_dir { ui.painter().rect_filled(egui::Rect::from_min_size(r.min - k * vec2(0.0, 2.0), k * vec2(7.0, 4.0)), k, color); }
}

/// The sign of a link, in the lower left corner of `icon`; red when it leads nowhere.
pub fn draw_link(ui: &egui::Ui, icon: Rect, whole: bool) {
    let side = (icon.height() * 0.3).max(9.0);
    let r = Rect::from_min_size(icon.left_bottom() - vec2(1.0, side - 1.0), vec2(side, side));
    ui.painter().rect_filled(r, 2.0, if whole { Color32::from_gray(235) } else { Color32::from_rgb(235, 110, 110) });
    let at = |x: f32, y: f32| r.min + side * vec2(x, y);
    let stroke = egui::Stroke::new((side * 0.12).max(1.2), Color32::from_gray(25));
    for (a, b) in [((0.25, 0.75), (0.72, 0.28)), ((0.36, 0.26), (0.74, 0.26)), ((0.74, 0.26), (0.74, 0.64))] { ui.painter().line_segment([at(a.0, a.1), at(b.0, b.1)], stroke); }
}

impl App {
    pub fn list(&mut self, ui: &mut egui::Ui) {
        let entries = self.entries.clone();
        let (mut opened, mut sort) = (None, None);
        self.empty_space(ui);
        (self.columns, self.page) = (1, ((ui.available_height() - 30.0) / 30.0).max(1.0) as usize);
        // A narrow pane has no room for everything.
        let width = ui.available_width();
        let wide = width - self.shown.iter().map(|c| c.width().0 + 6.0).sum::<f32>() >= 200.0;
        let mut left = width - 150.0;
        let columns: Vec<(Sort, f32)> = self.shown.iter().map(|c| (*c, if wide { c.width().0 } else { c.width().1 })).filter(|(_, w)| { let fits = left >= w + 6.0; if fits { left -= w + 6.0; } fits }).collect();
        let rows = groups::rows(&self.groups);
        let mut area = ui.available_rect_before_wrap();
        area.min.y += ROW; // the header
        self.sweep_scroll(ui, area);
        let mut origin = area.min;
        let mut table = TableBuilder::new(ui).drag_to_scroll(false).id_salt(self.shown.iter().map(|c| *c as u8).collect::<Vec<_>>());
        if self.scroll && let Some(i) = self.cursor { table = table.scroll_to_row(rows.iter().position(|r| *r == Ok(i)).unwrap_or(0), None); }
        self.scroll = false;
        let mut table = table.striped(true).sense(Sense::click_and_drag()).auto_shrink(false).cell_layout(egui::Layout::left_to_right(egui::Align::Center))
            .column(Column::remainder().at_least(100.0).clip(true));
        for (_, width) in &columns { table = table.column(Column::exact(*width).clip(true)); }
        table.header(26.0, |mut header| {
                for by in [Sort::Name].into_iter().chain(columns.iter().map(|c| c.0)) {
                    let title = by.title(self.in_trash());
                    let (_, cell) = header.col(|ui| {
                        let mark = if self.sort != by { "" } else if self.descending { "  v" } else { "  ^" };
                        let r = ui.add(egui::Button::new(RichText::new(format!("{title}{mark}")).strong()).frame(false));
                        if r.clicked() { sort = Some(by); }
                        self.column_menu(&r);
                    });
                    self.column_menu(&cell);
                }
            })
            .body(|body| body.rows(26.0, rows.len(), |mut row| {
                let n = row.index();
                let i = match rows[n] {
                    Ok(i) => i,
                    Err(g) => {
                        row.set_hovered(false);
                        row.col(|ui| {
                            origin.y = ui.max_rect().top() - n as f32 * ROW;
                            // The panes swap their groups with the entries: this one may be gone.
                            if let Some(g) = self.groups.get(g) { ui.label(RichText::new(&g.title).strong()); ui.label(RichText::new(g.count.to_string()).weak()); }
                        });
                        for _ in &columns { row.col(|_| {}); }
                        return self.blank(&row.response());
                    }
                };
                let e = &entries[i];
                row.set_selected(self.selected.contains(&e.path));
                let mut name = Rect::NOTHING;
                row.col(|ui| {
                    origin.y = ui.max_rect().top() - n as f32 * ROW;
                    let (r, _) = ui.allocate_exact_size(vec2(24.0, 22.0), Sense::hover());
                    self.draw_entry(ui, r, egui::Rect::from_center_size(r.center(), vec2(18.0, 16.0)), e);
                    name = r.union(ui.label(&e.name).rect);
                    if let Some(place) = self.found_in(e).filter(|p| !p.is_empty()) { ui.label(RichText::new(place).weak()); }
                    if let Some(hit) = &e.hit { ui.add_space(8.0); ui.add(egui::Label::new(RichText::new(hit).size(12.0).weak()).truncate()); }
                });
                for (column, _) in &columns { row.col(|ui| { ui.label(column.text(e)); }); }
                self.clicks(&row.response(), i, name, &mut opened);
            }));
        self.sweep_over(ui, area, origin, |b| (((b.top() + 4.0) / ROW).max(0.0) as usize..rows.len()).take_while(|n| *n as f32 * ROW <= b.bottom()).filter_map(|n| rows[n].ok()).collect());
        if let Some(by) = sort {
            self.descending = self.sort == by && !self.descending;
            self.sort = by;
            self.reload();
        }
        if let Some(path) = opened { self.open_entry(path); }
    }

    /// The clicks that miss the entries. Call it before the entries are drawn.
    pub fn empty_space(&mut self, ui: &mut egui::Ui) {
        let space = ui.interact(ui.available_rect_before_wrap(), ui.id().with("space"), Sense::click_and_drag());
        self.blank(&space);
    }

    /// A place without an entry.
    fn blank(&mut self, r: &egui::Response) {
        if r.clicked() || r.secondary_clicked() { self.selected.clear(); }
        if r.drag_started_by(egui::PointerButton::Primary) { self.start_sweep(&r.ctx); }
        r.context_menu(|ui| self.folder_menu(ui));
    }

    /// The clicks on entry i. `opened` gets its path when it is to be opened. A drag from `name`, the icon and the name, takes the entry along;
    /// from beside it, it draws a box, unless the entry is selected.
    pub fn clicks(&mut self, r: &egui::Response, i: usize, name: Rect, opened: &mut Option<PathBuf>) {
        // A menu can change the folder or the tab while the old list is still being drawn.
        let Some((path, is_dir)) = self.entries.get(i).map(|e| (e.path.clone(), e.is_dir)) else { return };
        if is_dir { self.drop_here(r.interact_rect, &path); }
        if r.drag_started_by(egui::PointerButton::Primary) {
            let (marked, on_name) = (self.selected.contains(&path), r.ctx.input(|i| i.pointer.press_origin()).is_some_and(|p| name.contains(p)));
            if !marked && on_name { self.mark(i, Default::default()); }
            if marked || on_name { self.start_drag(&r.ctx); } else { self.start_sweep(&r.ctx); }
        }
        if r.clicked() { self.mark(i, r.ctx.input(|i| i.modifiers)); }
        if r.secondary_clicked() { self.fitting = None; }
        if r.secondary_clicked() && !self.selected.contains(&path) { self.mark(i, Default::default()); }
        if r.double_clicked() { *opened = Some(path.clone()); }
        if r.middle_clicked() && is_dir { self.open_tab(path.clone(), false); }
        r.context_menu(|ui| {
            if self.entry_menu(ui) { *opened = Some(path); }
        });
    }

    /// The arrow keys, Home, End, Page Up and Page Down; with Shift they extend the selection.
    pub fn move_keys(&mut self, ctx: &egui::Context) {
        let Some(last) = self.entries.len().checked_sub(1) else { return };
        let (columns, page) = (self.columns, self.page);
        let mut moves = vec![(Key::ArrowUp, columns, false), (Key::ArrowDown, columns, true), (Key::Home, last, false), (Key::End, last, true), (Key::PageUp, page, false), (Key::PageDown, page, true)];
        if self.icon_view { moves.extend([(Key::ArrowLeft, 1, false), (Key::ArrowRight, 1, true)]); }
        let shift = ctx.input(|i| i.modifiers.shift);
        for (key, by, down) in moves {
            if !ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, key)) { continue; }
            let to = match self.cursor {
                None => if key == Key::End { last } else { 0 },
                Some(i) if self.icon_view && matches!(key, Key::ArrowUp | Key::ArrowDown) => groups::next_row(&self.groups, i, columns, down),
                Some(i) => if down { (i + by).min(last) } else { i.saturating_sub(by) },
            };
            self.mark(to, if shift { egui::Modifiers::SHIFT } else { egui::Modifiers::NONE });
            self.scroll = true;
        }
    }

    pub fn mark(&mut self, i: usize, keys: egui::Modifiers) {
        let Some(path) = self.entries.get(i).map(|e| e.path.clone()) else { return };
        self.cursor = Some(i);
        if keys.shift {
            let from = *self.anchor.get_or_insert(i);
            let from = from.min(self.entries.len() - 1);
            self.selected = self.entries[from.min(i)..=from.max(i)].iter().map(|e| e.path.clone()).collect();
            return;
        }
        self.anchor = Some(i);
        if !keys.command { self.selected = vec![path]; }
        else if self.selected.contains(&path) { self.selected.retain(|p| *p != path); }
        else { self.selected.push(path); }
    }
}

/// The order of two names: capitals do not count, and numbers go by their value, so "IMG_2" comes before "IMG_10".
pub fn by_name(a: &str, b: &str) -> std::cmp::Ordering {
    let (low_a, low_b) = (a.to_lowercase(), b.to_lowercase());
    let (mut x, mut y) = (low_a.as_str(), low_b.as_str());
    loop {
        let number = |s: &str| s.len() - s.trim_start_matches(|c: char| c.is_ascii_digit()).len();
        let (n, m) = (number(x), number(y));
        let order = if n > 0 && m > 0 {
            let (p, q) = (x[..n].trim_start_matches('0'), y[..m].trim_start_matches('0'));
            (x, y) = (&x[n..], &y[m..]);
            p.len().cmp(&q.len()).then_with(|| p.cmp(q))
        } else {
            let (mut p, mut q) = (x.chars(), y.chars());
            let (c, d) = (p.next(), q.next());
            if c.is_none() && d.is_none() { return a.cmp(b); }
            (x, y) = (p.as_str(), q.as_str());
            c.cmp(&d)
        };
        if order.is_ne() { return order; }
    }
}

#[cfg(test)]
mod tests {
    use super::by_name;

    #[test]
    fn numbers_go_by_their_value() {
        let right = ["", "1", "01", "2 b", "10 a", "99999999999999999999998", "99999999999999999999999", "a", "a 1.txt", "A 2.txt", "a 10.txt", "a.txt", "b", "é 2", "é 10"];
        for (i, a) in right.iter().enumerate() { for (j, b) in right.iter().enumerate() {
            if (*a, *b) != ("1", "01") && (*a, *b) != ("01", "1") { assert_eq!(by_name(a, b), i.cmp(&j), "{a:?} {b:?}"); }
        } }
        assert!(by_name("1", "01").is_ne() && by_name("1", "01") == by_name("01", "1").reverse());
    }
}
