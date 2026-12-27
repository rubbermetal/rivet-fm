//! Selecting with a box: a drag that starts beside the names draws it, and the entries that it touches are selected.
use crate::App;
use eframe::egui::{Context, Key, Modifiers, Pos2, Rect, Stroke, StrokeKind, Ui, Vec2, style::ScrollAnimation, vec2};
use std::collections::HashSet;
use std::path::PathBuf;

pub struct Sweep {
    pane: u64,
    press: Pos2,        // where the button went down, in the window
    from: Option<Vec2>, // the same in the list, which may scroll meanwhile
    old: Vec<PathBuf>,  // what was selected before
    keys: Modifiers,
}

impl Sweep {
    /// With Shift the entries in the box are added, with Ctrl they change, otherwise they are all there is.
    fn selection(&self, hit: Vec<PathBuf>) -> Vec<PathBuf> {
        if !self.keys.shift && !self.keys.command { return hit; }
        let (new, old) = (hit.iter().collect::<HashSet<_>>(), self.old.iter().collect::<HashSet<_>>());
        let kept = self.old.iter().filter(|p| self.keys.shift || !new.contains(p));
        kept.chain(hit.iter().filter(|p| !old.contains(p))).cloned().collect()
    }
}

impl App {
    pub fn start_sweep(&mut self, ctx: &Context) {
        let (press, keys) = ctx.input(|i| (i.pointer.press_origin(), i.modifiers));
        if let Some(press) = press { self.sweep = Some(Sweep { pane: self.pane, press, from: None, old: self.selected.clone(), keys }); }
    }

    /// Escape puts the old selection back, letting go ends it. Call it before anything is drawn.
    pub fn follow_sweep(&mut self, ctx: &Context) {
        if self.sweep.is_none() { return; }
        if self.dialog.is_some() || !ctx.input(|i| i.pointer.primary_down()) { self.sweep = None; }
        else if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) && let Some(s) = self.sweep.take() { self.selected = s.old; }
    }

    /// Scrolls when the mouse is above or below the list, faster when it is farther away. Call it before the list is drawn.
    pub fn sweep_scroll(&self, ui: &Ui, area: Rect) {
        if self.sweep.as_ref().is_none_or(|s| s.pane != self.pane) { return; }
        let Some(at) = ui.input(|i| i.pointer.latest_pos()) else { return };
        let beyond = (at.y - area.bottom()).max(0.0) + (at.y - area.top()).min(0.0);
        if beyond == 0.0 { return; }
        let speed = (beyond.abs() * 12.0 + 120.0).min(3000.0) * beyond.signum();
        ui.scroll_with_delta_animation(vec2(0.0, -speed * ui.input(|i| i.stable_dt.min(0.1))), ScrollAnimation::none());
        ui.ctx().request_repaint();
    }

    /// Selects what the box touches, and draws it. `origin`: where the list begins, which is above `area` when it is scrolled down.
    /// `touched` gets the box, seen from there, and tells the numbers of the entries, in order.
    pub fn sweep_over(&mut self, ui: &Ui, area: Rect, origin: Pos2, touched: impl Fn(Rect) -> Vec<usize>) {
        let Some(s) = self.sweep.as_mut().filter(|s| s.pane == self.pane) else { return };
        let Some(at) = ui.input(|i| i.pointer.latest_pos()) else { return };
        let from = *s.from.get_or_insert(s.press - origin);
        let to = area.clamp(at) - origin;
        let hit = touched(Rect::from_two_pos(from.to_pos2(), to.to_pos2()));
        self.selected = s.selection(hit.iter().filter_map(|i| Some(self.entries.get(*i)?.path.clone())).collect());
        let (first, last) = (hit.first().copied(), hit.last().copied());
        (self.anchor, self.cursor) = if to.y < from.y { (last, first) } else { (first, last) };
        let v = ui.visuals();
        let rect = Rect::from_two_pos(origin + from, origin + to);
        let painter = ui.painter().with_clip_rect(area);
        painter.rect(rect, 2.0, v.selection.bg_fill.gamma_multiply(0.25), Stroke::new(1.0_f32, v.selection.stroke.color.gamma_multiply(0.6)), StrokeKind::Inside);
        // The rows were drawn before this was known.
        ui.ctx().request_repaint();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys() {
        let paths = |t: &str| t.chars().map(|c| PathBuf::from(c.to_string())).collect::<Vec<_>>();
        let sweep = |keys| Sweep { pane: 0, press: Pos2::ZERO, from: None, old: paths("abc"), keys }.selection(paths("cd"));
        assert_eq!(sweep(Modifiers::NONE), paths("cd"));
        assert_eq!(sweep(Modifiers::SHIFT), paths("abcd"));
        assert_eq!(sweep(Modifiers::COMMAND), paths("abd"));
    }
}
