//! The drives in the left column: what is mounted, what could be, and safe removal of the ones that can be unplugged.
//! They come from lsblk. Mounting is done by the machine's own usb-automount service, by fstab or by udisks.
use crate::{App, list::human_size, menu, parts::transfer::count};
use eframe::egui::{self, Align2, Color32, Context, FontId, Rect, Sense, Stroke, Ui, pos2, vec2};
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const AUTOMOUNT: &str = "/etc/systemd/system/usb-automount@.service";
/// Folders of the system itself; a drive that is only mounted there is no place to go to.
const SYSTEM: [&str; 13] = ["", "boot", "efi", "home", "var", "usr", "etc", "opt", "srv", "tmp", "nix", "snap", ".snapshots"];

#[derive(Clone, Debug, PartialEq)]
pub struct Drive {
    pub device: String, // "sdb1"
    disk: String, // "sdb": what is unplugged
    pub name: String,
    kind: String, // of its file system
    size: u64,
    free: Option<u64>,
    pub mounts: Vec<PathBuf>,
    pub removable: bool,
}

pub type Drives = Arc<Mutex<Vec<Drive>>>;

fn text(v: &Value, key: &str) -> String { v[key].as_str().unwrap_or_default().trim().to_string() }

fn number(v: &Value, key: &str) -> Option<u64> { v[key].as_u64().or_else(|| v[key].as_str()?.parse().ok()) }

