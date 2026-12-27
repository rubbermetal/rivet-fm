//! Which type a file has and which programs open it, found the way desktops agreed on (freedesktop.org):
//! the shared MIME database, the .desktop files of the installed programs, and mimeapps.list with the defaults.
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::{env, fs, io};

#[derive(Clone, PartialEq)]
pub struct Program {
    pub id: String, // "xedit.desktop"
    pub name: String,
    exec: String,
    terminal: bool,
    pub shown: bool, // false: not for lists, but it can be the default for a type
    types: Vec<String>,
}

fn home(variable: &str, usual: &str) -> PathBuf {
    env::var_os(variable).filter(|v| !v.is_empty()).map_or_else(|| crate::home().join(usual), PathBuf::from)
}

/// The new file takes the place of the old one in one step; when that is a link, of what it leads to.
pub fn save(file: &Path, text: &str) -> std::io::Result<()> {
    let file = file.canonicalize().unwrap_or(file.into());
    if let Some(dir) = file.parent() { std::fs::create_dir_all(dir)?; }
    let new = file.with_extension(format!("{}.new", std::process::id()));
    std::fs::write(&new, text).and_then(|()| std::fs::rename(&new, &file)).inspect_err(|_| { let _ = std::fs::remove_file(&new); })
}

pub fn config_home() -> PathBuf { home("XDG_CONFIG_HOME", ".config") }

pub fn data_home() -> PathBuf { home("XDG_DATA_HOME", ".local/share") }

/// Where data of programs is, the user's own first.
fn data_dirs() -> Vec<PathBuf> {
    let system = env::var("XDG_DATA_DIRS").ok().filter(|v| !v.is_empty()).unwrap_or("/usr/local/share:/usr/share".into());
    std::iter::once(data_home()).chain(system.split(':').map(PathBuf::from)).collect()
}

fn in_path(program: &str) -> bool {
    if program.contains('/') { return Path::new(program).is_file(); }
    env::var_os("PATH").is_some_and(|p| env::split_paths(&p).any(|d| d.join(program).is_file()))
}

/// The lines "key=value" of one [group] of a .desktop file or a mimeapps.list.
fn group(text: &str, name: &str) -> HashMap<String, String> {
    text.lines().skip_while(|l| l.trim() != format!("[{name}]")).skip(1).take_while(|l| !l.starts_with('['))
        .filter(|l| !l.starts_with('#')).filter_map(|l| l.split_once('=')).map(|(k, v)| (k.trim().into(), v.trim().into())).collect()
}

fn items(list: &str) -> impl Iterator<Item = &str> { list.split(';').filter(|i| !i.is_empty()) }

/// The type of a file by its name, or by what is in it when the name says nothing.
pub fn mime(path: &Path) -> String {
    if path.is_dir() { return "inode/directory".into(); }
    let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let small = name.to_lowercase();
    // The heaviest rule wins, then the longest: *.tar.gz before *.gz.
    let mut best: Option<((u32, usize), String)> = None;
    for dir in data_dirs() {
        for line in fs::read_to_string(dir.join("mime/globs2")).unwrap_or_default().lines().filter(|l| !l.starts_with('#')) {
            let mut parts = line.split(':');
            let (Some(weight), Some(mime), Some(glob)) = (parts.next(), parts.next(), parts.next()) else { continue };
            let name = if parts.next().is_some_and(|flags| flags.contains("cs")) { &name } else { &small };
            let fits = match glob.strip_prefix('*') { Some(end) => name.ends_with(end), None => match glob.strip_suffix('*') { Some(start) => name.starts_with(start), None => *name == glob } };
            let rank = (weight.parse().unwrap_or(50), glob.len());
            if fits && best.as_ref().is_none_or(|(b, _)| rank > *b) { best = Some((rank, mime.into())); }
        }
    }
    if let Some((_, mime)) = best { return mime; }
    let mut start = vec![0; 4096];
    let size = fs::File::open(path).and_then(|mut f| io::Read::read(&mut f, &mut start)).unwrap_or(0);
    // The end may cut a letter in two.
    let text = !start[..size].contains(&0) && std::str::from_utf8(&start[..size]).map_or_else(|e| e.error_len().is_none(), |_| true);
    if text { "text/plain" } else { "application/octet-stream" }.into()
}

/// The type, then what it is a kind of: application/x-php, text/plain.
fn kinds(mime: &str) -> Vec<String> {
    let known: Vec<(String, String)> = data_dirs().iter().flat_map(|d| fs::read_to_string(d.join("mime/subclasses")).unwrap_or_default().lines()
        .filter_map(|l| l.split_once(' ')).map(|(a, b)| (a.to_string(), b.to_string())).collect::<Vec<_>>()).collect();
    let mut kinds = vec![mime.to_string()];
    let mut i = 0;
    while i < kinds.len() {
        for (kind, parent) in &known { if *kind == kinds[i] && !kinds.contains(parent) { kinds.push(parent.clone()); } }
        i += 1;
    }
    if mime.starts_with("text/") && !kinds.iter().any(|k| k == "text/plain") { kinds.push("text/plain".into()); }
    kinds
}

