//! The terminal below the list: the shell of the user, on the engine of Alacritty, drawn here. One for the window; hidden, it goes on.
use crate::{App, home, menu::item};
use alacritty_terminal::{Term, event::{Event as Told, EventListener, WindowSize}, event_loop::{EventLoop, EventLoopSender, Msg}, grid::Scroll, index::{Column, Point, Side}, selection::{Selection, SelectionType}, sync::FairMutex, term::{self, Config, TermMode, cell::Flags, color::Colors, test::TermSize}, tty, vte::ansi::{Color, CursorShape, NamedColor, Rgb}};
use eframe::egui::{self, Color32, Context, Event, EventFilter, FontId, Id, Key, Modifiers, PointerButton, Pos2, Rect, RichText, Sense, Stroke, Ui, ViewportCommand, vec2};
use std::{collections::HashMap, fs::File, io, os::fd::AsRawFd, path::{Path, PathBuf}, process::Command};
use std::sync::{Arc, OnceLock, atomic::{AtomicBool, Ordering::Relaxed}};

const TEXT: Color32 = Color32::from_rgb(0xd4, 0xd4, 0xd4);
const BACK: Color32 = Color32::from_rgb(0x12, 0x12, 0x12);
const COLORS: [u32; 16] = [0x2b2b2b, 0xe06c75, 0x98c379, 0xe5c07b, 0x61afef, 0xc678dd, 0x56b6c2, 0xc8c8c8, 0x7f7f7f, 0xff7b86, 0xb5e08f, 0xffd78a, 0x7cc4ff, 0xde95f0, 0x70d6e3, 0xffffff];

#[derive(Default)]
pub struct Terminal {
    pub on: bool,
    shell: Option<Shell>,
    focus: bool,    // give it the keyboard
    fonts: bool,    // the one for signs was looked for
    paste: bool,    // was asked for: what comes is not Ctrl+V for a program
    asking: bool,   // the window should close while a program runs in it
    leave: bool,
}

struct Shell {
    term: Arc<FairMutex<Term<Ear>>>,
    to: EventLoopSender,
    tty: File,
    pid: i32,
    ended: Arc<AtomicBool>,
    size: (usize, usize), // columns, lines
    wheel: f32,           // what is left of a turn
    held: Option<(u8, usize, usize)>, // the mouse button that a program was told of, and where
}

/// Hears the engine, on its thread.
#[derive(Clone)]
struct Ear { ctx: Context, to: Arc<OnceLock<EventLoopSender>>, ended: Arc<AtomicBool> }

impl EventListener for Ear {
    fn send_event(&self, event: Told) {
        let answer = |text: String| if let Some(to) = self.to.get() { let _ = to.send(Msg::Input(text.into_bytes().into())); };
        match event {
            Told::Wakeup => self.ctx.request_repaint(),
            Told::Exit | Told::ChildExit(_) => { self.ended.store(true, Relaxed); self.ctx.request_repaint(); }
            Told::PtyWrite(text) => answer(text),
            Told::ColorRequest(i, form) => { let c = color(i); answer(form(Rgb { r: c.r(), g: c.g(), b: c.b() })); }
            _ => {} // a program does not get at the clipboard
        }
    }
}

impl Shell {
    /// `program`: another one than the shell of the user.
    fn start(ctx: &Context, dir: &Path, program: Option<&str>) -> io::Result<Shell> {
        let env = HashMap::from([("TERM".to_string(), "xterm-256color".to_string()), ("COLORTERM".into(), "truecolor".into())]);
        let options = tty::Options { shell: program.map(|p| tty::Shell::new(p.into(), vec![])), working_directory: Some(dir.into()), env, ..Default::default() };
        let size = (80, 24);
        let pty = tty::new(&options, WindowSize { num_lines: 24, num_cols: 80, cell_width: 8, cell_height: 16 }, 0)?;
        let ear = Ear { ctx: ctx.clone(), to: Default::default(), ended: Default::default() };
        let (tty, pid, ended) = (pty.file().try_clone()?, pty.child().id() as i32, ear.ended.clone());
        let term = Arc::new(FairMutex::new(Term::new(Config::default(), &TermSize::new(size.0, size.1), ear.clone())));
        let events = EventLoop::new(term.clone(), ear.clone(), pty, true, false)?;
        let to = events.channel();
        let _ = ear.to.set(to.clone());
        events.spawn();
        Ok(Shell { term, to, tty, pid, ended, size, wheel: 0.0, held: None })
    }

