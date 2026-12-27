//! Split view: a second pane beside the first. The pane in use lives in App itself, the other one in App::other; changing panes swaps them.
use crate::{App, tabs::{Tab, swap_pane}};
use eframe::egui::{self, Align2, CursorIcon, FocusDirection, FontId, Key, Modifiers, Order, Rect, Sense, Stroke, Ui, UiBuilder, pos2, vec2};

const GAP: f32 = 11.0;

impl App {
    /// Runs something as if the other pane were the one in use.
    pub fn with_other(&mut self, run: impl FnOnce(&mut App)) {
        let Some(mut other) = self.other.take() else { return };
        swap_pane!(self, other);
        run(self);
        swap_pane!(self, other);
        self.other = Some(other);
    }

    /// Splits the view, with the same folder in the new pane; or closes the pane that is not in use.
    pub fn toggle_split(&mut self) {
        self.other = if self.other.is_some() { None } else {
            let id = self.new_id();
            Some(Box::new(Tab::new(id, self.dir.clone(), self.icon_view, self.sort, self.descending)))
        };
        self.right = false;
        if self.other.is_some() { self.swap_panes(); self.reload(); }
    }

    fn swap_panes(&mut self) {
        let Some(other) = &mut self.other else { return };
        swap_pane!(self, other);
        self.right = !self.right;
        self.scroll = false;
    }

    /// Puts the other pane in use. A text field or a menu of the old one must not go on in it.
    fn change_pane(&mut self, ctx: &egui::Context) {
        self.swap_panes();
        egui::Popup::close_all(ctx);
        ctx.memory_mut(|m| { m.move_focus(FocusDirection::None); m.stop_text_input(); });
    }

    /// Tab changes panes, and so does pressing a mouse button in the other one, before the press does anything else.
    pub fn choose_pane(&mut self, ctx: &egui::Context) {
        if self.dialog.is_some() || self.other.is_none() { return; }
        if !ctx.wants_keyboard_input() && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Tab)) { return self.change_pane(ctx); }
        let Some(at) = ctx.input(|i| if i.pointer.any_pressed() { i.pointer.interact_pos() } else { None }) else { return };
        let menu = ctx.layer_id_at(at).is_some_and(|l| l.order != Order::Background);
        if !menu && self.other_area.is_some_and(|a| a.contains(at)) { self.change_pane(ctx); }
    }

    pub fn panes(&mut self, ui: &mut Ui) {
        let all = ui.available_rect_before_wrap();
        self.other_area = None;
        if self.other.is_none() { return self.pane(ui, all, None); }
        let room = all.width() - GAP;
        let middle = all.left() + (room * self.share).round() + GAP / 2.0;
        let line = Rect::from_center_size(pos2(middle, all.center().y), vec2(GAP - 2.0, all.height()));
        let r = ui.interact(line, ui.id().with("divider"), Sense::drag()).on_hover_and_drag_cursor(CursorIcon::ResizeHorizontal);
        if r.dragged() && let Some(p) = r.interact_pointer_pos() { self.share = ((p.x - all.left() - GAP / 2.0) / room).clamp(0.25, 0.75); }
        let v = ui.visuals();
        let stroke = if r.dragged() || r.hovered() { Stroke::new(2.0_f32, v.selection.bg_fill) } else { v.widgets.noninteractive.bg_stroke };
        ui.painter().vline(middle, all.y_range(), stroke);
        let (left, right) = (Rect::from_min_max(all.min, pos2(middle - GAP / 2.0, all.bottom())), Rect::from_min_max(pos2(middle + GAP / 2.0, all.top()), all.max));
        let (mine, its) = if self.right { (right, left) } else { (left, right) };
        let tab = self.tab_id();
        self.pane(ui, mine, Some(true));
        // A menu in the first one may have closed the split or gone to another tab.
        if self.other.is_none() || self.tab_id() != tab { return; }
        self.other_area = Some(its);
        let fits = (self.columns, self.page);
        self.with_other(|app| app.pane(ui, its, Some(false)));
        (self.columns, self.page) = fits;
    }

    /// One pane. `split`: whether it is the one in use, when there are two.
    /// Its id does not depend on what is drawn first: a click is a press and a release on the same id, and the press may change the order.
    fn pane(&mut self, ui: &mut Ui, area: Rect, split: Option<bool>) {
        ui.scope_builder(UiBuilder::new().id(egui::Id::new(("pane", self.pane))).max_rect(area), |ui| {
            ui.set_clip_rect(area.intersect(ui.clip_rect()));
            if self.search.is_none() { self.drop_here(area, &self.dir.clone()); }
            if let Some(used) = split { self.pane_title(ui, used); }
            if split == Some(false) {
                let v = ui.visuals_mut();
                v.selection.bg_fill = v.widgets.inactive.weak_bg_fill;
            }
            if self.icon_view { self.icons(ui) } else { self.list(ui) }
        });
    }

    fn pane_title(&self, ui: &mut Ui, used: bool) {
        let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::hover());
        let v = ui.visuals();
        let color = if used { v.strong_text_color() } else { v.weak_text_color() };
        // The end of a long path says more than its start.
        let path = self.dir.display().to_string();
        let mut text = ui.painter().layout_no_wrap(path.clone(), FontId::proportional(13.0), color);
        let mut rest = &path[..];
        while text.size().x > rect.width() - 12.0 && let Some(i) = rest.char_indices().skip(1).map(|(i, _)| i).find(|i| rest[*i..].starts_with('/')).or(rest.char_indices().nth(1).map(|(i, _)| i)) {
            rest = &rest[i..];
            text = ui.painter().layout_no_wrap(format!("…{rest}"), FontId::proportional(13.0), color);
        }
        let at = Align2::LEFT_CENTER.anchor_size(rect.left_center() + vec2(6.0, -1.0), text.size());
        ui.painter().galley(at.min, text, color);
        let stroke = if used { Stroke::new(2.0_f32, v.selection.bg_fill) } else { v.widgets.noninteractive.bg_stroke };
        ui.painter().hline(rect.x_range(), rect.bottom() - 1.0, stroke);
        if rest.len() < path.len() { r.on_hover_text(path); }
    }
}
