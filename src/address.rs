//! Typing an address: a field in place of the steps of the address bar, with the folders that fit below it.
use crate::{App, home, list, trash_view::TRASH};
use eframe::egui::{self, Align, Area, Frame, Id, Key, Modifiers, Order, Rect, RichText, Ui, text::{CCursor, CCursorRange}, vec2};
use std::io::ErrorKind;
use std::path::{Component, Path, PathBuf};

const MOST: usize = 200; // folders below the field

pub struct Typed {
    text: String,
    old: String,    // what it started with
    fresh: bool,    // the field still has to get the focus
    end: bool,      // the text was filled in: the cursor goes behind it
    fits: Vec<String>, // what the text can become
    at: Option<usize>, // the one that the arrow keys are on
    moved: bool,    // and it has to be brought into view
    folder: Option<(PathBuf, Vec<String>)>, // the last folder that was read, with the folders in it
    error: String,
}

/// The address in a text: a path, also with ~, from the open folder on or as file://. None for an empty text.
fn meant(text: &str, dir: &Path) -> Option<PathBuf> {
    let text = text.trim_matches(['\r', '\n']);
    let (text, bare) = (if text.starts_with(' ') || text.ends_with(' ') { text.trim() } else { text }, text.trim());
    let text = ['"', '\''].iter().find_map(|q| bare.strip_prefix(*q)?.strip_suffix(*q)).unwrap_or(text);
    if text.is_empty() { return None; }
    if text == TRASH && !dir.join(text).is_dir() { return Some(TRASH.into()); }
    let path = if let Some(rest) = text.strip_prefix("file://") { decoded(&rest[rest.find('/')?..]) }
        else if text == "~" { home() }
        else if let Some(rest) = text.strip_prefix("~/") { home().join(rest.trim_start_matches('/')) }
        else if dir.is_absolute() { dir.join(text) } else { home().join(text) };
    // Up from a link means up from where it leads, as everywhere else.
    if path.components().any(|c| c == Component::ParentDir) && let Ok(real) = path.canonicalize() { return Some(real); }
    Some(path.components().collect())
}

/// %20 and the like.
fn decoded(text: &str) -> PathBuf {
    use std::os::unix::ffi::OsStringExt;
    let (b, mut out, mut i) = (text.as_bytes(), vec![], 0);
    while i < b.len() {
        let code = if b[i] == b'%' { b.get(i + 1..i + 3).filter(|h| h.iter().all(u8::is_ascii_hexdigit)).and_then(|h| u8::from_str_radix(std::str::from_utf8(h).ok()?, 16).ok()) } else { None };
        out.push(code.unwrap_or(b[i]));
        i += if code.is_some() { 3 } else { 1 };
    }
    std::ffi::OsString::from_vec(out).into()
}

/// The folders in a folder, links to folders too, sorted.
fn folders(dir: &Path) -> Vec<String> {
    let Ok(items) = std::fs::read_dir(dir) else { return vec![] };
    let mut names: Vec<String> = items.flatten().filter(|i| i.file_type().is_ok_and(|t| t.is_dir() || t.is_symlink() && i.path().is_dir())).filter_map(|i| i.file_name().into_string().ok()).collect();
    names.sort_by(|a, b| list::by_name(a, b));
    names
}

/// The start that all of them have, whatever the capitals; spelled as in the first.
fn common(names: &[&str]) -> String {
    let Some((first, rest)) = names.split_first() else { return String::new() };
    let same = |i: usize, c: char| rest.iter().all(|n| n.chars().nth(i).is_some_and(|d| d.to_lowercase().eq(c.to_lowercase())));
    first.chars().enumerate().take_while(|(i, c)| same(*i, *c)).map(|(_, c)| c).collect()
}

impl Typed {
    /// Looks up the folders that begin with what is behind the last slash.
    fn look(&mut self, dir: &Path, hidden: bool) {
        (self.fits, self.at) = (vec![], None);
        self.error.clear();
        let text = self.text.trim_start();
        if text.is_empty() || text.starts_with(['"', '\'']) || text.starts_with("file:") { return; }
        let (before, name) = text.rfind('/').map_or(("", text), |i| text.split_at(i + 1));
        let Some(folder) = (if before.is_empty() { Some(if dir.is_absolute() { dir.to_path_buf() } else { home() }) } else { meant(before, dir) }) else { return };
        if self.folder.as_ref().is_none_or(|(f, _)| *f != folder) { let names = folders(&folder); self.folder = Some((folder, names)); }
        let low = name.to_lowercase();
        let names = self.folder.iter().flat_map(|(_, names)| names);
        self.fits = names.filter(|n| n.to_lowercase().starts_with(&low) && (hidden || name.starts_with('.') || !n.starts_with('.'))).take(MOST).map(|n| format!("{before}{n}")).collect();
    }

