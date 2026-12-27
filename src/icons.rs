//! The icon view: the entries as a grid of big icons with their names below.
use crate::{App, groups::Grid};
use eframe::egui::{self, Align, Align2, FontId, Rect, Sense, pos2, scroll_area::ScrollSource, text::LayoutJob, vec2};

const CELL: egui::Vec2 = vec2(116.0, 104.0);

impl App {
    pub fn icons(&mut self, ui: &mut egui::Ui) {
        let entries = self.entries.clone();
        let mut opened = None;
        self.empty_space(ui);
        let view = ui.available_rect_before_wrap();
        let area = view.size();
        self.sweep_scroll(ui, view);
        let mut origin = view.min;
        self.columns = ((area.x - 12.0) / CELL.x).max(1.0) as usize;
        self.page = (area.y / CELL.y).max(1.0) as usize * self.columns;
        let columns = self.columns;
        let scroll = std::mem::take(&mut self.scroll);
        let grid = Grid::new(&self.groups, columns, CELL);
        egui::ScrollArea::vertical().auto_shrink(false).scroll_source(ScrollSource { drag: false, ..ScrollSource::ALL }).show_viewport(ui, |ui, seen| {
            let start = ui.min_rect().min;
            origin = start;
            ui.set_height(grid.height);
            let place = |i: usize| grid.place(i).translate(start.to_vec2());
            for (title, top, count) in grid.titles() {
                let at = start + vec2(8.0, top + Grid::HEAD / 2.0);
                let r = ui.painter().text(at, Align2::LEFT_CENTER, title, FontId::proportional(13.0), ui.visuals().strong_text_color());
                ui.painter().text(pos2(r.right() + 8.0, at.y), Align2::LEFT_CENTER, count, FontId::proportional(13.0), ui.visuals().weak_text_color());
            }
            if scroll && let Some(i) = self.cursor { ui.scroll_to_rect(place(i), None); }
            for i in grid.between(seen.min.y, seen.max.y) {
                let Some(e) = entries.get(i) else { continue };
                let rect = place(i).shrink(3.0);
                let r = ui.interact(rect, ui.id().with(&e.path), Sense::click_and_drag());
                let (marked, visuals) = (self.selected.contains(&e.path), ui.visuals());
                if marked { ui.painter().rect_filled(rect, 5.0, visuals.selection.bg_fill); }
                else if r.hovered() { ui.painter().rect_filled(rect, 5.0, visuals.widgets.hovered.weak_bg_fill); }
                let middle = pos2(rect.center().x, rect.top() + 32.0);
                self.draw_entry(ui, Rect::from_center_size(middle, vec2(98.0, 54.0)), Rect::from_center_size(middle, vec2(54.0, 48.0)), &e.path, &e.name, e.is_dir);
                let color = if marked { visuals.strong_text_color() } else { visuals.text_color() };
                let mut job = LayoutJob::simple(e.name.clone(), FontId::proportional(13.0), color, rect.width() - 8.0);
                (job.halign, job.wrap.max_rows, job.wrap.break_anywhere) = (Align::Center, 2, !e.name.contains(' '));
                let name = ui.painter().layout_job(job);
                let short = name.elided;
                let at = pos2(rect.center().x, rect.top() + 62.0);
                let shown = Rect::from_center_size(middle, vec2(60.0, 54.0)).union(name.rect.translate(at.to_vec2()));
                ui.painter().galley(at, name, color);
                self.clicks(&r, i, shown, &mut opened);
                match self.found_in(e) {
                    Some(place) => { r.on_hover_text([e.name.as_str(), &place, e.hit.as_deref().unwrap_or("")].into_iter().filter(|t| !t.is_empty()).collect::<Vec<_>>().join("\n")); }
                    None => if short { r.on_hover_text(&e.name); }
                }
            }
        });
        self.sweep_over(ui, view, origin, |b| {
            // What counts is the middle of a cell, where the icon and the name are.
            grid.between(b.top(), b.bottom()).into_iter().filter(|i| grid.place(*i).shrink2(vec2(22.0, 8.0)).intersects(b)).collect()
        });
        if let Some(path) = opened { self.open_entry(path); }
    }
}
