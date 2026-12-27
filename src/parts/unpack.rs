//! Unpack: asks first, then unpacks an archive into a new folder beside it. Nothing that exists is overwritten.
use super::{Part, fail, open_dialog, transfer::free_name};
use crate::{App, programs};
use eframe::egui::{self, RichText};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;

const TARS: [&str; 7] = ["application/x-tar", "application/x-compressed-tar", "application/x-xz-compressed-tar", "application/x-bzip-compressed-tar", "application/x-bzip2-compressed-tar", "application/x-zstd-compressed-tar", "application/x-lzma-compressed-tar"];

fn there(program: &str) -> bool { std::env::var_os("PATH").is_some_and(|p| std::env::split_paths(&p).any(|d| d.join(program).is_file())) }

/// The command that unpacks a type into the folder it runs in; None when no program for it is installed.
fn command(mime: &str) -> Option<Command> {
    let (tar, zip) = (TARS.contains(&mime), mime == "application/zip");
    let (name, args): (&str, &[&str]) = if (tar || zip || ["application/x-7z-compressed", "application/vnd.rar", "application/x-cpio"].contains(&mime)) && there("bsdtar") {
        ("bsdtar", &["--passphrase", "-", "-xf"]) // a wrong password instead of a question that nobody sees
    } else if tar && there("tar") { ("tar", &["-xf"]) }
    else if zip && there("unzip") { ("unzip", &["-q"]) }
    else { return None };
    let mut c = Command::new(name);
    c.args(args);
    Some(c)
}

pub fn can(path: &Path) -> bool { path.is_file() && command(&programs::mime(path)).is_some() }

pub fn open(app: &mut App) {
    let targets = app.selected.clone();
    open_dialog(app, Part::Unpack, targets, "");
}

pub fn show(app: &mut App, ctx: &egui::Context) {
    let Some(d) = &app.dialog else { return };
    let (path, error) = (d.targets[0].clone(), d.error.clone());
    let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let other = app.fitting(&path).into_iter().next();
    let (mut done, mut cancel, mut elsewhere) = (false, false, false);
    let modal = egui::Modal::new("unpack".into()).show(ctx, |ui| {
        ui.set_width(340.0);
        ui.heading("Unpack");
        ui.add_space(6.0);
        ui.label(format!("Unpack {name} into a new folder?"));
        if !error.is_empty() { ui.label(RichText::new(&error).color(ui.visuals().error_fg_color)); }
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            done = ui.button("Unpack").clicked() || ui.input(|i| i.key_pressed(egui::Key::Enter)) && !app.dialog.as_ref().is_some_and(|d| d.fresh);
            if let Some(p) = &other { elsewhere = ui.button(format!("Open in {}", p.name)).clicked(); }
            cancel = ui.button("Cancel").clicked();
        });
    });
    if let Some(d) = &mut app.dialog { d.fresh = false; } // the Enter that opened it does not answer it
    if elsewhere && let Some(p) = other { app.dialog = None; app.launch(&p, &path); }
    else if cancel || modal.should_close() { app.dialog = None; }
    else if done {
        let Some(command) = command(&programs::mime(&path)) else { return fail(app, "No program that unpacks it is installed".into()) };
        let (out, news) = mpsc::channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || { let _ = out.send(unpack(command, &path)); ctx.request_repaint(); });
        app.dialog = None;
        app.unpacking.push(news);
        app.status = format!("Unpacking {name}");
    }
}

/// "photos.tar.gz" -> "photos"
fn stem(name: &str) -> &str {
    let name = name.rsplit_once('.').map_or(name, |(a, _)| a);
    name.strip_suffix(".tar").unwrap_or(name)
}

fn unpack(mut command: Command, path: &Path) -> Result<PathBuf, String> {
    let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let folder = path.parent().ok_or("No folder")?;
    let to = free_name(folder, stem(&name));
    std::fs::create_dir(&to).map_err(|e| format!("Cannot unpack {name}: {e}"))?;
    let result = command.arg(path).current_dir(&to).stdin(Stdio::null()).output().map_err(|e| e.to_string());
    let problem = match result {
        Ok(o) if o.status.success() => None,
        Ok(o) => Some(String::from_utf8_lossy(&o.stderr).lines().find(|l| !l.trim().is_empty() && !l.starts_with('[')).unwrap_or("it is damaged").to_string()),
        Err(e) => Some(e),
    };
    let mut inside = std::fs::read_dir(&to).into_iter().flatten().flatten().map(|i| i.path());
    let (first, more) = (inside.next(), inside.next().is_some());
    if let Some(problem) = problem {
        if first.is_none() { let _ = std::fs::remove_dir(&to); return Err(format!("Cannot unpack {name}: {problem}")); }
        return Err(format!("Only a part of {name} was unpacked: {problem}"));
    }
    // An archive with one folder in it needs no second folder around it.
    if let Some(one) = first && !more && one.is_dir() {
        let inner = one.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let aside = free_name(folder, &format!("{inner}.unpacking"));
        if std::fs::rename(&one, &aside).is_ok() {
            let _ = std::fs::remove_dir(&to);
            let last = free_name(folder, &inner);
            std::fs::rename(&aside, &last).map_err(|e| e.to_string())?;
            return Ok(last);
        }
    }
    Ok(to)
}

/// Tells how the unpacking ended, when it has.
pub fn finished(app: &mut App) {
    let mut ended = vec![];
    app.unpacking.retain(|news| match news.try_recv() { Ok(r) => { ended.push(r); false } Err(e) => e == mpsc::TryRecvError::Empty });
    for result in ended {
        app.reload();
        app.status = match result {
            Ok(to) => { if to.parent() == Some(&app.dir) && app.search.is_none() { app.select(&to); } format!("Unpacked into {}", to.file_name().unwrap_or_default().to_string_lossy()) }
            Err(problem) => problem,
        };
    }
}