    fn send(&self, bytes: impl Into<Vec<u8>>) {
        let bytes = bytes.into();
        if !bytes.is_empty() { let _ = self.to.send(Msg::Input(bytes.into())); } // the engine would wait on an empty one for ever
    }

    /// The program that runs in it, when it is not the shell that waits.
    fn running(&self) -> Option<String> {
        let group = unsafe { libc::tcgetpgrp(self.tty.as_raw_fd()) };
        if group <= 0 || group == self.pid || self.ended.load(Relaxed) { return None; }
        Some(std::fs::read_to_string(format!("/proc/{group}/comm")).map_or("A program".into(), |n| n.trim().to_string()))
    }

    fn folder(&self) -> Option<PathBuf> { std::fs::read_link(format!("/proc/{}/cwd", self.pid)).ok() }

    /// Types the command for it, in place of what is typed already.
    fn go(&self, dir: &Path) -> Result<(), &'static str> {
        if self.folder().is_some_and(|f| f == dir) { return Ok(()); }
        if self.running().is_some() { return Err("A program is running in the terminal"); }
        let name = quoted(dir).ok_or("The terminal cannot go to a folder with this name")?;
        self.send(format!("\x05\x15 cd {name}\r"));
        Ok(())
    }

    fn resize(&mut self, size: (usize, usize), cell: egui::Vec2) {
        if self.size == size { return; }
        self.size = size;
        self.term.lock().resize(TermSize::new(size.0, size.1));
        let _ = self.to.send(Msg::Resize(WindowSize { num_lines: size.1 as u16, num_cols: size.0 as u16, cell_width: cell.x as u16, cell_height: cell.y as u16 }));
    }

    fn paste(&self, text: &str) {
        // Without the signs that would end the paste early and run what follows.
        let text = text.replace("\r\n", "\r").replace('\n', "\r").replace(['\x1b', '\x03'], "");
        let marked = self.term.lock().mode().contains(TermMode::BRACKETED_PASTE);
        self.send(if marked { format!("\x1b[200~{text}\x1b[201~") } else { text });
    }

    /// The program is told of the mouse: button, column, line.
    fn tell(&self, button: u8, at: (usize, usize), down: bool) { self.send(format!("\x1b[<{button};{};{}{}", at.0 + 1, at.1 + 1, if down { 'M' } else { 'm' })); }
}

impl Drop for Shell {
    fn drop(&mut self) { let _ = self.to.send(Msg::Shutdown); }
}

/// For the shell. None: with signs that would do something in a line that is being typed.
fn quoted(path: &Path) -> Option<String> {
    let name = path.to_str()?;
    (!name.chars().any(char::is_control)).then(|| format!("'{}'", name.replace('\'', r"'\''")))
}

/// What a terminal sends for a key; letters without Ctrl come as text.
fn code(key: Key, m: Modifiers, app_cursor: bool) -> Option<Vec<u8>> {
    let with = 1 + u8::from(m.shift) + 2 * u8::from(m.alt) + 4 * u8::from(m.ctrl);
    let letter = |c: char| if with > 1 { format!("\x1b[1;{with}{c}") } else if app_cursor { format!("\x1bO{c}") } else { format!("\x1b[{c}") };
    let number = |n: u8| if with > 1 { format!("\x1b[{n};{with}~") } else { format!("\x1b[{n}~") };
    let alt = |s: &str| if m.alt { format!("\x1b{s}") } else { s.to_string() };
    let text = match key {
        Key::Enter => alt("\r"),
        Key::Escape => alt("\x1b"),
        Key::Tab if m.shift => "\x1b[Z".into(),
        Key::Tab => alt("\t"),
        Key::Backspace => alt(if m.ctrl { "\x08" } else { "\x7f" }),
        Key::ArrowUp => letter('A'), Key::ArrowDown => letter('B'), Key::ArrowRight => letter('C'), Key::ArrowLeft => letter('D'),
        Key::Home => letter('H'), Key::End => letter('F'),
        Key::Insert => number(2), Key::Delete => number(3), Key::PageUp => number(5), Key::PageDown => number(6),
        Key::F1 | Key::F2 | Key::F3 | Key::F4 => {
            let c = match key { Key::F1 => 'P', Key::F2 => 'Q', Key::F3 => 'R', _ => 'S' };
            if with > 1 { format!("\x1b[1;{with}{c}") } else { format!("\x1bO{c}") }
        }
        Key::F5 => number(15), Key::F6 => number(17), Key::F7 => number(18), Key::F8 => number(19),
        Key::F9 => number(20), Key::F10 => number(21), Key::F11 => number(23), Key::F12 => number(24),
        _ if !m.ctrl => return None,
        Key::Space | Key::Num2 => alt("\0"),
        Key::OpenBracket => alt("\x1b"), Key::Backslash => alt("\x1c"), Key::CloseBracket => alt("\x1d"), Key::Num6 => alt("\x1e"), Key::Slash | Key::Minus => alt("\x1f"),
        _ => match key.name().as_bytes() { [c @ b'A'..=b'Z'] => alt(&char::from(c & 0x1f).to_string()), _ => return None },
    };
    Some(text.into_bytes())
}

