//! Compress: packs the selected entries into one archive in the open folder, in the background. It gets its name only when it is complete.
use super::{Part, name_problem, open_dialog, transfer::{count, file_name, free_name, measure, split}};
use crate::{App, jobs::{Job, Kind, Outcome, Progress}};
use eframe::egui::{self, Key, RichText};
use flate2::{Compression, write::GzEncoder};
use std::fs::{self, File, Metadata};
use std::io::{self, BufWriter, Read, Write};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering::Relaxed;
use zip::{CompressionMethod, DateTime, ZipWriter, write::SimpleFileOptions};

#[derive(Clone, Copy, PartialEq, Default, Debug)]
pub enum Format { #[default] Zip, TarGz }

impl Format {
    fn end(self) -> &'static str { match self { Format::Zip => ".zip", Format::TarGz => ".tar.gz" } }
}

/// Files of these kinds are packed already: a zip takes them as they are.
const PACKED: [&str; 27] = ["zip", "gz", "tgz", "xz", "bz2", "zst", "7z", "rar", "jpg", "jpeg", "png", "gif", "webp", "heic", "mp3", "m4a", "ogg", "opus", "flac", "mp4", "mkv", "webm", "mov", "avi", "docx", "xlsx", "pptx"];

pub fn open(app: &mut App) {
    // An entry inside a selected folder comes with that folder.
    let mut targets: Vec<PathBuf> = vec![];
    let mut all = app.selected.clone();
    all.sort();
    for t in all { if targets.last().is_none_or(|last| !t.starts_with(last)) { targets.push(t); } }
    let name = match &targets[..] {
        [one] if one.is_dir() => file_name(one),
        [one] => split(&file_name(one)).0.to_string(),
        _ => app.dir.file_name().map_or("Archive".into(), |n| n.to_string_lossy().into_owned()),
    };
    open_dialog(app, Part::Compress, targets, &name);
}

pub fn show(app: &mut App, ctx: &egui::Context) {
    let Some(d) = &mut app.dialog else { return };
    let (mut done, mut cancel) = (false, false);
    let modal = egui::Modal::new("compress".into()).show(ctx, |ui| {
        ui.set_width(340.0);
        ui.heading("Compress");
        ui.add_space(6.0);
        ui.add(egui::Label::new(match &d.targets[..] { [one] => file_name(one), all => count(all.len()) }).truncate());
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                for format in [Format::TarGz, Format::Zip] {
                    if ui.selectable_label(app.format == format, format.end()).clicked() { app.format = format; d.error.clear(); d.fresh = true; }
                }
                let mut field = egui::TextEdit::singleline(&mut d.text).desired_width(f32::INFINITY).show(ui);
                if d.fresh {
                    use egui::text::{CCursor, CCursorRange};
                    field.response.request_focus();
                    field.state.cursor.set_char_range(Some(CCursorRange::two(CCursor::new(0), CCursor::new(d.text.chars().count()))));
                    field.state.store(ctx, field.response.id);
                    d.fresh = false;
                }
                done = field.response.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            });
        });
        if !d.error.is_empty() { ui.label(RichText::new(&d.error).color(ui.visuals().error_fg_color)); }
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            done |= ui.button("Compress").clicked();
            cancel = ui.button("Cancel").clicked();
        });
    });
    if cancel || modal.should_close() { app.dialog = None; return; }
    if !done { return; }
    let (text, targets, format, dir) = (d.text.trim().to_string(), d.targets.clone(), app.format, app.dir.clone());
    let name = if text.is_empty() || text.to_lowercase().ends_with(format.end()) { text } else { text + format.end() };
    let (part, file) = match name_problem(&dir, &name).map_or_else(|| begin(&dir, &name).map_err(|e| format!("Cannot write in {}: {e}", dir.display())), Err) {
        Ok(new) => new,
        Err(problem) => { d.error = problem; d.fresh = true; return; }
    };
    let what = match &targets[..] { [one] => file_name(one), all => count(all.len()) };
    app.dialog = None;
    let base = dir.clone();
    app.jobs.push(Job::start(what, &dir, Kind::Compress, None, move |progress| compress(&targets, &base, &name, format, (part, file), progress)));
}

/// The file it is written to until it is complete, hidden.
fn begin(dir: &Path, name: &str) -> io::Result<(PathBuf, File)> {
    let short: String = name.chars().take(50).collect();
    let part = free_name(dir, &format!(".{short}.part"));
    let file = File::options().write(true).read(true).create_new(true).open(&part)?;
    Ok((part, file))
}

