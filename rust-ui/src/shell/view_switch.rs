//! The switch between a project's code and its wiring, first in the top row of both views.
use super::*;

/// Opens the code and the wiring. macOS types symbols with Option, which is Alt elsewhere.
pub(super) const KEYS: [&str; 2] = if cfg!(target_os = "macos") { ["Cmd+1", "Cmd+2"] } else { ["Alt+1", "Alt+2"] };
pub(crate) const MODIFIER: Modifiers = if cfg!(target_os = "macos") { Modifiers::MAC_CMD } else { Modifiers::ALT };
const HEIGHT: f32 = 28.;
/// Leaves room for file tabs or wiring tools when the workspace is narrow.
const LABELS: f32 = 560.;

fn code_icon(p: &Painter, c: Pos2, stroke: Stroke) {
    for side in [-1., 1.] {
        let points = [vec2(side * 3.6, -3.6), vec2(side * 7.2, 0.), vec2(side * 3.6, 3.6)];
        p.add(Shape::line(points.map(|d| c + d).into(), stroke));
    }
    p.line_segment([c + vec2(-1.4, 5.), c + vec2(1.4, -5.)], stroke);
}

/// Two pins with a wire between them.
fn wiring_icon(p: &Painter, c: Pos2, stroke: Stroke) {
    let wire = [vec2(-3.6, -3.6), vec2(0., -3.6), vec2(0., 3.6), vec2(3.6, 3.6)];
    p.add(Shape::line(wire.map(|d| c + d).into(), stroke));
    for side in [-1., 1.] {
        p.circle_stroke(c + vec2(side * 5.6, side * 3.6), 2., stroke);
    }
}

/// Alt with the number pad types characters on Windows, such as Ω with Alt+234.
#[cfg(windows)]
fn types_character(key: Key) -> bool {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_NUMPAD1, VK_NUMPAD2};
    let pad = if key == Key::Num1 { VK_NUMPAD1 } else { VK_NUMPAD2 };
    // SAFETY: only reads the state of one key. The sign says that it is down.
    unsafe { GetAsyncKeyState(pad.into()) < 0 }
}
#[cfg(not(windows))]
fn types_character(_: Key) -> bool {
    false
}

/// Takes the shortcut for a view, and the digit it would type. True asks for the wiring.
pub(crate) fn pressed(ctx: &Context) -> Option<bool> {
    ctx.input_mut(|input| {
        let (index, key) = input.events.iter().enumerate().find_map(|(index, event)| match event {
            Event::Key { key: key @ (Key::Num1 | Key::Num2), pressed: true, modifiers, .. }
                if modifiers.matches_exact(MODIFIER) && !types_character(*key) =>
            {
                Some((index, *key))
            }
            _ => None,
        })?;
        input.events.remove(index);
        if matches!(input.events.get(index), Some(Event::Text(_))) {
            input.events.remove(index);
        }
        Some(key == Key::Num2)
    })
}

impl App {
    /// Shows the wiring or the code, with the side panel that belongs to it.
    pub fn show_wiring(&mut self, wiring: bool) {
        self.wiring = wiring;
        self.panes.section = if self.monitor.debugging() {
            DEBUGGER
        } else if self.monitor.sample.ready {
            1
        } else if wiring {
            0
        } else {
            2
        };
    }
    pub fn open_view(&mut self, wiring: bool) {
        if self.wiring == wiring {
            return;
        }
        if self.project.graph.is_some() {
            self.show_wiring(wiring);
        } else {
            self.notice = "This sketch has no wiring yet. Use Project → Add wiring to sketch.".into();
        }
    }
    /// Draws the switch and returns the width it takes from the top row. Nothing without wiring.
    pub(super) fn view_switch(&mut self, ui: &mut Ui) -> f32 {
        if self.project.graph.is_none() {
            return 0.;
        }
        let area = ui.max_rect();
        let p = ui.painter().clone();
        let font = FontId::monospace(12.5);
        let labels = ["Code", "Wiring"];
        let width = |label: &str| {
            if area.width() < LABELS {
                34.
            } else {
                (p.layout_no_wrap(label.into(), font.clone(), INK).size().x + 42.).ceil()
            }
        };
        let widths = labels.map(width);
        let frame = Rect::from_min_size(area.min + vec2(8., 5.), vec2(widths[0] + widths[1], HEIGHT));
        p.rect(frame, 3., FIELD, BUTTON_BORDER, StrokeKind::Inside);

        let code = Rect::from_min_size(frame.min, vec2(widths[0], HEIGHT));
        let wires = Rect::from_min_size(code.right_top(), vec2(widths[1], HEIGHT));
        let slots = [code, wires].map(|slot| {
            let name = labels[usize::from(slot.left() > code.left())];
            ui.interact(slot, Id::new(("view", name)), Sense::click())
        });
        for (slot, wiring) in slots.iter().zip([false, true]) {
            if slot.clicked() {
                self.open_view(wiring);
            }
        }
        // The highlight slides, so the eye follows what changed.
        let at = ui.ctx().animate_bool_with_time(Id::new("view-switch"), self.wiring, 0.12);
        let lit = Rect::from_min_max(code.min.lerp(wires.min, at), code.max.lerp(wires.max, at));
        let edge = Stroke::new(1_f32, TEAL.gamma_multiply(0.5));
        p.rect(lit, 3., TEAL.gamma_multiply(0.14), edge, StrokeKind::Inside);

        for (index, slot) in slots.into_iter().enumerate() {
            let (label, wiring) = (labels[index], index == 1);
            let selected = self.wiring == wiring;
            let enabled = ui.is_enabled();
            slot.widget_info(|| WidgetInfo::selected(WidgetType::SelectableLabel, enabled, selected, label));
            let hot = enabled && (slot.hovered() || slot.has_focus());
            if hot && !selected {
                p.rect_filled(slot.rect.shrink(2.), 2., rgb(0x292a2d));
            }
            let color = if selected || hot { Color32::WHITE } else { MUTED };
            let stroke = Stroke::new(1.4_f32, if selected { TEAL } else { color });
            let named = area.width() >= LABELS;
            let icon = if named { slot.rect.left_center() + vec2(18., 0.) } else { slot.rect.center() };
            if wiring {
                wiring_icon(&p, icon, stroke)
            } else {
                code_icon(&p, icon, stroke)
            }
            if named {
                let at = slot.rect.left_center() + vec2(32., 0.);
                text(&p, at, Align2::LEFT_CENTER, label, 12.5, color);
            }
            slot.on_hover_cursor(CursorIcon::PointingHand).on_hover_text(format!("{label} · {}", KEYS[index]));
        }
        frame.right() - area.left() + 6.
    }
}