/// A colour by its number: 16 of our own, a cube, greys, then the names of the engine.
fn color(i: usize) -> Color32 {
    let hex = |c: u32| Color32::from_rgb((c >> 16) as u8, (c >> 8) as u8, c as u8);
    let step = |n: usize| if n == 0 { 0 } else { 55 + 40 * n as u8 };
    match i {
        0..=15 => hex(COLORS[i]),
        16..=231 => { let n = i - 16; Color32::from_rgb(step(n / 36), step(n / 6 % 6), step(n % 6)) }
        232..=255 => Color32::from_gray(8 + 10 * (i - 232) as u8),
        _ if i == NamedColor::Background as usize => BACK,
        _ if (NamedColor::DimBlack as usize..=NamedColor::DimWhite as usize).contains(&i) => hex(COLORS[i - NamedColor::DimBlack as usize]).gamma_multiply(0.7),
        _ => TEXT,
    }
}

fn shade(c: Color, own: &Colors, bold: bool) -> Color32 {
    let i = match c {
        Color::Spec(c) => return Color32::from_rgb(c.r, c.g, c.b),
        Color::Indexed(i) => i as usize,
        Color::Named(n) => n as usize,
    };
    let i = if bold && i < 8 { i + 8 } else { i };
    own[i].map_or_else(|| color(i), |c| Color32::from_rgb(c.r, c.g, c.b))
}

#[derive(Clone, Copy, PartialEq)]
struct Look { text: Color32, back: Color32, under: bool, strike: bool, italic: bool }

/// Signs side by side that look the same. One that is not plain is alone: its width in the font may be another.
struct Run { line: usize, column: usize, cells: usize, plain: bool, text: String, look: Look }

fn runs<T: EventListener>(term: &Term<T>, focus: bool, marked: Color32) -> (Vec<Run>, Option<(CursorShape, usize, usize)>) {
    let all = term.renderable_content();
    let at = |p: Point| term::point_to_viewport(all.display_offset, p).map(|p| (p.line, p.column.0));
    let cursor = at(all.cursor.point).filter(|_| all.cursor.shape != CursorShape::Hidden).map(|(l, c)| (if focus { all.cursor.shape } else { CursorShape::HollowBlock }, l, c));
    let mut out: Vec<Run> = vec![];
    for one in all.display_iter {
        let (cell, flags) = (one.cell, one.cell.flags);
        let Some((line, column)) = at(one.point) else { continue };
        if flags.intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER) { continue; }
        let (mut text, mut back) = (shade(cell.fg, all.colors, flags.contains(Flags::BOLD)), shade(cell.bg, all.colors, false));
        if flags.contains(Flags::DIM) { text = text.gamma_multiply(0.7); }
        if flags.contains(Flags::INVERSE) { std::mem::swap(&mut text, &mut back); }
        if all.selection.is_some_and(|s| s.contains(one.point)) { (text, back) = (Color32::WHITE, marked); }
        if cursor == Some((CursorShape::Block, line, column)) { (text, back) = (BACK, TEXT); }
        let look = Look { text, back, under: flags.intersects(Flags::ALL_UNDERLINES), strike: flags.contains(Flags::STRIKEOUT), italic: flags.contains(Flags::ITALIC) };
        let c = if flags.contains(Flags::HIDDEN) || cell.c.is_control() { ' ' } else { cell.c };
        let cells = if flags.contains(Flags::WIDE_CHAR) { 2 } else { 1 };
        let plain = c.is_ascii() && cell.zerowidth().is_none();
        match out.last_mut() {
            Some(run) if plain && run.plain && run.look == look && run.line == line && run.column + run.cells == column => { run.text.push(c); run.cells += 1; }
            _ => out.push(Run { line, column, cells, plain, text: std::iter::once(c).chain(cell.zerowidth().unwrap_or_default().iter().copied()).collect(), look }),
        }
    }
    (out, cursor)
}