/// `targets` are in `dir` or deeper; in the archive they have their path from there.
fn compress(targets: &[PathBuf], dir: &Path, name: &str, format: Format, (part, file): (PathBuf, File), progress: &Progress) -> Outcome {
    for t in targets { measure(t, progress); }
    progress.measured.store(true, Relaxed);
    let mut work = Work { progress, dir, failed: vec![], packed: 0 };
    let result = work.all(targets, format, file).and_then(|()| {
        if work.packed == 0 { return Err(io::Error::other("nothing in it could be read")); }
        let to = free_name(dir, name); // the name was free when it was chosen
        fs::rename(&part, &to).map(|()| to)
    });
    let mut out = Outcome { stopped: progress.stopped(), failed: work.failed, ..Default::default() };
    match result {
        Ok(to) => { out.arrived.push(to); out.stopped = false; }
        Err(e) => { let _ = fs::remove_file(&part); if !out.stopped { out.failed.insert(0, format!("{name}: {e}")); } }
    }
    out
}

enum Archive { Zip(Box<ZipWriter<BufWriter<File>>>), Tar(tar::Builder<GzEncoder<BufWriter<File>>>) }

struct Work<'a> {
    progress: &'a Progress,
    dir: &'a Path,
    failed: Vec<String>,
    packed: usize,
}

impl Work<'_> {
    fn all(&mut self, targets: &[PathBuf], format: Format, file: File) -> io::Result<()> {
        let file = BufWriter::with_capacity(1 << 18, file);
        let mut archive = match format { Format::Zip => Archive::Zip(Box::new(ZipWriter::new(file))), Format::TarGz => Archive::Tar(tar::Builder::new(GzEncoder::new(file, Compression::default()))) };
        for t in targets { self.put(&mut archive, t)?; }
        let mut file = match archive { Archive::Zip(z) => z.finish()?, Archive::Tar(t) => t.into_inner()?.finish()? };
        file.flush()
    }

    /// Adds an entry with everything inside. What cannot be read is left out and told; an error ends it all: stopped, or no more room.
    fn put(&mut self, archive: &mut Archive, path: &Path) -> io::Result<()> {
        if self.progress.stopped() { return Err(io::Error::other("stopped")); }
        if let Ok(mut n) = self.progress.name.lock() { *n = file_name(path); }
        let name = path.strip_prefix(self.dir).unwrap_or(path);
        let info = match path.symlink_metadata() { Ok(i) => i, Err(e) => return self.fail(path, e) };
        let kind = info.file_type();
        if matches!(archive, Archive::Zip(_)) && name.to_str().is_none() { return self.fail(path, "a zip cannot hold this name"); }
        if kind.is_dir() {
            let mut inside = match fs::read_dir(path).and_then(|d| d.map(|i| Ok(i?.path())).collect::<io::Result<Vec<_>>>()) { Ok(i) => i, Err(e) => return self.fail(path, e) };
            inside.sort();
            match archive {
                Archive::Zip(z) => z.add_directory(name.to_string_lossy(), options(&info))?,
                Archive::Tar(t) => t.append_data(&mut header(&info, 0), name, io::empty())?,
            }
            self.packed += 1;
            for i in inside { self.put(archive, &i)?; }
            return Ok(());
        }
        if kind.is_symlink() {
            let target = match fs::read_link(path) { Ok(t) => t, Err(e) => return self.fail(path, e) };
            match archive {
                Archive::Zip(z) => z.add_symlink(name.to_string_lossy(), target.to_string_lossy(), options(&info))?,
                Archive::Tar(t) => t.append_link(&mut header(&info, 0), name, target)?,
            }
            self.packed += 1;
            return Ok(());
        }
        if !kind.is_file() { return self.fail(path, "it is not a file with contents"); }
        let file = match File::open(path) { Ok(f) => f, Err(e) => return self.fail(path, e) };
        let mut from = Exact { file, left: info.len(), progress: self.progress, problem: None };
        match archive {
            Archive::Zip(z) => {
                let packed = path.extension().is_some_and(|e| PACKED.contains(&e.to_string_lossy().to_lowercase().as_str()));
                z.start_file(name.to_string_lossy(), options(&info).large_file(info.len() >= 0xfff0_0000).compression_method(if packed { CompressionMethod::Stored } else { CompressionMethod::Deflated }))?;
                io::copy(&mut from, z)?;
            }
            Archive::Tar(t) => t.append_data(&mut header(&info, info.len()), name, &mut from)?,
        }
        self.packed += 1;
        match from.problem { Some(p) => self.fail(path, p), None => Ok(()) }
    }

    fn fail(&mut self, path: &Path, why: impl std::fmt::Display) -> io::Result<()> {
        self.failed.push(format!("{}: {why}", file_name(path)));
        Ok(())
    }
}

/// The time and the permissions for a zip, which knows local time from 1980 on.
fn options(info: &Metadata) -> SimpleFileOptions {
    use chrono::{Datelike, Timelike};
    let o = SimpleFileOptions::default().unix_permissions(info.mode() & 0o777);
    let time = info.modified().ok().map(chrono::DateTime::<chrono::Local>::from).and_then(|t| DateTime::from_date_and_time(t.year().try_into().ok()?, t.month() as u8, t.day() as u8, t.hour() as u8, t.minute() as u8, t.second() as u8).ok());
    o.last_modified_time(time.unwrap_or_default())
}

