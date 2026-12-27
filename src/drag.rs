//! Dragging entries: onto a folder, a pane, a tab, a place or a step of the address, and from other programs into the window. drag_out.rs is for the way out.
//! Whatever can take them calls drop_here() while it is drawn; the last one under the mouse wins, so a folder wins from its pane.
use crate::{App, drag_out::{self, Out}, menu::item, parts::{link, transfer}};
use eframe::egui::{self, Align2, Context, CursorIcon, FontId, Id, Key, LayerId, Modifiers, Order, Pos2, Rect, Stroke, StrokeKind, vec2};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::path::{Path, PathBuf};
use std::sync::{Arc, atomic::Ordering::Relaxed};
use std::time::Duration;
use x11rb::{connection::Connection, protocol::xproto::ConnectionExt, rust_connection::RustConnection};

/// What is being dragged.
pub struct Drag {
    paths: Vec<PathBuf>,
    outside: bool,     // it comes from another program
    at: Option<Pos2>,
    over: Option<(PathBuf, Rect)>, // the folder that would get it now
    out: Option<Arc<Out>>, // follows it outside the window
}

enum Way { Move, Copy, Link }

/// What was let go over a folder and waits for the choice in the menu.
pub struct Dropped {
    paths: Vec<PathBuf>,
    dir: PathBuf,
    at: Pos2,
    fresh: bool,
}

/// Asks the X server where the mouse is: during a drag from another program the window gets no mouse events.
pub struct Mouse { x: RustConnection, root: u32, window: u32 }

impl Mouse {
    pub fn new(window: &impl HasWindowHandle) -> Option<Mouse> {
        let window = match window.window_handle().ok()?.as_raw() { RawWindowHandle::Xlib(w) => w.window as u32, RawWindowHandle::Xcb(w) => w.window.get(), _ => return None };
        let (x, screen) = x11rb::connect(None).ok()?;
        Some(Mouse { root: x.setup().roots[screen].root, x, window })
    }

    fn at(&self, ctx: &Context) -> Option<Pos2> {
        let p = self.x.query_pointer(self.window).ok()?.reply().ok()?;
        Some((vec2(p.win_x as f32, p.win_y as f32) / ctx.pixels_per_point()).to_pos2())
    }

    /// Whether it is over this window, and not over another one that covers it.
    fn inside(&self) -> bool { drag_out::under_mouse(&self.x, self.root).is_none_or(|(_, windows)| windows.contains(&self.window)) }
}

impl App {
    /// The selected entries go with the mouse.
    pub fn start_drag(&mut self, ctx: &Context) {
        if self.in_trash() { return; } // it would lose where it came from: Restore is the way
        let out = self.mouse.as_ref().map(|m| drag_out::start(&self.selected, m.window, ctx));
        self.drag = Some(Drag { paths: self.selected.clone(), outside: false, at: None, over: None, out });
    }

