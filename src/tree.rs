//! The folder tree, below the places in the left column when it is switched on: Home and the whole computer, level by level. It opens itself up to the open folder.
use crate::{App, home, list};
use eframe::egui::{self, Align2, FontId, Rect, RichText, ScrollArea, Sense, Stroke, Ui, pos2, vec2};
use std::collections::HashSet;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

const ROW: f32 = 24.0;
const STEP: f32 = 13.0; // from one level to the next

#[derive(Clone, Debug, PartialEq)]
struct Row { path: PathBuf, name: String, level: usize, opens: bool, open: bool }

#[derive(Default)]
pub struct Tree {
    pub on: bool,
    open: HashSet<(usize, PathBuf)>, // under which root: Home is in the computer too
    rows: Vec<Row>,
    fresh: bool, // rows are as on the disk
    seen: Option<PathBuf>, // the open folder that it was opened up to
}

/// The folders in a folder, links to folders too, each with whether there may be folders in it.
fn inside(dir: &Path, hidden: bool) -> Vec<(String, PathBuf, bool)> {
    let Ok(items) = std::fs::read_dir(dir) else { return vec![] };
    let mut all: Vec<_> = items.flatten().filter_map(|i| {
        let (kind, name) = (i.file_type().ok()?, i.file_name().to_string_lossy().into_owned());
        if !hidden && name.starts_with('.') || !kind.is_dir() && !kind.is_symlink() { return None; }
        let info = i.path().metadata().ok().filter(|m| m.is_dir())?;
        // A folder has a link for its name, one for itself and one for each folder in it; some drives do not count them and say 1.
        Some((name, i.path(), info.nlink() != 2))
    }).collect();
    all.sort_by(|a, b| list::by_name(&a.0, &b.0));
    all
}

impl Tree {
    pub fn new(on: bool) -> Tree { Tree { on, ..Default::default() } }

    pub fn look_again(&mut self) { self.fresh = false; }

    fn add(&mut self, root: usize, name: String, path: PathBuf, level: usize, opens: bool, hidden: bool) {
        let open = self.open.contains(&(root, path.clone()));
        let at = self.rows.len();
        self.rows.push(Row { path: path.clone(), name, level, opens, open });
        if !open { return; }
        let all = inside(&path, hidden);
        if all.is_empty() { self.rows[at].opens = false; }
        for (name, path, opens) in all { self.add(root, name, path, level + 1, opens, hidden); }
    }

    fn read(&mut self, home: &Path, hidden: bool) {
        self.rows.clear();
        self.add(0, "Home".into(), home.into(), 0, true, hidden);
        self.add(1, "Computer".into(), "/".into(), 0, true, hidden);
        self.fresh = true;
    }

    /// Opens everything above a folder, in Home when it is there.
    fn reveal(&mut self, dir: &Path, home: &Path) {
        let (root, top) = if dir.starts_with(home) { (0, home) } else { (1, Path::new("/")) };
        for above in dir.ancestors().skip(1).take_while(|a| a.starts_with(top)) { self.open.insert((root, above.into())); }
        self.fresh = false;
    }

    /// The row of a folder: the first, which is the one in Home.
    fn row(&self, dir: &Path) -> Option<usize> { self.rows.iter().position(|r| r.path == dir) }

    fn turn(&mut self, i: usize) {
        let Some(row) = self.rows.get(i) else { return };
        let root = usize::from(self.rows[..=i].iter().filter(|r| r.level == 0).count() == 2);
        let key = (root, row.path.clone());
        if !self.open.remove(&key) { self.open.insert(key); }
        self.fresh = false;
    }

    /// A folder has another place or name.
    pub fn follow(&mut self, old: &Path, new: &Path) {
        self.open = std::mem::take(&mut self.open).into_iter().map(|(root, p)| match p.strip_prefix(old) {
            Ok(rest) => (root, if rest.as_os_str().is_empty() { new.into() } else { new.join(rest) }),
            Err(_) => (root, p),
        }).collect();
        self.fresh = false;
    }
}

impl App {
    pub fn toggle_tree(&mut self) {
        self.tree.on = !self.tree.on;
        self.tree.seen = None;
        if !self.tree.on { self.watch.set_tree(vec![]); }
        self.keep_view();
    }

    /// Call it in the left column, before the rest of it is drawn.
    pub fn tree_panel(&mut self, ui: &mut Ui) {
        if !self.tree.on { return; }
        let height = ui.available_height();
        egui::TopBottomPanel::bottom("tree").resizable(true).default_height(height * 0.6).height_range(90.0..=(height - 90.0).max(90.0)).frame(egui::Frame::NONE).show_inside(ui, |ui| {
            ui.add_space(8.0);
            ui.label(RichText::new("FOLDERS").small().weak());
            self.tree(ui);
        });
    }

