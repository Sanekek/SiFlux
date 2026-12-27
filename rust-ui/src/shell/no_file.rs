//! What the editor says while no file is open.
use super::{palette::Palette, *};

const ICON: Vec2 = vec2(26., 34.);
const GAP: f32 = 16.;
const LINE: f32 = 25.;

/// A sheet with a folded corner.
fn file_icon(p: &Painter, c: Pos2, color: Color32) {
    let (side, end, fold) = (ICON.x / 2., ICON.y / 2., 9.);
    let sheet =
        [vec2(-side, -end), vec2(side - fold, -end), vec2(side, fold - end), vec2(side, end), vec2(-side, end)];
    let stroke = Stroke::new(1.4_f32, color);
    p.add(Shape::closed_line(sheet.map(|d| c + d).into(), stroke));
    let corner = [vec2(side - fold, -end), vec2(side - fold, fold - end), vec2(side, fold - end)];
    p.add(Shape::line(corner.map(|d| c + d).into(), stroke));
}

impl App {
    /// Says how to open a file. A click searches for one.
    pub(super) fn no_file(&mut self, ui: &mut Ui) {
        let layout = &self.panes.layout;
        let listed = layout.left && self.panes.section == FILES && !layout.collapsed;
        let keys = Shortcut::GoToFile.label(ui.ctx());
        // Each line can end with the keys.
        let lines: &[(&str, bool)] = match (listed, keys.is_empty()) {
            (true, false) => &[("Click a file on the left", false), ("or press", true)],
            (true, true) => &[("Click a file on the left", false)],
            (false, false) => &[("Press", true), ("to open a file", false)],
            (false, true) => &[("Click here to open a file", false)],
        };
        let area = ui.max_rect();
        let rows = LINE * lines.len() as f32;
        // A tall output panel can leave little room.
        let head = if area.height() >= ICON.y + GAP + rows + 16. { ICON.y + GAP } else { 0. };
        let place = Rect::from_center_size(area.center(), vec2(area.width().min(200.), head + rows));
        let button = ui.interact(place, ui.id().with("no-file"), Sense::click());
        let said: Vec<_> =
            lines.iter().map(|&(line, key)| if key { format!("{line} {keys}") } else { line.into() }).collect();
        button.widget_info(|| WidgetInfo::labeled(WidgetType::Button, ui.is_enabled(), said.join(" ")));

        let hot = button.hovered() || button.has_focus();
        let p = ui.painter();
        if head > 0. {
            let color = if hot { crate::theme::ICON } else { rgb(0x54575b) };
            file_icon(p, place.center_top() + vec2(0., ICON.y / 2.), color);
        }
        let color = if hot { INK } else { DETAIL };
        for (row, &(line, key)) in lines.iter().enumerate() {
            let center = pos2(place.center().x, place.top() + head + LINE * (row as f32 + 0.5));
            let line = p.layout_no_wrap(line.into(), FontId::monospace(13.), color);
            let line_size = line.size();
            if !key {
                p.galley(center - line_size / 2., line, color);
                continue;
            }
            let ink = if hot { INK } else { MUTED };
            let keys = p.layout_no_wrap(keys.clone(), FontId::monospace(11.5), ink);
            let cap = keys.size() + vec2(12., 5.);
            let left = center.x - (line_size.x + 9. + cap.x) / 2.;
            p.galley(pos2(left, center.y - line_size.y / 2.), line, color);
            let cap = Align2::LEFT_CENTER.anchor_size(pos2(left + line_size.x + 9., center.y), cap);
            let border = if hot { rgb(0x54575b) } else { BORDER };
            p.rect(cap, 2., rgb(0x202227), Stroke::new(1_f32, border), StrokeKind::Inside);
            p.galley(cap.center() - keys.size() / 2., keys, ink);
        }
        if button.on_hover_cursor(CursorIcon::PointingHand).clicked() {
            self.palette = Some(Palette::new(false));
        }
    }
}