fn header(info: &Metadata, size: u64) -> tar::Header {
    let mut h = tar::Header::new_gnu();
    h.set_metadata(info);
    h.set_size(size);
    h
}

/// Reads as many bytes as the file had when it was looked at, whatever happens to it: the archive says so already.
struct Exact<'a> { file: File, left: u64, progress: &'a Progress, problem: Option<String> }

impl Read for Exact<'_> {
    fn read(&mut self, to: &mut [u8]) -> io::Result<usize> {
        if self.progress.stopped() { return Err(io::Error::other("stopped")); }
        let most = to.len().min(self.left.try_into().unwrap_or(usize::MAX));
        if most == 0 { return Ok(0); }
        let n = if self.problem.is_some() { 0 } else {
            match self.file.read(&mut to[..most]) {
                Ok(0) => { self.problem = Some("it became shorter while it was read".into()); 0 }
                Ok(n) => n,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => return Err(e),
                Err(e) => { self.problem = Some(e.to_string()); 0 }
            }
        };
        let n = if n == 0 { to[..most].fill(0); most } else { n };
        self.left -= n as u64;
        self.progress.done.fetch_add(n as u64, Relaxed);
        Ok(n)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::{ffi::OsStrExt, fs::{PermissionsExt, symlink}};

    fn run(targets: &[PathBuf], dir: &Path, name: &str, format: Format, progress: &Progress) -> Outcome {
        compress(targets, dir, name, format, begin(dir, name).unwrap(), progress)
    }

    #[test]
    fn there_and_back() {
        let dir = std::env::temp_dir().join(format!("rivet-compress-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let from = dir.join("Größe & more");
        fs::create_dir_all(from.join("empty")).unwrap();
        let long = "n".repeat(180);
        fs::write(from.join(&long), "long").unwrap();
        fs::write(from.join("photo.JPG"), vec![7; 300_000]).unwrap();
        fs::write(from.join("run.sh"), "echo hi\n".repeat(9000)).unwrap();
        fs::write(from.join("-rf"), "").unwrap();
        fs::set_permissions(from.join("run.sh"), fs::Permissions::from_mode(0o750)).unwrap();
        File::options().write(true).open(from.join("run.sh")).unwrap().set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_600_000_000)).unwrap();
        symlink("run.sh", from.join("link")).unwrap();
        let odd = from.join(std::ffi::OsStr::from_bytes(b"odd\xff"));
        fs::write(&odd, "x").unwrap();
        for (format, program, args) in [(Format::Zip, "unzip", &["-q"][..]), (Format::TarGz, "tar", &["-xzf"][..])] {
            let name = format!("a{}", format.end());
            let progress = Progress::default();
            let out = run(&[from.clone()], &dir, &name, format, &progress);
            assert_eq!(out.arrived, [dir.join(&name)]);
            assert_eq!(out.failed.len(), if format == Format::Zip { 1 } else { 0 }, "{:?}", out.failed);
            assert!(progress.done.load(Relaxed) + 1 >= progress.total.load(Relaxed));
            let back = dir.join(format!("back{}", format.end()));
            fs::create_dir(&back).unwrap();
            assert!(std::process::Command::new(program).args(args).arg(dir.join(&name)).current_dir(&back).status().unwrap().success());
            let back = back.join("Größe & more");
            for f in ["photo.JPG", "run.sh", "-rf", &long] { assert_eq!(fs::read(from.join(f)).unwrap(), fs::read(back.join(f)).unwrap(), "{f}"); }
            let info = back.join("run.sh").metadata().unwrap();
            assert_eq!((info.mode() & 0o777, info.mtime()), (0o750, 1_600_000_000));
            assert_eq!(fs::read_link(back.join("link")).unwrap(), Path::new("run.sh"));
            assert!(back.join("empty").is_dir());
            // The name was taken in the meantime: nothing is overwritten.
            assert_eq!(run(&[from.join("run.sh")], &dir, &name, format, &Progress::default()).arrived, [free(&dir, &name)]);
        }
        let names = || fs::read_dir(&dir).unwrap().count();
        let before = names();
        let stopped = Progress::default();
        stopped.stop();
        let out = run(&[from.clone()], &dir, "b.zip", Format::Zip, &stopped);
        assert!(out.stopped && out.arrived.is_empty() && names() == before);
        let out = run(&[dir.join("gone")], &dir, "b.zip", Format::Zip, &Progress::default());
        assert!(!out.failed.is_empty() && out.arrived.is_empty() && names() == before);
        fs::remove_dir_all(dir).unwrap();
    }

    fn free(dir: &Path, name: &str) -> PathBuf { let (a, b) = split(name); dir.join(format!("{a} (2){b}")) }
}
