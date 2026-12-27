//! Copy, Cut and Paste, from the menus or with Ctrl+C, Ctrl+X and Ctrl+V. Paste never overwrites: a second a.txt becomes "a (2).txt".
//! Folders go with everything inside. A folder cannot be pasted into itself.
use crate::App;
use std::path::{Path, PathBuf};

/// Remembers the selected entries. cut: paste will move them.
pub fn copy(app: &mut App, cut: bool) {
    app.clipboard = app.selected.clone();
    app.clipboard_cut = cut;
    app.status = format!("{} {}", count(app.clipboard.len()), if cut { "cut" } else { "copied" });
}

/// Puts what copy() remembered into the folder that is open.
pub fn paste(app: &mut App) {
    let (sources, cut, dir) = (app.clipboard.clone(), app.clipboard_cut, app.dir.clone());
    if cut { app.clipboard.clear(); } // a copy can be pasted again, a move only once
    if !sources.is_empty() { bring(app, &sources, &dir, cut); }
}

/// Copies entries into a folder, or moves them, under names nothing has yet; and selects them where that folder is open.
pub fn bring(app: &mut App, sources: &[PathBuf], dir: &Path, cut: bool) {
    let (mut arrived, mut failed) = (vec![], vec![]);
    for source in sources {
        // Moving an entry into the folder it is already in would only make a second copy of it.
        if cut && source.parent() == Some(dir) { continue; }
        match place(source, dir, cut) {
            Ok(to) => arrived.push(to),
            Err(problem) => failed.push(format!("{}: {problem}", file_name(source))),
        }
    }
    app.reload();
    let select = |app: &mut App| if app.dir == dir && app.search.is_none() {
        app.selected = arrived.iter().filter(|p| p.symlink_metadata().is_ok()).cloned().collect();
        app.anchor = arrived.first().and_then(|first| app.entries.iter().position(|e| e.path == *first));
    };
    select(app);
    app.with_other(select);
    let verb = if cut { "Moved" } else { "Copied" };
    app.status = format!("{verb} {} into {}", count(arrived.len()), dir.display());
    if !failed.is_empty() { app.status += &format!("; {} failed: {}", count(failed.len()), failed.join("; ")); }
}

/// Puts one entry into `dir` under a free name, and says where it went. cut: it is moved, not copied.
fn place(source: &Path, dir: &Path, cut: bool) -> Result<PathBuf, String> {
    if source.symlink_metadata().is_err() { return Err("it is gone".into()); }
    if source.is_dir() && dir.starts_with(source) { return Err("a folder cannot go into itself".into()); }
    let to = free_name(dir, &file_name(source));
    put(source, &to, cut).map_err(|e| e.to_string())?;
    Ok(to)
}

/// Puts `source` at `to`, which nothing has yet. A folder brings everything inside; a link stays a link.
fn put(source: &Path, to: &Path, cut: bool) -> std::io::Result<()> {
    // rename also moves folders, and it is one step; when it cannot (another device) the entry is copied and the old one removed.
    if cut && std::fs::rename(source, to).is_ok() { return Ok(()); }
    if source.symlink_metadata().is_ok_and(|m| m.file_type().is_symlink()) {
        std::os::unix::fs::symlink(std::fs::read_link(source)?, to)?;
    } else if source.is_dir() {
        std::fs::create_dir_all(to)?;
        for item in std::fs::read_dir(source)? {
            let from = item?.path();
            put(&from, &to.join(file_name(&from)), cut)?;
        }
    } else {
        std::fs::copy(source, to)?;
    }
    if cut { std::fs::remove_file(source).or_else(|_| std::fs::remove_dir_all(source))?; }
    Ok(())
}

/// A name in `dir` that nothing has yet: when a.txt is taken, a (2).txt, then a (3).txt.
pub fn free_name(dir: &Path, name: &str) -> PathBuf {
    let (stem, end) = split(name);
    let mut n = 1;
    loop {
        let path = dir.join(if n == 1 { name.to_string() } else { format!("{stem} ({n}){end}") });
        if path.symlink_metadata().is_err() { return path; }
        n += 1;
    }
}

/// "notes.txt" -> ("notes", ".txt"). A name that is only an extension, such as ".bashrc", is numbered as a whole.
fn split(name: &str) -> (&str, &str) {
    match name.rfind('.') {
        Some(i) if i > 0 => (&name[..i], &name[i..]),
        _ => (name, ""),
    }
}

/// The name of an entry, or its whole path when it has none.
fn file_name(path: &Path) -> String {
    path.file_name().map_or_else(|| path.display().to_string(), |n| n.to_string_lossy().into_owned())
}

/// "1 item" or "3 items".
fn count(n: usize) -> String { format!("{n} {}", if n == 1 { "item" } else { "items" }) }