    /// Call it before anything is drawn.
    pub fn follow_drag(&mut self, ctx: &Context) {
        let paths = |files: Vec<Option<PathBuf>>| files.into_iter().flatten().collect::<Vec<_>>();
        let (hovered, dropped) = ctx.input(|i| (paths(i.raw.hovered_files.iter().map(|f| f.path.clone()).collect()), paths(i.raw.dropped_files.iter().map(|f| f.path.clone()).collect())));
        if self.dialog.is_some() { return self.cancel_drag(); }
        let outside = if dropped.is_empty() { hovered } else { dropped };
        if !outside.is_empty() {
            self.dropped = None;
            self.drag = Some(Drag { paths: outside, outside: true, at: self.mouse.as_ref().and_then(|m| m.at(ctx)), over: None, out: None });
            ctx.request_repaint_after(Duration::from_millis(30));
        } else if self.drag.as_ref().is_some_and(|d| d.outside) { self.drag = None; }
        if let Some(d) = &mut self.drag {
            d.over = None;
            if !d.outside { d.at = if self.mouse.as_ref().is_none_or(Mouse::inside) { ctx.input(|i| i.pointer.latest_pos()) } else { None }; }
            // Without a place, as when the X server does not tell, the open folder gets it.
            else if d.at.is_none() && self.dir.is_absolute() { d.over = Some((self.dir.clone(), Rect::NOTHING)); }
            if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) { self.cancel_drag(); }
        }
    }

    fn cancel_drag(&mut self) {
        if let Some(out) = self.drag.take().and_then(|d| d.out) { out.cancel.store(true, Relaxed); }
    }

    /// Whether a hint may show up under the mouse: not over the menu that asks to move or copy.
    pub fn can_hint(&self) -> bool { self.drag.is_none() && self.dropped.is_none() && self.sweep.is_none() }

    /// `rect` stands for the folder `dir`: what is let go there goes into it.
    pub fn drop_here(&mut self, rect: Rect, dir: &Path) {
        let Some(d) = &mut self.drag else { return };
        if dir.is_relative() { return; } // the trash
        if !d.at.is_some_and(|at| rect.contains(at)) { return; }
        // Not into itself, and not where everything is already.
        let fits = !d.paths.iter().any(|p| dir.starts_with(p)) && d.paths.iter().any(|p| p.parent() != Some(dir));
        d.over = fits.then(|| (dir.to_path_buf(), rect));
    }

    /// Shows the drag, and ends it when the button is let go. Call it after everything is drawn.
    pub fn finish_drag(&mut self, ctx: &Context) {
        self.drop_menu(ctx);
        let Some(d) = &self.drag else { return };
        let (ended, keys) = ctx.input(|i| (if d.outside { !i.raw.dropped_files.is_empty() } else { !i.pointer.primary_down() }, i.modifiers));
        if !ended {
            let v = &ctx.style().visuals;
            let painter = ctx.layer_painter(LayerId::new(Order::Tooltip, Id::new("drag")));
            if let Some((_, rect)) = &d.over { painter.rect(rect.shrink(1.0), 4.0, v.selection.bg_fill.gamma_multiply(0.25), Stroke::new(2.0_f32, v.selection.bg_fill), StrokeKind::Inside); }
            if d.outside { return; } // the other program shows what it drags
            if let Some(at) = d.at {
                let text = match &d.paths[..] { [one] => one.file_name().unwrap_or_default().to_string_lossy().into_owned(), many => format!("{} items", many.len()) };
                let text = painter.layout(text, FontId::proportional(13.0), v.strong_text_color(), 260.0);
                let place = Align2::LEFT_TOP.anchor_size(at + vec2(16.0, 14.0), text.size() + vec2(16.0, 8.0));
                painter.rect(place, 4.0, v.window_fill, v.window_stroke, StrokeKind::Inside);
                painter.galley(place.min + vec2(8.0, 4.0), text, v.strong_text_color());
            }
            ctx.set_cursor_icon(if d.over.is_some() || d.out.as_ref().is_some_and(|o| o.taken.load(Relaxed)) { CursorIcon::Grabbing } else { CursorIcon::NoDrop });
            return;
        }
        let Some(d) = self.drag.take() else { return };
        let Some((dir, _)) = d.over else { return };
        // The keys are known only when this window had them all along.
        if !d.outside && keys.shift && keys.command { self.bring(Way::Link, &d.paths, &dir) }
        else if !d.outside && keys.shift { self.bring(Way::Move, &d.paths, &dir) }
        else if !d.outside && keys.command { self.bring(Way::Copy, &d.paths, &dir) }
        else { self.dropped = Some(Dropped { paths: d.paths, dir, at: d.at.unwrap_or(ctx.content_rect().center()), fresh: true }); }
        ctx.request_repaint();
    }

    /// Move, copy or link? Asked where it was let go.
    fn drop_menu(&mut self, ctx: &Context) {
        let Some(d) = &mut self.dropped else { return };
        let fresh = std::mem::take(&mut d.fresh);
        let name = d.dir.file_name().map_or("/".into(), |n| n.to_string_lossy().into_owned());
        let mut choice: Option<Option<Way>> = None;
        let r = egui::Area::new(Id::new("drop menu")).order(Order::Foreground).fixed_pos(d.at).constrain(true).show(ctx, |ui| {
            egui::Frame::menu(ui.style()).show(ui, |ui| ui.with_layout(egui::Layout::top_down_justified(egui::Align::Min), |ui| {
                ui.set_width(180.0);
                ui.style_mut().visuals.widgets.inactive.weak_bg_fill = egui::Color32::TRANSPARENT;
                ui.add(egui::Label::new(egui::RichText::new(format!("Into {name}")).weak()).truncate());
                ui.separator();
                if item(ui, true, "Move Here", "Shift") { choice = Some(Some(Way::Move)); }
                if item(ui, true, "Copy Here", "Ctrl") { choice = Some(Some(Way::Copy)); }
                if item(ui, true, "Link Here", "Ctrl+Shift") { choice = Some(Some(Way::Link)); }
                ui.separator();
                if item(ui, true, "Cancel", "Esc") { choice = Some(None); }
            }));
        }).response;
        let away = !fresh && ctx.input(|i| i.pointer.any_pressed() && i.pointer.interact_pos().is_some_and(|p| !r.rect.contains(p)));
        if away || ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) { choice = Some(None); }
        if let Some(choice) = choice && let Some(d) = self.dropped.take() && let Some(way) = choice { self.bring(way, &d.paths, &d.dir); }
    }

    fn bring(&mut self, way: Way, paths: &[PathBuf], dir: &Path) {
        match way { Way::Move => transfer::bring(self, paths, dir, true), Way::Copy => transfer::bring(self, paths, dir, false), Way::Link => link::here(self, paths, dir) }
    }
}
