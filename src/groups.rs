//! What can be a column, and groups: entries under headings such as "Yesterday" or "pdf file". The choice is kept in ~/.config/rivet-fm/view.json.
use crate::{App, Entry, details, list, parts::properties, programs};
use chrono::{Datelike, Days, NaiveDate};
use eframe::egui::{Popup, PopupCloseBehavior, Rect, Response, Ui, Vec2, pos2};
use serde_json::{Value, json};
use std::cmp::Ordering;
use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};

/// What the list can be sorted by. All but the name can be a column.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Sort { Name, Size, Type, Modified, Created, Owner, Permissions }

impl Sort {
    pub const ALL: [Sort; 7] = [Sort::Name, Sort::Size, Sort::Type, Sort::Modified, Sort::Created, Sort::Owner, Sort::Permissions];

    pub fn title(self, trash: bool) -> &'static str {
        match self { Sort::Name => "Name", Sort::Size => "Size", Sort::Type => "Type", Sort::Modified => if trash { "Deleted" } else { "Modified" }, Sort::Created => "Created", Sort::Owner => "Owner", Sort::Permissions => "Permissions" }
    }

    /// How wide its column is, and in a narrow pane.
    pub fn width(self) -> (f32, f32) {
        match self { Sort::Name => (0.0, 0.0), Sort::Size => (90.0, 72.0), Sort::Type => (110.0, 84.0), Sort::Modified | Sort::Created => (140.0, 116.0), Sort::Owner => (100.0, 80.0), Sort::Permissions => (136.0, 118.0) }
    }

    pub fn text(self, e: &Entry) -> String {
        match self {
            Sort::Name => e.name.clone(),
            Sort::Size => if e.is_dir { String::new() } else { list::human_size(e.size) },
            Sort::Type => kind(e),
            Sort::Modified => e.modified.clone(),
            Sort::Created => e.created.clone(),
            Sort::Owner => owner(e.uid),
            Sort::Permissions => details::mode_text(e.mode),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum By { Nothing, Type, Modified, Size, Name }

impl By {
    pub const ALL: [By; 5] = [By::Nothing, By::Type, By::Modified, By::Size, By::Name];

    pub fn title(self, trash: bool) -> &'static str {
        match self { By::Nothing => "None", By::Type => "Type", By::Modified => if trash { "Date Deleted" } else { "Date Modified" }, By::Size => "Size", By::Name => "First Letter" }
    }
}

/// A heading with the entries from `start` on. Without groups there is one, without a title.
#[derive(Clone, Debug, PartialEq)]
pub struct Group { pub title: String, pub start: usize, pub count: usize }

fn kind(e: &Entry) -> String { if e.is_dir { "Folder".into() } else { properties::file_type(e.name.as_ref()) } }

/// The name of a user, looked up once.
fn owner(uid: u32) -> String {
    static NAMES: LazyLock<Mutex<HashMap<u32, String>>> = LazyLock::new(Default::default);
    let Ok(mut names) = NAMES.lock() else { return uid.to_string() };
    names.entry(uid).or_insert_with(|| properties::user(uid)).clone()
}

/// The place of the group among the others, and its title.
fn group(by: By, e: &Entry, today: NaiveDate) -> (i64, String) {
    if e.is_dir && matches!(by, By::Type | By::Size) { return (-1, "Folders".into()); }
    match by {
        By::Nothing => (0, String::new()),
        By::Type => (0, kind(e)),
        By::Size => {
            const MB: u64 = 1 << 20;
            let (place, title) = match e.size { 0 => (5, "Empty"), s if s < MB => (4, "Under 1 MB"), s if s < 100 * MB => (3, "1 MB to 100 MB"), s if s < 1024 * MB => (2, "100 MB to 1 GB"), _ => (1, "Over 1 GB") };
            (place, title.into())
        }
        By::Name => match e.name.trim_start_matches('.').chars().next() {
            Some(c) if c.is_alphabetic() => (1, c.to_uppercase().collect()),
            Some(c) if c.is_numeric() => (0, "0 to 9".into()),
            _ => (2, "Other".into()),
        },
        By::Modified => {
            let Some(day) = e.modified.get(..10).and_then(|d| NaiveDate::parse_from_str(d, "%Y-%m-%d").ok()) else { return (i64::MAX, "No Date".into()) };
            let monday = today - Days::new(today.weekday().num_days_from_monday().into());
            let (place, title) = if day > today { (0, "After Today") }
                else if day == today { (1, "Today") }
                else if day == today - Days::new(1) { (2, "Yesterday") }
                else if day >= monday { (3, "Earlier This Week") }
                else if day >= monday - Days::new(7) { (4, "Last Week") }
                else if (day.year(), day.month()) == (today.year(), today.month()) { (5, "Earlier This Month") }
                else if day.year() >= today.year() - 1 { return (100 + 12 * (9999 - i64::from(day.year())) - i64::from(day.month()), day.format("%B %Y").to_string()); }
                else { return (200_000 - i64::from(day.year()), day.year().to_string()); };
            (place, title.into())
        }
    }
}

/// Sorts: by group, folders first, then as chosen, and by name what is the same in that. Tells the groups.
pub fn sort(entries: Vec<Entry>, by: By, sort: Sort, down: bool) -> (Vec<Entry>, Vec<Group>) {
    let today = chrono::Local::now().date_naive();
    let texts = matches!(sort, Sort::Type | Sort::Owner);
    let mut all: Vec<_> = entries.into_iter().map(|e| (group(by, &e, today), if texts { sort.text(&e) } else { String::new() }, e)).collect();
    all.sort_by(|((p, s), t, a), ((q, u), v, b)| {
        let order = match sort {
            Sort::Name => Ordering::Equal,
            Sort::Size => a.size.cmp(&b.size),
            Sort::Modified => a.modified.cmp(&b.modified),
            Sort::Created => a.created.cmp(&b.created),
            Sort::Permissions => (a.mode & 0o7777).cmp(&(b.mode & 0o7777)),
            Sort::Type | Sort::Owner => list::by_name(t, v),
        };
        let name = || list::by_name(&a.name, &b.name);
        let order = if sort == Sort::Name { name() } else { order };
        p.cmp(q).then_with(|| list::by_name(s, u)).then(b.is_dir.cmp(&a.is_dir)).then(if down { order.reverse() } else { order }).then_with(name)
    });
    let mut groups: Vec<Group> = vec![];
    for (i, ((_, title), _, _)) in all.iter().enumerate() {
        match groups.last_mut() { Some(g) if g.title == *title => g.count += 1, _ => groups.push(Group { title: title.clone(), start: i, count: 1 }) }
    }
    (all.into_iter().map(|(_, _, e)| e).collect(), groups)
}

/// The rows of the list: Err is the heading of a group, Ok an entry.
pub fn rows(groups: &[Group]) -> Vec<Result<usize, usize>> {
    groups.iter().enumerate().flat_map(|(n, g)| (!g.title.is_empty()).then_some(Err(n)).into_iter().chain((g.start..g.start + g.count).map(Ok))).collect()
}

/// The entry above or below in the icon view, where every group begins a new row. At the end it is the same one.
pub fn next_row(groups: &[Group], i: usize, columns: usize, down: bool) -> usize {
    let Some(n) = groups.iter().position(|g| (g.start..g.start + g.count).contains(&i)) else { return i };
    let (row, column, rows) = ((i - groups[n].start) / columns, (i - groups[n].start) % columns, |g: &Group| g.count.div_ceil(columns));
    let (n, row) = if down { if row + 1 < rows(&groups[n]) { (n, row + 1) } else if n + 1 < groups.len() { (n + 1, 0) } else { return i } }
        else if row > 0 { (n, row - 1) } else if n > 0 { (n - 1, rows(&groups[n - 1]) - 1) } else { return i };
    groups[n].start + (row * columns + column).min(groups[n].count - 1)
}

/// Where the icons are, seen from the start of the list.
pub struct Grid { cell: Vec2, columns: usize, groups: Vec<(Group, f32)>, pub height: f32 }

impl Grid {
    pub const HEAD: f32 = 32.0;

    pub fn new(groups: &[Group], columns: usize, cell: Vec2) -> Grid {
        let mut height = 0.0;
        let groups = groups.iter().map(|g| {
            if !g.title.is_empty() { height += Self::HEAD; }
            let top = height;
            height += g.count.div_ceil(columns) as f32 * cell.y;
            (g.clone(), top)
        }).collect();
        Grid { cell, columns, groups, height }
    }

    pub fn place(&self, i: usize) -> Rect {
        let Some((g, top)) = self.groups.iter().rev().find(|(g, _)| g.start <= i) else { return Rect::ZERO };
        let n = i - g.start;
        Rect::from_min_size(pos2((n % self.columns) as f32 * self.cell.x, top + (n / self.columns) as f32 * self.cell.y), self.cell)
    }

    /// The entries in the rows between two heights.
    pub fn between(&self, from: f32, to: f32) -> Vec<usize> {
        self.groups.iter().flat_map(|(g, top)| {
            let row = |y: f32| ((y - top) / self.cell.y).max(0.0) as usize * self.columns;
            let end = if to < *top { 0 } else { (row(to) + self.columns).min(g.count) };
            (row(from)..end).map(|n| g.start + n)
        }).collect()
    }

    /// The titles with the top of their line and the number of entries.
    pub fn titles(&self) -> impl Iterator<Item = (&str, f32, usize)> {
        self.groups.iter().filter(|(g, _)| !g.title.is_empty()).map(|(g, top)| (g.title.as_str(), top - Self::HEAD, g.count))
    }
}

fn file() -> std::path::PathBuf { programs::config_home().join("rivet-fm/view.json") }

fn saved() -> Value { std::fs::read_to_string(file()).ok().and_then(|t| serde_json::from_str(&t).ok()).filter(Value::is_object).unwrap_or_else(|| json!({})) }

/// The columns and the groups that were chosen the last time, and whether the folder tree was on.
pub fn chosen() -> (Vec<Sort>, By, bool) {
    let saved = saved();
    let columns = saved["columns"].as_array().map(|c| Sort::ALL.into_iter().skip(1).filter(|s| c.iter().any(|n| n == s.title(false))).collect());
    (columns.unwrap_or(vec![Sort::Size, Sort::Modified]), By::ALL.into_iter().find(|b| saved["groups"] == b.title(false)).unwrap_or(By::Nothing), saved["tree"] == true)
}

impl App {
    pub fn keep_view(&mut self) {
        let mut all = saved(); // with what else is in it
        all["columns"] = self.shown.iter().map(|s| s.title(false)).collect::<Vec<_>>().into();
        all["groups"] = self.group_by.title(false).into();
        all["tree"] = self.tree.on.into();
        if let Err(e) = programs::save(&file(), &format!("{all:#}\n")) { self.status = format!("Cannot keep the view: {e}"); }
    }

    pub fn column_items(&mut self, ui: &mut Ui) {
        let trash = self.in_trash();
        for column in Sort::ALL.into_iter().skip(1) {
            let mut on = self.shown.contains(&column);
            if !ui.checkbox(&mut on, column.title(trash)).changed() { continue; }
            self.shown = Sort::ALL.into_iter().filter(|c| if *c == column { on } else { self.shown.contains(c) }).collect();
            self.keep_view();
        }
    }

    /// With a right click on the head of the list. It stays open to choose several.
    pub fn column_menu(&mut self, r: &Response) {
        Popup::context_menu(r).close_behavior(PopupCloseBehavior::CloseOnClickOutside).show(|ui| self.column_items(ui));
    }

    pub fn group_items(&mut self, ui: &mut Ui) {
        let (old, trash) = (self.group_by, self.in_trash());
        for by in By::ALL { ui.radio_value(&mut self.group_by, by, by.title(trash)); }
        if self.group_by != old { self.keep_view(); self.scroll = true; self.reload(); }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(name: &str, is_dir: bool, size: u64, modified: &str) -> Entry {
        Entry { path: name.into(), name: name.into(), is_dir, size, modified: modified.into(), created: String::new(), uid: 0, mode: 0o644, link: None, from: None, hit: None }
    }

    #[test]
    fn dates() {
        let today = NaiveDate::from_ymd_opt(2027, 1, 14).unwrap(); // a Thursday
        let title = |d: &str| group(By::Modified, &entry("a", false, 0, d), today);
        let days = ["2027-01-15 00:00", "2027-01-14 09:00", "2027-01-13 23:59", "2027-01-11 00:00", "2027-01-10 12:00", "2027-01-03 12:00", "2026-12-31 08:00", "2026-01-01 08:00", "2025-12-31 08:00", "1970-01-01 00:00", ""];
        let titles = ["After Today", "Today", "Yesterday", "Earlier This Week", "Last Week", "Earlier This Month", "December 2026", "January 2026", "2025", "1970", "No Date"];
        for (d, t) in days.iter().zip(titles) { assert_eq!(title(d).1, t); }
        assert!(days.windows(2).all(|d| title(d[0]).0 < title(d[1]).0));
    }

    #[test]
    fn sorting() {
        let all = vec![entry("b.txt", false, 5, ""), entry("z.pdf", false, 9, ""), entry("dir", true, 0, ""), entry("a.TXT", false, 5, ""), entry("plain", false, 0, ""), entry("2.pdf", false, 1 << 30, "")];
        let names = |by, s, down| { let (e, g) = sort(all.clone(), by, s, down); (e.iter().map(|e| e.name.clone()).collect::<Vec<_>>().join(" "), g.iter().map(|g| format!("{}:{}+{}", g.title, g.start, g.count)).collect::<Vec<_>>().join(" ")) };
        assert_eq!(names(By::Nothing, Sort::Name, false), ("dir 2.pdf a.TXT b.txt plain z.pdf".into(), ":0+6".into()));
        assert_eq!(names(By::Nothing, Sort::Size, true).0, "dir 2.pdf z.pdf a.TXT b.txt plain");
        assert_eq!(names(By::Type, Sort::Name, true), ("dir plain z.pdf 2.pdf b.txt a.TXT".into(), "Folders:0+1 File:1+1 pdf file:2+2 txt file:4+2".into()));
        assert_eq!(names(By::Size, Sort::Name, false).1, "Folders:0+1 Over 1 GB:1+1 Under 1 MB:2+3 Empty:5+1");
        assert_eq!(names(By::Name, Sort::Name, false).1, "0 to 9:0+1 A:1+1 B:2+1 D:3+1 P:4+1 Z:5+1");
        assert_eq!(sort(vec![], By::Type, Sort::Name, false).1, []);
    }

    #[test]
    fn places() {
        let g = |t: &str, start, count| Group { title: t.into(), start, count };
        let two = [g("A", 0, 5), g("B", 5, 1), g("C", 6, 4)];
        assert_eq!(rows(&two[..2]), [Err(0), Ok(0), Ok(1), Ok(2), Ok(3), Ok(4), Err(1), Ok(5)]);
        assert_eq!(rows(&[g("", 0, 2)]), [Ok(0), Ok(1)]);
        let step = |i, down| next_row(&two, i, 3, down);
        assert_eq!([0, 2, 3, 4, 5, 6, 9].map(|i| step(i, true)), [3, 4, 5, 5, 6, 9, 9]);
        assert_eq!([0, 4, 5, 6, 8, 9].map(|i| step(i, false)), [0, 1, 3, 5, 5, 6]);
        let grid = Grid::new(&two, 3, Vec2::new(10.0, 100.0));
        assert_eq!((grid.height, grid.place(4).min, grid.place(5).min), (500.0 - 100.0 + 3.0 * Grid::HEAD + 100.0, pos2(10.0, 132.0), pos2(0.0, 264.0)));
        assert_eq!(grid.between(0.0, 40.0), [0, 1, 2]);
        assert_eq!(grid.between(140.0, 270.0), [3, 4, 5]);
        assert_eq!(grid.between(0.0, 9999.0).len(), 10);
    }
}