/// The drives in what lsblk says.
fn parse(json: &str) -> Vec<Drive> {
    let all: Value = serde_json::from_str(json).unwrap_or_default();
    let mut drives = vec![];
    let Some(devices) = all["blockdevices"].as_array() else { return drives };
    for d in devices {
        let (device, parent, kind) = (text(d, "kname"), text(d, "pkname"), text(d, "fstype"));
        let system_part = text(d, "parttype").eq_ignore_ascii_case("c12a7328-f81f-11d2-ba4b-00a0c93ec93b"); // EFI
        if kind.is_empty() || kind == "swap" || kind.contains("LUKS") || kind.ends_with("_member") || system_part { continue; }
        let mounts: Vec<PathBuf> = d["mountpoints"].as_array().into_iter().flatten().filter_map(|m| m.as_str()).map(PathBuf::from).collect();
        let shown: Vec<PathBuf> = mounts.iter().filter(|m| m.is_absolute() && !SYSTEM.contains(&m.to_string_lossy()[1..].split('/').next().unwrap_or_default())).cloned().collect();
        if !mounts.is_empty() && shown.is_empty() { continue; }
        let disk = if parent.is_empty() { device.clone() } else { parent };
        let of_disk = devices.iter().find(|x| text(x, "kname") == disk).unwrap_or(d);
        let removable = text(of_disk, "tran") == "usb" || of_disk["rm"] == true; // not hotplug: a fixed SATA drive can have that
        let size = number(d, "fssize").or_else(|| number(d, "size")).unwrap_or(0);
        let name = [text(d, "label"), shown.first().and_then(|m| m.file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()].into_iter().find(|n| !n.is_empty()).unwrap_or_else(|| format!("{} drive", human_size(size)));
        drives.push(Drive { device, disk, name, kind, size, free: number(d, "fsavail"), mounts: shown, removable });
    }
    drives.sort_by_key(|d| d.removable); // the fixed ones first
    drives
}

pub fn read() -> Vec<Drive> {
    let out = Command::new("lsblk").args(["-J", "-b", "-o", "KNAME,PKNAME,LABEL,PARTTYPE,FSTYPE,SIZE,FSAVAIL,FSSIZE,RM,TRAN,MOUNTPOINTS"]).output();
    out.map_or(vec![], |o| parse(&String::from_utf8_lossy(&o.stdout)))
}

/// Follows the drives on a thread: a look at two small lists every second, lsblk only when they changed or once a minute.
pub fn follow(drives: &Drives, ctx: &Context) {
    let (drives, ctx) = (drives.clone(), ctx.clone());
    std::thread::spawn(move || {
        let (mut old, mut last, mut again) = (None, Instant::now(), false);
        loop {
            let mut blocks: Vec<_> = fs::read_dir("/sys/class/block").into_iter().flatten().flatten().map(|b| b.file_name()).collect();
            blocks.sort();
            let now = Some((fs::read("/proc/self/mountinfo").unwrap_or_default(), blocks));
            let changed = now != old;
            // Once more after a change: a new drive has its label a moment later.
            if changed || again || last.elapsed() > Duration::from_secs(60) {
                let new = read();
                if let Ok(mut d) = drives.lock() && *d != new { *d = new; ctx.request_repaint(); }
                (old, last, again) = (now, Instant::now(), changed);
            }
            std::thread::sleep(Duration::from_millis(1000));
        }
    });
}

/// Runs a command. Returns what it said when it failed.
fn run(line: &[&str]) -> Result<(), String> {
    let out = Command::new(line[0]).args(&line[1..]).env("LC_ALL", "C").output().map_err(|e| format!("{}: {e}", line[0]))?;
    if out.status.success() { return Ok(()); }
    let said = String::from_utf8_lossy(&out.stderr);
    let said = said.lines().rfind(|l| !l.trim().is_empty()).unwrap_or("it did not work").trim().to_string();
    Err(if said.contains("password is required") { "it needs the administrator's password".into() } else { said })
}

fn has(program: &str) -> bool { std::env::var_os("PATH").is_some_and(|p| std::env::split_paths(&p).any(|d| d.join(program).is_file())) }

fn plain(device: &str) -> Result<(), String> {
    if !device.is_empty() && device.chars().all(|c| c.is_ascii_alphanumeric()) { Ok(()) } else { Err(format!("{device}: not a drive this can handle")) }
}

/// Whether fstab says where it belongs; findmnt knows it by its label and number too.
fn in_fstab(path: &str) -> bool { run(&["findmnt", "--fstab", "--evaluate", "-n", "-S", path]).is_ok() }

/// Mounts it and returns where.
pub fn mount(drive: &Drive) -> Result<PathBuf, String> {
    plain(&drive.device)?;
    let path = format!("/dev/{}", drive.device);
    if in_fstab(&path) { run(&["sudo", "-n", "mount", &path])?; }
    else if has("udisksctl") { run(&["udisksctl", "mount", "--no-user-interaction", "-b", &path])?; }
    // restart: after an unmount from outside the service still counts as started.
    else if Path::new(AUTOMOUNT).exists() { run(&["sudo", "-n", "systemctl", "restart", &format!("usb-automount@{}.service", drive.device)])?; }
    else { return Err("nothing here mounts drives (udisks is not installed)".into()); }
    read().into_iter().find(|d| d.device == drive.device).and_then(|d| d.mounts.first().cloned()).ok_or_else(|| format!("this computer cannot open {}", drive.kind))
}

/// Unmounts everything on the disk of this drive. Never by force: Ok means that all is written and nothing uses it.
pub fn remove(drive: &Drive) -> Result<(), String> {
    for d in read().iter().filter(|d| d.disk == drive.disk) {
        plain(&d.device)?;
        if !d.removable { return Err("it belongs to this computer".into()); }
        let path = format!("/dev/{}", d.device);
        for mount in &d.mounts {
            let done = if has("udisksctl") { run(&["udisksctl", "unmount", "--no-user-interaction", "-b", &path]) } else { run(&["sudo", "-n", "umount", "--", &mount.to_string_lossy()]) };
            done.map_err(|e| if e.contains("busy") { format!("{} is still in use. Close what is open on it", d.name) } else { e })?;
        }
        // Only now: the service itself would let go of a drive in use. It takes away the empty folder.
        if !d.mounts.is_empty() && Path::new(AUTOMOUNT).exists() { let _ = run(&["sudo", "-n", "systemctl", "stop", &format!("usb-automount@{}.service", d.device)]); }
    }
    if read().iter().any(|d| d.disk == drive.disk && !d.mounts.is_empty()) { return Err("it is still mounted".into()); }
    Ok(())
}

fn renew(list: &Drives) { let new = read(); if let Ok(mut l) = list.lock() { *l = new; } }

/// rivet-fm --mount sdb1, rivet-fm --unmount sdb1
pub fn by_name(device: &str, on: bool) -> Result<String, String> {
    let drive = read().into_iter().find(|d| d.device == device).ok_or_else(|| format!("{device}: no such drive, see rivet-fm --drives"))?;
    if on { mount(&drive).map(|m| m.display().to_string()) } else { remove(&drive).map(|()| format!("{} can be unplugged now", drive.name)) }
}

/// rivet-fm --drives
pub fn print() {
    for d in read() {
        println!("{}: {}, {}, {}, {}, {}", d.device, d.name, d.kind, human_size(d.size), d.mounts.first().map_or("not mounted".into(), |m| m.display().to_string()), if d.removable { "removable" } else { "fixed" });
    }
}

fn about(d: &Drive) -> String {
    let space = d.free.map_or(human_size(d.size), |f| format!("{} free of {}", human_size(f), human_size(d.size)));
    format!("{}\n{space}\n{}, {}", d.mounts.first().map_or("Not mounted".into(), |m| m.display().to_string()), d.device, d.kind)
}

impl App {
    pub fn drives_list(&mut self, ui: &mut Ui) {
        let drives = self.drives.lock().map(|d| d.clone()).unwrap_or_default();
        if drives.is_empty() { return; }
        ui.add_space(12.0);
        ui.label(egui::RichText::new("DRIVES").small().weak());
        for d in &drives { self.drive_row(ui, d); }
    }

    fn drive_row(&mut self, ui: &mut Ui, d: &Drive) {
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 30.0), Sense::hover());
        let r = ui.interact(rect, ui.id().with(("drive", &d.device)), Sense::click());
        let mount = d.mounts.first();
        let here = mount.is_some_and(|m| self.dir.starts_with(m));
        let v = ui.visuals().clone();
        if here { ui.painter().rect_filled(rect, 3.0, v.selection.bg_fill); } else if r.hovered() { ui.painter().rect_filled(rect, 3.0, v.widgets.hovered.weak_bg_fill); }
        let color = if here { v.strong_text_color() } else if mount.is_some() { v.text_color() } else { v.weak_text_color() };
        let button = Rect::from_center_size(pos2(rect.right() - 13.0, rect.center().y), vec2(22.0, 24.0));
        let removable = d.removable && mount.is_some();
        let right = if removable { button.left() - 2.0 } else { rect.right() - 9.0 };
        let clip = Rect::from_min_max(rect.min, pos2(right, rect.bottom()));
        ui.painter().with_clip_rect(clip.intersect(ui.clip_rect())).text(pos2(rect.left() + 9.0, rect.top() + 12.0), Align2::LEFT_CENTER, &d.name, FontId::proportional(13.0), color);
        if let Some(free) = d.free && d.size > 0 && mount.is_some() {
            let used = 1.0 - (free as f32 / d.size as f32).clamp(0.0, 1.0);
            let bar = Rect::from_min_max(pos2(rect.left() + 9.0, rect.bottom() - 7.0), pos2(right, rect.bottom() - 4.0));
            ui.painter().rect_filled(bar, 1.5, Color32::from_gray(if here { 30 } else { 60 }));
            let full = if used > 0.9 { Color32::from_rgb(224, 108, 80) } else { Color32::from_rgb(92, 155, 224) };
            ui.painter().rect_filled(Rect::from_min_size(bar.min, vec2(bar.width() * used, bar.height())), 1.5, full);
        }
        if removable {
            let e = ui.interact(button, ui.id().with(("remove", &d.device)), Sense::click()).on_hover_text("Safely Remove");
            if e.hovered() { ui.painter().rect_filled(button, 3.0, v.widgets.active.weak_bg_fill); }
            let c = button.center();
            ui.painter().add(egui::Shape::convex_polygon(vec![c + vec2(-5.0, 1.0), c + vec2(0.0, -5.0), c + vec2(5.0, 1.0)], color, Stroke::NONE));
            ui.painter().line_segment([c + vec2(-5.0, 4.5), c + vec2(5.0, 4.5)], Stroke::new(2.0_f32, color));
            if e.clicked() { return self.remove_drive(d); }
        }
        if let Some(m) = mount { self.drop_here(rect, m); }
        r.context_menu(|ui| {
            ui.set_min_width(170.0);
            match mount {
                Some(m) => {
                    if menu::item(ui, true, "Open", "") { self.go(m.clone()); }
                    if menu::item(ui, true, "Open in New Tab", "") { self.open_tab(m.clone(), true); }
                    if d.removable { ui.separator(); if menu::item(ui, true, "Safely Remove", "") { self.remove_drive(d); } }
                }
                None => if menu::item(ui, true, "Mount", "") { self.mount_drive(d); },
            }
        });
        match mount {
            Some(m) if r.clicked() => self.go(m.clone()),
            Some(m) if r.middle_clicked() => self.open_tab(m.clone(), false),
            None if r.clicked() => self.mount_drive(d),
            _ => {}
        }
        if self.can_hint() { r.on_hover_text(about(d)); }
    }

    fn mount_drive(&mut self, d: &Drive) {
        let (d, list) = (d.clone(), self.drives.clone());
        self.side_job(&format!("Mounting {}", d.name), move || {
            let done = mount(&d);
            renew(&list);
            match done { Ok(m) => format!("{} is at {}", d.name, m.display()), Err(e) => format!("Cannot mount {}: {e}", d.name) }
        });
    }

    fn remove_drive(&mut self, d: &Drive) {
        let parts: Vec<Drive> = self.drives.lock().map(|all| all.iter().filter(|x| x.disk == d.disk && !x.mounts.is_empty()).cloned().collect()).unwrap_or_default();
        let mounts: Vec<PathBuf> = parts.iter().flat_map(|x| x.mounts.clone()).collect();
        let names = parts.iter().map(|x| x.name.as_str()).collect::<Vec<_>>().join(" and ");
        let running = self.jobs.len();
        if running > 0 { self.status = format!("Wait for the copying to end first: {}", count(running)); return; }
        let on_it = |dir: &Path| mounts.iter().any(|m| dir.starts_with(m));
        if on_it(&self.dir) { self.go(crate::home()); }
        self.with_other(|app| if on_it(&app.dir) { app.go(crate::home()) });
        let (d, list) = (d.clone(), self.drives.clone());
        self.side_job(&format!("Do not unplug {names} yet: writing what is left"), move || {
            let done = remove(&d);
            renew(&list);
            match done { Ok(()) => format!("{names} can be unplugged now"), Err(e) => format!("Do not unplug {names}: {e}") }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BENCH: &str = include_str!("../test/lsblk.json");

    #[test]
    fn only_the_places_to_go_to() {
        let names: Vec<(String, bool, bool)> = parse(BENCH).into_iter().map(|d| (d.name, d.removable, !d.mounts.is_empty())).collect();
        let name = |n: &str, r, m| (n.to_string(), r, m);
        assert_eq!(names, [name("games", false, true), name("bootfs", true, true), name("rootfs", true, true), name("CAMERA", true, false)]);
    }

    #[test]
    fn a_strange_device_is_refused() { assert!(plain("sdg1").is_ok() && plain("../sda").is_err() && plain("dm-0").is_err() && plain("").is_err()); }
}