    /// Tab: fills in as much as is certain; when that is nothing new, goes to the next one in the list.
    fn complete(&mut self, dir: &Path, hidden: bool) {
        if self.fits.is_empty() { self.look(dir, hidden); }
        let one = self.at.or(if self.fits.len() == 1 { Some(0) } else { None }).and_then(|i| self.fits.get(i));
        let text = match one { Some(fit) => format!("{fit}/"), None => common(&self.fits.iter().map(String::as_str).collect::<Vec<_>>()) };
        if text.chars().count() > self.text.trim_start().chars().count() { (self.text, self.end) = (text, true); self.look(dir, hidden); }
        else { self.next(true); }
    }

    fn next(&mut self, down: bool) {
        let Some(last) = self.fits.len().checked_sub(1) else { return };
        self.at = Some(match self.at { None => if down { 0 } else { last }, Some(i) if down => if i == last { 0 } else { i + 1 }, Some(i) => i.checked_sub(1).unwrap_or(last) });
        self.moved = true;
    }
}

impl App {
    pub fn type_address(&mut self) {
        let text = if self.in_trash() { String::new() } else { self.dir.display().to_string() };
        self.typed = Some(Typed { old: text.clone(), text, fresh: true, end: false, fits: vec![], at: None, moved: false, folder: None, error: String::new() });
    }

    /// Goes to a typed address: into a folder, or to a file in its folder. Otherwise says why not.
    fn go_typed(&mut self, text: &str) -> Result<(), String> {
        let Some(path) = meant(text, &self.dir) else { return Ok(()) };
        if path == self.dir { return Ok(()); }
        if path == Path::new(TRASH) { self.go(path); return Ok(()); }
        let why = |e: std::io::Error| match e.kind() {
            ErrorKind::NotFound | ErrorKind::NotADirectory => format!("There is no {}", path.display()),
            ErrorKind::PermissionDenied => format!("No permission to open {}", path.display()),
            _ => format!("Cannot open {}: {e}", path.display()),
        };
        if path.metadata().or_else(|e| path.symlink_metadata().map_err(|_| e)).map_err(why)?.is_dir() {
            std::fs::read_dir(&path).map_err(why)?;
            self.go(path);
        } else if let Some(folder) = path.parent() {
            if folder != self.dir || self.search.is_some() { self.go(folder.to_path_buf()); }
            if !self.show_hidden && path.file_name().is_some_and(|n| n.to_string_lossy().starts_with('.')) { self.show_hidden = true; self.reload(); }
            if !self.filter.is_empty() { self.filter.clear(); self.reload(); }
            self.select(&path);
        }
        Ok(())
    }

    /// The field, in place of the steps.
    pub fn address_field(&mut self, ui: &mut Ui) {
        let Some(mut t) = self.typed.take() else { return };
        let id = Id::new("address field");
        let (mut tab, mut up, mut down) = (false, false, false);
        if ui.memory(|m| m.has_focus(id)) {
            ui.input_mut(|i| {
                tab = i.consume_key(Modifiers::NONE, Key::Tab);
                up = i.consume_key(Modifiers::NONE, Key::ArrowUp);
                down = i.consume_key(Modifiers::NONE, Key::ArrowDown);
            });
        }
        if tab { t.complete(&self.dir, self.show_hidden); }
        if up || down { if t.fits.is_empty() { t.look(&self.dir, self.show_hidden); } t.next(down); }
        let field = egui::TextEdit::singleline(&mut t.text).id(id).hint_text("Folder address").lock_focus(true).desired_width(f32::INFINITY).margin(vec2(8.0, 6.0)).show(ui);
        if t.fresh || t.end {
            let (r, mut state, last) = (&field.response, field.state.clone(), CCursor::new(t.text.chars().count()));
            r.request_focus();
            state.cursor.set_char_range(Some(CCursorRange::two(if t.fresh { CCursor::new(0) } else { last }, last)));
            state.store(ui.ctx(), id);
            (t.fresh, t.end) = (false, false);
            ui.ctx().request_repaint();
        }
        let r = field.response;
        if r.changed() { t.look(&self.dir, self.show_hidden); }
        let (area, clicked) = self.below(ui, &mut t, r.rect);
        let enter = r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
        if let Some(text) = clicked.or_else(|| enter.then(|| t.at.and_then(|i| t.fits.get(i)).unwrap_or(&t.text).clone())) {
            // An unchanged address may have letters that a text cannot hold.
            if text == t.old { return; }
            match self.go_typed(&text) {
                Ok(()) => return,
                Err(e) => { (t.fits, t.at, t.error) = (vec![], None, e); r.request_focus(); }
            }
        } else if r.lost_focus() {
            // A press on the list is on its way to a click.
            let on_list = ui.input(|i| !i.key_pressed(Key::Escape) && i.pointer.interact_pos().is_some_and(|p| area.is_some_and(|a| a.contains(p))));
            if !on_list { return; }
            r.request_focus();
        }
        self.typed = Some(t);
    }

