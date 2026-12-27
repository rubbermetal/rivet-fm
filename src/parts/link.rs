//! Create Link, and Link Here after dragging: a symbolic link with the whole path, so that it still leads there when the link itself is moved.
use super::transfer::{count, file_name, free_name};
use crate::App;
use std::io;
use std::path::{Path, PathBuf};

/// Beside each selected entry.
pub fn open(app: &mut App) {
    let all = app.selected.iter().filter_map(|p| Some((p.clone(), p.parent()?.to_path_buf()))).collect();
    make(app, all);
}

/// In the folder where they were let go.
pub fn here(app: &mut App, sources: &[PathBuf], dir: &Path) { make(app, sources.iter().map(|s| (s.clone(), dir.to_path_buf())).collect()); }

fn make(app: &mut App, all: Vec<(PathBuf, PathBuf)>) {
    let (mut made, mut failed) = (vec![], vec![]);
    for (source, dir) in &all {
        match link(source, dir) { Ok(to) => made.push(to), Err(why) => failed.push(format!("{}: {why}", file_name(source))) }
    }
    app.reload();
    let select = |app: &mut App| {
        let here: Vec<PathBuf> = made.iter().filter(|p| app.search.is_none() && p.parent() == Some(&app.dir)).cloned().collect();
        if let Some(first) = here.first() { app.select(first); app.selected = here; }
    };
    select(app);
    app.with_other(select);
    app.status = match &made[..] {
        [] => "No link was created".into(),
        [one] => format!("Created the link {} in {}", file_name(one), one.parent().unwrap_or(Path::new("/")).display()),
        many => format!("Created {} links", many.len()),
    };
    if let Some(first) = failed.first() { app.status += &format!("; {} failed: {first}", count(failed.len())); }
}

fn link(source: &Path, dir: &Path) -> Result<PathBuf, String> {
    source.symlink_metadata().map_err(|_| "it is gone")?;
    let source = std::path::absolute(source).map_err(|e| e.to_string())?;
    // In its own folder the name is taken.
    let name = if source.parent() == Some(dir) { format!("Link to {}", file_name(&source)) } else { file_name(&source) };
    loop {
        let to = free_name(dir, &name);
        match std::os::unix::fs::symlink(&source, &to) {
            Ok(()) => return Ok(to),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue, // since a moment ago
            Err(e) if e.raw_os_error() == Some(libc::EPERM) => return Err("this drive cannot hold links".into()),
            Err(e) if e.kind() == io::ErrorKind::InvalidFilename => return Err("the name is too long for a link beside it".into()),
            Err(e) => return Err(e.to_string()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn links() {
        let dir = std::env::temp_dir().join(format!("rivet-link-{}", std::process::id()));
        fs::create_dir_all(dir.join("sub/in")).unwrap();
        fs::write(dir.join("a.txt"), "a").unwrap();
        let beside = link(&dir.join("a.txt"), &dir).unwrap();
        assert_eq!((beside.clone(), link(&dir.join("a.txt"), &dir).unwrap()), (dir.join("Link to a.txt"), dir.join("Link to a (2).txt")));
        // It leads there from any other place too.
        fs::rename(&beside, dir.join("sub/moved")).unwrap();
        assert_eq!(fs::read_to_string(dir.join("sub/moved")).unwrap(), "a");
        assert_eq!(link(&dir.join("a.txt"), &dir.join("sub")).unwrap(), dir.join("sub/a.txt"));
        assert!(link(&dir.join("sub"), &dir.join("sub/in")).unwrap().join("moved").exists());
        assert!(link(&dir.join("gone"), &dir).is_err());
        let long = dir.join("n".repeat(250));
        fs::write(&long, "").unwrap();
        assert!(link(&long, &dir).unwrap_err().contains("too long"));
        fs::remove_dir_all(dir).unwrap();
    }
}