    fn tree(&mut self, ui: &mut Ui) {
        let home = home();
        let mut show = false;
        if self.watch.tree_changed() { self.tree.fresh = false; }
        if self.tree.seen.as_ref() != Some(&self.dir) {
            if self.dir.is_absolute() { self.tree.reveal(&self.dir, &home); show = true; }
            self.tree.seen = Some(self.dir.clone());
        }
        if !self.tree.fresh {
            // The kernel's own folders change all the time.
            let kernel = |p: &Path| ["/proc", "/sys", "/dev", "/run"].iter().any(|k| p.starts_with(k));
            self.watch.set_tree(self.tree.open.iter().map(|(_, p)| p.clone()).filter(|p| !kernel(p)).collect());
            self.tree.read(&home, self.show_hidden);
        }
        let mut area = ScrollArea::vertical().auto_shrink(false);
        if show && let Some(i) = self.tree.row(&self.dir) {
            // In the middle, unless it can be seen already.
            let id = ui.make_persistent_id("tree at");
            let old: f32 = ui.data(|d| d.get_temp(id)).unwrap_or(0.0);
            let (top, height) = (i as f32 * ROW, ui.available_height());
            if top < old || top + ROW > old + height { area = area.vertical_scroll_offset((top - height / 2.0).max(0.0)); }
        }
        let (mut go, mut tab, mut turn) = (None, None, None);
        let id = ui.make_persistent_id("tree at");
        ui.spacing_mut().item_spacing.y = 0.0;
        let shown = area.show_rows(ui, ROW, self.tree.rows.len(), |ui, range| for i in range {
            let Some(row) = self.tree.rows.get(i).cloned() else { continue };
            let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::click());
            self.drop_here(rect, &row.path);
            let left = rect.left() + 2.0 + row.level as f32 * STEP;
            let sign = Rect::from_min_size(pos2(left, rect.top()), vec2(16.0, ROW));
            let arrow = row.opens.then(|| ui.interact(sign, r.id.with("arrow"), Sense::click()));
            let v = ui.visuals();
            let here = row.path == self.dir;
            let bar = rect.shrink2(vec2(0.0, 1.0));
            if here { ui.painter().rect_filled(bar, 4.0, v.selection.bg_fill); }
            else if r.hovered() || arrow.as_ref().is_some_and(|a| a.hovered()) { ui.painter().rect_filled(bar, 4.0, v.widgets.hovered.weak_bg_fill); }
            if let Some(a) = &arrow {
                let (c, stroke) = (sign.center(), Stroke::new(1.5_f32, if a.hovered() || here { v.strong_text_color() } else { v.weak_text_color() }));
                let points = if row.open { [vec2(-4.0, -2.0), vec2(0.0, 2.0), vec2(4.0, -2.0)] } else { [vec2(-2.0, -4.0), vec2(2.0, 0.0), vec2(-2.0, 4.0)] };
                ui.painter().line_segment([c + points[0], c + points[1]], stroke);
                ui.painter().line_segment([c + points[1], c + points[2]], stroke);
            }
            list::draw_icon(ui, Rect::from_center_size(pos2(left + 25.0, rect.center().y), vec2(15.75, 14.0)), true);
            let color = if here { v.strong_text_color() } else { v.text_color() };
            let mut job = egui::text::LayoutJob::simple(row.name.clone(), FontId::proportional(13.0), color, (rect.right() - left - 40.0).max(10.0));
            (job.wrap.max_rows, job.wrap.break_anywhere) = (1, true);
            let text = ui.painter().layout_job(job);
            let cut = text.elided;
            ui.painter().galley(Align2::LEFT_CENTER.anchor_size(pos2(left + 37.0, rect.center().y), text.size()).min, text, color);
            if arrow.is_some_and(|a| a.clicked()) || r.double_clicked() && row.opens { turn = Some(i); }
            else if r.clicked() && !here { go = Some(row.path); }
            else if r.middle_clicked() { tab = Some(row.path); }
            if cut && self.can_hint() { r.on_hover_text(row.name); }
        });
        ui.data_mut(|d| d.insert_temp(id, shown.state.offset.y));
        if let Some(i) = turn { self.tree.turn(i); ui.ctx().request_repaint(); }
        if let Some(path) = tab { self.open_tab(path, false); }
        if let Some(path) = go { self.go(path); }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn levels() {
        let top = std::env::temp_dir().join(format!("rivet-tree-{}", std::process::id()));
        for d in ["b 10/x/deep", "b 2", ".hid"] { std::fs::create_dir_all(top.join(d)).unwrap(); }
        std::fs::write(top.join("file"), "").unwrap();
        std::os::unix::fs::symlink("b 2", top.join("link")).unwrap();
        std::os::unix::fs::symlink("gone", top.join("broken")).unwrap();
        let mut t = Tree::default();
        let names = |t: &mut Tree| { t.read(&top, false); t.rows.iter().take_while(|r| r.name != "Computer").map(|r| format!("{}{}", r.level, r.name)).collect::<Vec<_>>().join(",") };
        assert_eq!(names(&mut t), "0Home");
        t.reveal(&top.join("b 10/x"), &top);
        assert_eq!(names(&mut t), "0Home,1b 2,1b 10,2x,1link");
        assert_eq!((t.row(&top.join("b 10/x")), t.rows[2].open, t.rows[3].open), (Some(3), true, false));
        t.turn(3);
        assert_eq!(names(&mut t), "0Home,1b 2,1b 10,2x,3deep,1link");
        std::fs::rename(top.join("b 10"), top.join("a")).unwrap();
        t.follow(&top.join("b 10"), &top.join("a"));
        assert_eq!(names(&mut t), "0Home,1a,2x,3deep,1b 2,1link");
        t.turn(0);
        assert_eq!(names(&mut t), "0Home");
        // The same folder under Computer is opened apart from the one in Home.
        t.turn(1);
        t.read(&top, false);
        assert!(!t.rows[0].open && t.rows[1].open && t.rows.len() > 2);
        std::fs::remove_dir_all(top).unwrap();
    }
}