    /// The folders that fit, or what is wrong. Returns where it is and the one that was clicked.
    fn below(&self, ui: &Ui, t: &mut Typed, field: Rect) -> (Option<Rect>, Option<String>) {
        if t.fits.is_empty() && t.error.is_empty() { return (None, None); }
        let mut clicked = None;
        let shown = Area::new(Id::new("address list")).order(Order::Foreground).fixed_pos(field.left_bottom() + vec2(0.0, 4.0)).constrain(false).show(ui.ctx(), |ui| {
            Frame::popup(ui.style()).show(ui, |ui| {
                ui.set_width(field.width() - 14.0);
                if !t.error.is_empty() { ui.label(RichText::new(&t.error).color(ui.visuals().error_fg_color)); return; }
                egui::ScrollArea::vertical().max_height(260.0).min_scrolled_height(260.0).show(ui, |ui| ui.with_layout(egui::Layout::top_down_justified(Align::Min), |ui| {
                    for (i, fit) in t.fits.iter().enumerate() {
                        let name = &fit[fit.rfind('/').map_or(0, |i| i + 1)..];
                        let r = ui.add(egui::Button::selectable(t.at == Some(i), name).truncate());
                        if t.moved && t.at == Some(i) { r.scroll_to_me(None); }
                        if r.clicked() { clicked = Some(fit.clone()); }
                    }
                }));
            });
        });
        t.moved = false;
        (Some(shown.response.rect), clicked)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses() {
        let at = |text: &str| meant(text, Path::new("/usr/lib")).map(|p| p.display().to_string());
        let is = |text: &str, path: &str| assert_eq!(at(text).as_deref(), Some(path), "{text}");
        is("/etc", "/etc");
        is(" /etc/ \n", "/etc");
        is("/usr//share/./doc/", "/usr/share/doc");
        is("nothing here", "/usr/lib/nothing here");
        is("'/tmp/a b'", "/tmp/a b");
        is("file:///tmp/a%20b%C3%A4%zz", "/tmp/a bä%zz");
        is("file://localhost/tmp", "/tmp");
        is("/", "/");
        is("..", "/usr");
        is("/usr/../etc", "/etc");
        is("Trash", "Trash");
        assert_eq!(meant("~/x", Path::new("/")).unwrap(), home().join("x"));
        assert_eq!(meant("x", Path::new(TRASH)).unwrap(), home().join("x"));
        assert!(at("  ").is_none() && at("").is_none() && at("file://x").is_none());
    }

    #[test]
    fn filling_in() {
        assert_eq!(common(&["Documents", "docs", "DOCK"]), "Doc");
        assert_eq!(common(&["Äb", "äc"]), "Ä");
        assert_eq!(common(&["a"]), "a");
        assert_eq!(common(&[]), "");
        let dir = std::env::temp_dir().join(format!("rivet-address-{}", std::process::id()));
        for d in ["Pumps 2", "Pumps 10", "pictures", ".hid"] { std::fs::create_dir_all(dir.join(d)).unwrap(); }
        std::fs::write(dir.join("plan.txt"), "").unwrap();
        std::os::unix::fs::symlink("pictures", dir.join("plink")).unwrap();
        let mut t = Typed { text: "p".into(), old: String::new(), fresh: false, end: false, fits: vec![], at: None, moved: false, folder: None, error: String::new() };
        t.look(&dir, false);
        assert_eq!(t.fits, ["pictures", "plink", "Pumps 2", "Pumps 10"]);
        t.text = "pu".into();
        t.look(&dir, false);
        t.complete(&dir, false);
        assert_eq!((t.text.as_str(), t.at), ("Pumps ", None));
        t.complete(&dir, false);
        assert_eq!(t.at, Some(0));
        t.complete(&dir, false);
        assert_eq!((t.text.as_str(), t.fits.len()), ("Pumps 2/", 0));
        t.text = format!("{}/.", dir.display());
        t.look(Path::new("/"), false);
        assert_eq!(t.fits, [format!("{}/.hid", dir.display())]);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