fn id() -> Id { Id::new("terminal screen") }

impl App {
    /// It has the keyboard.
    pub fn in_terminal(&self, ctx: &Context) -> bool { self.terminal.on && ctx.memory(|m| m.has_focus(id())) }

    pub fn toggle_terminal(&mut self, ctx: &Context) {
        if self.terminal.on {
            self.terminal.on = false;
            ctx.memory_mut(|m| m.surrender_focus(id()));
            return;
        }
        let dir = if self.dir.is_absolute() { self.dir.clone() } else { home() };
        match &self.terminal.shell {
            Some(shell) => { let _ = shell.go(&dir); } // where it is, when a program runs in it
            None => match Shell::start(ctx, &dir, None) {
                Ok(shell) => self.terminal.shell = Some(shell),
                Err(e) => { self.status = format!("Cannot start the shell: {e}"); return; }
            },
        }
        if !std::mem::replace(&mut self.terminal.fonts, true) { sign_font(ctx); }
        (self.terminal.on, self.terminal.focus) = (true, true);
    }

    /// Call it in every frame, before the panels.
    pub fn follow_terminal(&mut self, ctx: &Context) {
        let t = &mut self.terminal;
        if t.shell.as_ref().is_some_and(|s| s.ended.load(Relaxed)) {
            (t.shell, t.on) = (None, false);
            ctx.memory_mut(|m| m.surrender_focus(id()));
        }
        let running = t.shell.as_ref().and_then(Shell::running);
        if self.jobs.is_empty() && !t.leave && running.is_some() && ctx.input(|i| i.viewport().close_requested()) {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            t.asking = true;
        }
        if !t.asking { return; }
        let (mut stop, mut stay) = (false, false);
        let modal = egui::Modal::new("closing terminal".into()).show(ctx, |ui| {
            ui.set_width(340.0);
            ui.heading("A Program Is Still Running");
            ui.add_space(6.0);
            ui.label(match &running { Some(name) => format!("{name}, in the terminal. Closing the window ends it."), None => "It has ended now.".into() });
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                stop = ui.button("Close").clicked();
                stay = ui.button("Keep Window Open").clicked();
            });
        });
        if stop { (t.leave, t.asking) = (true, false); ctx.send_viewport_cmd(ViewportCommand::Close); }
        else if stay || modal.should_close() { t.asking = false; }
    }

    pub fn terminal_panel(&mut self, ctx: &Context) {
        if !self.terminal.on { return; }
        let most = (ctx.available_rect().height() - 130.0).max(80.0);
        let frame = egui::Frame::side_top_panel(&ctx.style()).inner_margin(egui::Margin { left: 8, right: 8, top: 5, bottom: 6 });
        egui::TopBottomPanel::bottom("terminal").resizable(true).default_height(200.0).height_range(80.0..=most).frame(frame).show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new("TERMINAL").small().weak());
                if let Some(dir) = self.terminal.shell.as_ref().and_then(Shell::folder) { ui.add(egui::Label::new(RichText::new(dir.display().to_string()).small().weak()).truncate()); }
            });
            self.screen(ui);
        });
    }

    fn screen(&mut self, ui: &mut Ui) {
        let (area, _) = ui.allocate_exact_size(ui.available_size(), Sense::hover());
        let r = ui.interact(area, id(), Sense::click_and_drag());
        let blocked = self.dialog.is_some() || self.closing || self.terminal.asking || self.drag.is_some();
        let dir = self.dir.clone();
        let t = &mut self.terminal;
        let Some(shell) = &mut t.shell else { return };
        if std::mem::take(&mut t.focus) || r.contains_pointer() && ui.input(|i| i.pointer.any_pressed()) { r.request_focus(); }
        let focus = r.has_focus();
        if focus { ui.memory_mut(|m| m.set_focus_lock_filter(id(), EventFilter { tab: true, horizontal_arrows: true, vertical_arrows: true, escape: true })); }

        let font = FontId::monospace(13.0);
        let many = ui.painter().layout_no_wrap("M".repeat(100), font.clone(), TEXT);
        let cell = vec2(many.size().x / 100.0, many.size().y.ceil());
        let inside = area.shrink2(vec2(6.0, 4.0));
        shell.resize((((inside.width() / cell.x) as usize).max(2), ((inside.height() / cell.y) as usize).max(1)), cell);
        let (columns, lines) = shell.size;

        // The mouse.
        let (mode, offset) = { let term = shell.term.lock(); (*term.mode(), term.grid().display_offset()) };
        let (events, shift) = ui.input(|i| (i.events.clone(), i.modifiers.shift));
        let place = |p: Pos2| ((((p.x - inside.left()) / cell.x).max(0.0) as usize).min(columns - 1), (((p.y - inside.top()) / cell.y).max(0.0) as usize).min(lines - 1));
        let point = |p: Pos2| {
            let (c, l) = place(p);
            let right = (p.x - inside.left()) / cell.x - c as f32 > 0.5;
            (term::viewport_to_point(offset, Point::new(l, Column(c))), if right { Side::Right } else { Side::Left })
        };
        let told = mode.intersects(TermMode::MOUSE_MODE) && mode.contains(TermMode::SGR_MOUSE) && !shift;
        if told || shell.held.is_some() {
            for event in &events {
                match event {
                    Event::PointerButton { pos, button, pressed, .. } => {
                        let n = match button { PointerButton::Primary => 0, PointerButton::Middle => 1, PointerButton::Secondary => 2, _ => continue };
                        let at = place(*pos);
                        if *pressed && r.contains_pointer() && !blocked { shell.held = Some((n, at.0, at.1)); shell.tell(n, at, true); }
                        else if !*pressed && shell.held.take().is_some() { shell.tell(n, at, false); }
                    }
                    Event::PointerMoved(pos) if mode.intersects(TermMode::MOUSE_DRAG | TermMode::MOUSE_MOTION) => if let Some((n, c, l)) = shell.held {
                        let at = place(*pos);
                        if at != (c, l) { shell.held = Some((n, at.0, at.1)); shell.tell(n + 32, at, true); }
                    }
                    _ => {}
                }
            }
        } else if let Some(at) = r.interact_pointer_pos() {
            let begin = |kind, p| { let (p, side) = point(p); Some(Selection::new(kind, p, side)) };
            let mut term = shell.term.lock();
            if r.triple_clicked() { term.selection = begin(SelectionType::Lines, at); }
            else if r.double_clicked() { term.selection = begin(SelectionType::Semantic, at); }
            else if r.clicked_by(PointerButton::Primary) { term.selection = None; }
            else if r.drag_started_by(PointerButton::Primary) { term.selection = begin(SelectionType::Simple, ui.input(|i| i.pointer.press_origin()).unwrap_or(at)); }
            if r.dragged_by(PointerButton::Primary) {
                let (p, side) = point(at);
                if let Some(s) = &mut term.selection { s.update(p, side); }
                let beyond = if at.y < inside.top() { 1 } else if at.y > inside.bottom() { -1 } else { 0 };
                if beyond != 0 { term.scroll_display(Scroll::Delta(beyond)); ui.ctx().request_repaint_after(std::time::Duration::from_millis(40)); }
            }
        }
        if r.contains_pointer() && !blocked {
            shell.wheel += ui.input(|i| i.smooth_scroll_delta.y) / cell.y;
            let turn = shell.wheel.trunc();
            shell.wheel -= turn;
            let (n, up) = (turn.abs() as usize, turn > 0.0);
            if n == 0 {}
            else if told { let at = r.hover_pos().map_or((0, 0), place); for _ in 0..n { shell.tell(if up { 64 } else { 65 }, at, true); } }
            else if mode.contains(TermMode::ALT_SCREEN) { if let Some(k) = code(if up { Key::ArrowUp } else { Key::ArrowDown }, Modifiers::NONE, mode.contains(TermMode::APP_CURSOR)) { shell.send(k.repeat(n)); } }
            else { shell.term.lock().scroll_display(Scroll::Delta(turn as i32)); }
        }

        // The keyboard.
        let mut copy = false;
        if focus && !blocked && !egui::Popup::is_any_open(ui.ctx()) {
            let mut typed: Vec<u8> = vec![];
            for event in events {
                match event {
                    Event::Text(text) => { if ui.input(|i| i.modifiers.alt) { typed.push(0x1b); } typed.extend(text.as_bytes()); }
                    Event::Copy => if shift { copy = true } else { typed.push(0x03) },
                    Event::Cut => if !shift { typed.push(0x18) },
                    Event::Paste(text) => if shift || std::mem::take(&mut t.paste) { shell.send(std::mem::take(&mut typed)); shell.term.lock().scroll_display(Scroll::Bottom); shell.paste(&text); } else { typed.push(0x16) },
                    Event::Key { key: Key::Insert, pressed: true, modifiers, .. } if modifiers.shift => { t.paste = true; ui.ctx().send_viewport_cmd(ViewportCommand::RequestPaste); }
                    Event::Key { key, pressed: true, modifiers: Modifiers { shift: true, ctrl: false, alt: false, .. }, .. } if matches!(key, Key::PageUp | Key::PageDown | Key::Home | Key::End) && !mode.contains(TermMode::ALT_SCREEN) => {
                        shell.term.lock().scroll_display(match key { Key::PageUp => Scroll::PageUp, Key::PageDown => Scroll::PageDown, Key::Home => Scroll::Top, _ => Scroll::Bottom });
                    }
                    Event::Key { key, pressed: true, modifiers, .. } => if let Some(k) = code(key, modifiers, mode.contains(TermMode::APP_CURSOR)) { typed.extend(k); },
                    _ => {}
                }
            }
            if !typed.is_empty() {
                let mut term = shell.term.lock();
                term.selection = None;
                term.scroll_display(Scroll::Bottom);
                drop(term);
                shell.send(typed);
            }
        }
        let mut problem = None;
        if !told { r.context_menu(|ui| {
            ui.set_min_width(190.0);
            let some = shell.term.lock().selection.as_ref().is_some_and(|s| !s.is_empty());
            if item(ui, some, "Copy", "Ctrl+Shift+C") { copy = true; t.focus = true; }
            if item(ui, true, "Paste", "Ctrl+Shift+V") { (t.paste, t.focus) = (true, true); ui.ctx().send_viewport_cmd(ViewportCommand::RequestPaste); }
            ui.separator();
            if item(ui, dir.is_absolute() && shell.running().is_none(), "Go to Open Folder", "") { problem = shell.go(&dir).err(); t.focus = true; }
        }); }
        if copy && let Some(text) = shell.term.lock().selection_to_string() { ui.ctx().copy_text(text); }

        // The picture.
        let (runs, cursor) = runs(&shell.term.lock(), focus, ui.visuals().selection.bg_fill);
        let paint = ui.painter().with_clip_rect(area);
        paint.rect_filled(area, 4.0, BACK);
        let corner = |line: usize, column: usize| inside.min + vec2(column as f32 * cell.x, line as f32 * cell.y);
        for run in &runs { if run.look.back != BACK { paint.rect_filled(Rect::from_min_size(corner(run.line, run.column), vec2(run.cells as f32 * cell.x, cell.y)), 0.0, run.look.back); } }
        for run in runs {
            let line = |on: bool| if on { Stroke::new(1.0_f32, run.look.text) } else { Stroke::NONE };
            let text = if run.look.under || run.look.strike { &run.text[..] } else { run.text.trim_end() };
            if text.is_empty() { continue; }
            let format = egui::TextFormat { font_id: font.clone(), color: run.look.text, italics: run.look.italic, underline: line(run.look.under), strikethrough: line(run.look.strike), ..Default::default() };
            let galley = paint.layout_job(egui::text::LayoutJob::single_section(text.into(), format));
            paint.galley(corner(run.line, run.column), galley, run.look.text);
        }
        if let Some((shape, line, column)) = cursor {
            let whole = Rect::from_min_size(corner(line, column), cell);
            match shape {
                CursorShape::HollowBlock => { paint.rect_stroke(whole, 0.0, Stroke::new(1.0_f32, TEXT.gamma_multiply(0.6)), egui::StrokeKind::Inside); }
                CursorShape::Beam => { paint.rect_filled(whole.with_max_x(whole.left() + 2.0), 0.0, TEXT); }
                CursorShape::Underline => { paint.rect_filled(whole.with_min_y(whole.bottom() - 2.0), 0.0, TEXT); }
                _ => {}
            }
        }
        if let Some(text) = problem { self.status = text.into(); }
    }
}