/// Every installed program, by name.
pub fn all() -> Vec<Program> {
    let mut found: HashMap<String, Option<Program>> = HashMap::new();
    for dir in data_dirs() {
        for file in fs::read_dir(dir.join("applications")).into_iter().flatten().flatten() {
            let id = file.file_name().to_string_lossy().into_owned();
            if !id.ends_with(".desktop") || found.contains_key(&id) { continue; }
            let entry = group(&fs::read_to_string(file.path()).unwrap_or_default(), "Desktop Entry");
            let get = |k: &str| entry.get(k).cloned().unwrap_or_default();
            let there = words(&get("Exec")).first().is_some_and(|p| in_path(p)) && (get("TryExec").is_empty() || in_path(&get("TryExec")));
            let program = Program { id: id.clone(), name: get("Name"), exec: get("Exec"), terminal: get("Terminal") == "true", shown: get("NoDisplay") != "true", types: items(&get("MimeType")).map(String::from).collect() };
            found.insert(id, (there && get("Hidden") != "true" && get("Type") == "Application").then_some(program));
        }
    }
    let mut all: Vec<Program> = found.into_values().flatten().collect();
    all.sort_by_key(|p| (p.name.to_lowercase(), p.id.clone()));
    all
}

/// The programs for a type, the one to use first: the default for it, else what was added to it, else what says that it can open it.
pub fn for_type(mime: &str) -> Vec<Program> {
    let (all, kinds) = (all(), kinds(mime));
    let lists: Vec<String> = [home("XDG_CONFIG_HOME", ".config")].into_iter().chain(data_dirs().into_iter().map(|d| d.join("applications")))
        .map(|d| fs::read_to_string(d.join("mimeapps.list")).unwrap_or_default()).collect();
    let named = |section: &str, kind: &str| -> Vec<String> { lists.iter().filter_map(|l| group(l, section).get(kind).cloned()).flat_map(|v| items(&v).map(String::from).collect::<Vec<_>>()).collect() };
    let mut ids: Vec<String> = kinds.iter().flat_map(|k| named("Default Applications", k)).collect();
    for kind in &kinds {
        let removed = named("Removed Associations", kind);
        ids.extend(named("Added Associations", kind));
        ids.extend(all.iter().filter(|p| p.types.contains(kind) && !removed.contains(&p.id)).map(|p| p.id.clone()));
    }
    let mut programs: Vec<Program> = vec![];
    for id in ids { if let Some(p) = all.iter().find(|p| p.id == id) && !programs.contains(p) { programs.push(p.clone()); } }
    programs
}

/// Makes a program the default for a type, in the user's mimeapps.list; the other lines stay as they are.
pub fn set_default(mime: &str, id: &str) -> io::Result<()> {
    let dir = home("XDG_CONFIG_HOME", ".config");
    fs::create_dir_all(&dir)?;
    // A link, as from dotfiles, stays a link.
    let path = dir.join("mimeapps.list");
    let path = path.canonicalize().unwrap_or(path);
    let old = match fs::read_to_string(&path) { Ok(t) => t, Err(e) if e.kind() == io::ErrorKind::NotFound => String::new(), Err(e) => return Err(e) };
    let (mut new, mut inside, mut done) = (String::new(), false, false);
    for line in old.lines() {
        if line.starts_with('[') { inside = line.trim() == "[Default Applications]"; }
        if inside && line.split('=').next().is_some_and(|k| k.trim() == mime) { continue; }
        new += line; new.push('\n');
        if inside && line.starts_with('[') && !done { new += &format!("{mime}={id}\n"); done = true; }
    }
    if !done { new = format!("[Default Applications]\n{mime}={id}\n\n{new}"); }
    let part = path.with_extension("list.new");
    fs::write(&part, new)?;
    fs::rename(part, path)
}

/// An Exec line as words: "a b" and \ keep things together.
fn words(line: &str) -> Vec<String> {
    let (mut words, mut word, mut quoted, mut any) = (vec![], String::new(), false, false);
    let mut letters = line.chars();
    while let Some(c) = letters.next() {
        match c {
            '"' => { quoted = !quoted; any = true; }
            '\\' => word.extend(letters.next()),
            ' ' if !quoted => { if any || !word.is_empty() { words.push(std::mem::take(&mut word)); } any = false; }
            _ => word.push(c),
        }
    }
    if any || !word.is_empty() { words.push(word); }
    words
}

/// Opens a file in a program, which goes on by itself when the file manager is closed.
pub fn launch(program: &Program, path: &Path) -> io::Result<()> {
    let file = path.display().to_string();
    let mut line: Vec<String> = vec![];
    if program.terminal {
        let terminal = env::var("TERMINAL").ok().into_iter().chain(["st", "xterm"].map(String::from)).find(|t| in_path(t)).ok_or(io::Error::other("there is no terminal"))?;
        line.extend([terminal, "-e".into()]);
    }
    let mut given = false;
    for word in words(&program.exec) {
        match word.as_str() {
            "%f" | "%F" | "%u" | "%U" => { if !given { line.push(file.clone()); } given = true; }
            "%i" | "%c" | "%k" => {}
            _ => line.push(word.replace("%%", "%")),
        }
    }
    if !given { line.push(file); }
    let mut command = Command::new(&line[0]);
    command.args(&line[1..]).current_dir(path.parent().unwrap_or(Path::new("/"))).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    std::os::unix::process::CommandExt::process_group(&mut command, 0);
    let mut child = command.spawn()?;
    std::thread::spawn(move || child.wait());
    Ok(())
}
