//! The switch between a project's code, its wiring and both, first in the top row.
use super::*;

/// What the middle of the window shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum View {
    Code,
    Wiring,
    /// The code on the left and the wiring on the right.
    Both,
}

pub(super) const VIEWS: [(View, &str); 3] =
    [(View::Code, "Code"), (View::Wiring, "Wiring"), (View::Both, "Code and wiring")];
/// Opens each view. macOS types symbols with Option, which is Alt elsewhere.
pub(super) const KEYS: [&str; 3] =
    if cfg!(target_os = "macos") { ["Cmd+1", "Cmd+2", "Cmd+3"] } else { ["Alt+1", "Alt+2", "Alt+3"] };
pub(crate) const MODIFIER: Modifiers = if cfg!(target_os = "macos") { Modifiers::MAC_CMD } else { Modifiers::ALT };
const HEIGHT: f32 = 28.;
/// Leaves room for file tabs or wiring tools when the workspace is narrow.
const LABELS: f32 = 560.;
/// The least width of each side when both are shown.
pub(super) const SIDE: f32 = 270.;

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

/// A frame with a line down the middle.
fn both_icon(p: &Painter, c: Pos2, stroke: Stroke) {
    let frame = Rect::from_center_size(c, vec2(15., 11.));
    p.rect_stroke(frame, 1., stroke, StrokeKind::Middle);
    p.vline(c.x, frame.y_range(), stroke);
}

/// Alt with the number pad types characters on Windows, such as Ω with Alt+234.
#[cfg(windows)]
fn types_character(key: Key) -> bool {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_NUMPAD1, VK_NUMPAD2, VK_NUMPAD3};
    let pad = match key {
        Key::Num1 => VK_NUMPAD1,
        Key::Num2 => VK_NUMPAD2,
        _ => VK_NUMPAD3,
    };
    // SAFETY: only reads the state of one key. The sign says that it is down.
    unsafe { GetAsyncKeyState(pad.into()) < 0 }
}
#[cfg(not(windows))]
fn types_character(_: Key) -> bool {
    false
}

/// Takes the shortcut for a view, and the digit it would type.
pub(crate) fn pressed(ctx: &Context) -> Option<View> {
    ctx.input_mut(|input| {
        let (index, key) =
            input.events.iter().enumerate().find_map(|(index, event)| match event {
                Event::Key {
                    key: key @ (Key::Num1 | Key::Num2 | Key::Num3), pressed: true, modifiers, ..
                } if modifiers.matches_exact(MODIFIER) && !types_character(*key) => Some((index, *key)),
                _ => None,
            })?;
        input.events.remove(index);
        if matches!(input.events.get(index), Some(Event::Text(_))) {
            input.events.remove(index);
        }
        Some(match key {
            Key::Num1 => View::Code,
            Key::Num2 => View::Wiring,
            _ => View::Both,
        })
    })
}

impl App {
    /// The view on screen. A narrow window only has room for the side in use.
    pub fn view(&self) -> View {
        let both = self.panes.layout.both && self.panes.middle >= 2. * SIDE && self.project.graph.is_some();
        match self.wiring {
            _ if both => View::Both,
            true => View::Wiring,
            false => View::Code,
        }
    }
    pub fn code_shown(&self) -> bool {
        self.view() != View::Wiring
    }
    pub fn wiring_shown(&self) -> bool {
        self.view() != View::Code
    }
    /// Shows the wiring or the code, with the side panel that belongs to it.
    fn show_wiring(&mut self, wiring: bool) {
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
    pub fn open_view(&mut self, view: View) {
        if self.project.graph.is_none() {
            if view != View::Code {
                self.notice = "This sketch has no wiring yet. Use Project → Add wiring to sketch.".into();
            }
            return;
        }
        let shown = self.view();
        let panes = &mut self.panes;
        panes.layout.both = view == View::Both;
        if view != View::Both {
            panes.layout.left |= std::mem::take(&mut panes.made_room);
            if view != shown {
                self.show_wiring(view == View::Wiring);
            }
            return;
        }
        let missing = 2. * SIDE - panes.middle;
        if missing > 0. && panes.layout.left && panes.layout.left_width.is_some_and(|w| w - RAIL >= missing) {
            panes.middle += missing;
            panes.layout.left = false;
            panes.made_room = true;
        } else if missing > 0. {
            self.notice = "Close a side panel or make the window wider to see code and wiring together.".into();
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
        // Two views side by side say what they are by themselves.
        let named = |view: View| area.width() >= LABELS && view != View::Both;
        let mut right = area.left() + 8.;
        let slots = VIEWS.map(|(view, label)| {
            let width = if named(view) {
                (p.layout_no_wrap(label.into(), font.clone(), INK).size().x + 42.).ceil()
            } else {
                34.
            };
            let slot = Rect::from_min_size(pos2(right, area.top() + 5.), vec2(width, HEIGHT));
            right = slot.right();
            (view, label, ui.interact(slot, Id::new(("view", label)), Sense::click()))
        });
        let frame = Rect::from_min_max(slots[0].2.rect.min, slots[2].2.rect.max);
        p.rect(frame, 3., FIELD, BUTTON_BORDER, StrokeKind::Inside);
        for (view, _, slot) in &slots {
            if slot.clicked() {
                self.open_view(*view);
            }
        }
        let current = self.view();
        // The highlight slides, so the eye follows what changed.
        let to = slots.iter().find(|(view, ..)| *view == current).map_or(frame, |(.., slot)| slot.rect);
        let slide = |edge: &str, to: f32| {
            let id = Id::new(("view-switch", edge));
            frame.left() + ui.ctx().animate_value_with_time(id, to - frame.left(), 0.12)
        };
        let lit = to.with_min_x(slide("left", to.left())).with_max_x(slide("right", to.right()));
        let edge = Stroke::new(1_f32, TEAL.gamma_multiply(0.5));
        p.rect(lit, 3., TEAL.gamma_multiply(0.14), edge, StrokeKind::Inside);

        for ((view, label, slot), keys) in slots.into_iter().zip(KEYS) {
            let selected = view == current;
            let enabled = ui.is_enabled();
            slot.widget_info(|| WidgetInfo::selected(WidgetType::SelectableLabel, enabled, selected, label));
            let hot = enabled && (slot.hovered() || slot.has_focus());
            if hot && !selected {
                p.rect_filled(slot.rect.shrink(2.), 2., rgb(0x292a2d));
            }
            let color = if selected || hot { Color32::WHITE } else { MUTED };
            let stroke = Stroke::new(1.4_f32, if selected { TEAL } else { color });
            let icon = if named(view) { slot.rect.left_center() + vec2(18., 0.) } else { slot.rect.center() };
            match view {
                View::Code => code_icon(&p, icon, stroke),
                View::Wiring => wiring_icon(&p, icon, stroke),
                View::Both => both_icon(&p, icon, stroke),
            }
            if named(view) {
                let at = slot.rect.left_center() + vec2(32., 0.);
                text(&p, at, Align2::LEFT_CENTER, label, 12.5, color);
            }
            slot.on_hover_cursor(CursorIcon::PointingHand).on_hover_text(format!("{label} · {keys}"));
        }
        frame.right() - area.left() + 6.
    }
}