/// Prompts like signs that the font here does not have: takes them from an installed one.
fn sign_font(ctx: &Context) {
    let Ok(out) = Command::new("fc-match").args(["-f", "%{file}", "monospace:charset=e0b0"]).output() else { return };
    let Ok(data) = std::fs::read(String::from_utf8_lossy(&out.stdout).trim()) else { return };
    if !data.starts_with(&[0, 1, 0, 0]) && !data.starts_with(b"OTTO") { return; }
    use egui::epaint::text::{FontData, FontInsert, FontPriority, InsertFontFamily};
    ctx.add_font(FontInsert::new("signs", FontData::from_owned(data), vec![InsertFontFamily { family: egui::FontFamily::Monospace, priority: FontPriority::Lowest }]));
}

#[cfg(test)]
mod tests {
    use super::*;
    use alacritty_terminal::index::Line;
    use std::time::{Duration, Instant};

    #[test]
    fn keys() {
        let get = |k, m, a| String::from_utf8(code(k, m, a).unwrap()).unwrap();
        assert_eq!(get(Key::C, Modifiers::CTRL, false), "\x03");
        assert_eq!(get(Key::W, Modifiers::CTRL | Modifiers::ALT, false), "\x1b\x17");
        assert_eq!((get(Key::ArrowUp, Modifiers::NONE, false), get(Key::ArrowUp, Modifiers::NONE, true), get(Key::ArrowLeft, Modifiers::CTRL, true)), ("\x1b[A".into(), "\x1bOA".into(), "\x1b[1;5D".into()));
        assert_eq!((get(Key::Delete, Modifiers::NONE, false), get(Key::F5, Modifiers::SHIFT, false), get(Key::Tab, Modifiers::SHIFT, false)), ("\x1b[3~".into(), "\x1b[15;2~".into(), "\x1b[Z".into()));
        assert!(code(Key::A, Modifiers::NONE, false).is_none() && code(Key::A, Modifiers::SHIFT, false).is_none());
    }

    #[test]
    fn colors_and_names() {
        assert_eq!((color(16), color(196), color(231), color(255)), (Color32::BLACK, Color32::from_rgb(255, 0, 0), Color32::WHITE, Color32::from_gray(238)));
        assert_eq!(quoted(Path::new("/a/it's $(x)")).unwrap(), r"'/a/it'\''s $(x)'");
        assert!(quoted(Path::new("/a\nreboot")).is_none() && quoted(Path::new("/a\x15b")).is_none());
    }

    fn until(what: &str, f: impl Fn() -> bool) {
        let start = Instant::now();
        while !f() { assert!(start.elapsed() < Duration::from_secs(10), "{what}"); std::thread::sleep(Duration::from_millis(20)); }
    }

    #[test]
    fn a_shell() {
        let dir = std::env::temp_dir().join(format!("rivet-terminal-{}", std::process::id()));
        let odd = dir.join("it's $(touch bad) ; x");
        std::fs::create_dir_all(&odd).unwrap();
        let mut shell = Shell::start(&Context::default(), &dir, Some("/bin/sh")).unwrap();
        until("starts in the folder", || shell.folder().as_deref() == Some(&dir));
        shell.resize((100, 10), vec2(8.0, 16.0));
        shell.send("stty size > size; echo a$((6*7))b\r");
        until("answers", || shell.term.lock().bounds_to_string(Point::new(Line(0), Column(0)), Point::new(Line(9), Column(99))).contains("a42b"));
        assert_eq!(std::fs::read_to_string(dir.join("size")).unwrap(), "10 100\n");
        assert!(shell.running().is_none());
        shell.send("");
        shell.paste("echo one > pasted\necho two >> pasted\n");
        shell.send("\r"); // most shells wait for it after a paste
        until("pastes", || std::fs::read_to_string(dir.join("pasted")).is_ok_and(|t| t == "one\ntwo\n"));
        shell.go(&odd).unwrap();
        until("goes", || shell.folder().as_deref() == Some(&odd));
        assert!(!odd.join("bad").exists() && !dir.join("bad").exists());
        shell.send("sleep 77\r");
        until("runs", || shell.running().as_deref() == Some("sleep"));
        assert!(shell.go(&dir).is_err());
        shell.send("\x03");
        until("stops", || shell.running().is_none());
        shell.send("exit\r");
        until("ends", || shell.ended.load(Relaxed));
        let other = Shell::start(&Context::default(), &dir, Some("/bin/sh")).unwrap();
        let pid = other.pid;
        drop(other);
        until("is ended", || !Path::new(&format!("/proc/{pid}")).exists());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
