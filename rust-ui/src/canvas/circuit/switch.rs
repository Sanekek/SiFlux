//! Switches, sliders and menus that fit into a row.
use super::*;

pub(super) const HEIGHT: f32 = 21.;
/// The arrow of a menu.
pub(super) const ARROW: f32 = 19.;
const SIZE: f32 = 11.5;
const EDGE: Color32 = rgb(0x3e4044);

pub(super) fn width(ui: &Ui, text: &str) -> f32 {
    ui.painter().layout_no_wrap(text.to_owned(), FontId::monospace(SIZE), INK).size().x
}

fn sense(enabled: bool) -> Sense {
    if enabled { Sense::click() } else { Sense::hover() }
}

fn focus(ui: &Ui, rect: Rect, response: &Response) {
    if response.has_focus() {
        ui.painter().rect_stroke(rect, 2., Stroke::new(1_f32, rgb(0x8da8ba)), StrokeKind::Inside);
    }
}

/// Two states side by side, and what was clicked. `lit` marks the second one as active.
pub(super) fn pair(
    ui: &Ui,
    rect: Rect,
    name: &str,
    states: [&str; 2],
    on: bool,
    lit: bool,
    enabled: bool,
) -> Option<bool> {
    // Longer words get more room.
    let [first, second] = states.map(|state| width(ui, state));
    let middle = rect.left() + rect.width() * (0.5 + (first - second) / (2. * rect.width()));
    let mut chosen = None;
    for (state, words) in [false, true].into_iter().zip(states) {
        let area = if state { rect.with_min_x(middle) } else { rect.with_max_x(middle) };
        let response = ui.interact(area, ui.id().with((name, "state", state)), sense(enabled));
        let picked = state == on;
        response.widget_info(|| {
            WidgetInfo::selected(WidgetType::SelectableLabel, enabled, picked, format!("{name} {words}"))
        });
        let (fill, ink) = match (picked, state && lit) {
            (true, true) => (rgb(0x19332f), TEAL),
            (true, false) => (rgb(0x3a3c40), Color32::WHITE),
            _ if enabled && response.hovered() => (rgb(0x2b2d31), Color32::WHITE),
            _ => (rgb(0x1d1e21), rgb(0x94969b)),
        };
        let ink = if enabled { ink } else { ink.gamma_multiply(0.6) };
        ui.painter().rect_filled(area, 0., fill);
        text(ui.painter(), area.center(), Align2::CENTER_CENTER, words, SIZE, ink);
        focus(ui, area, &response);
        if response.clicked() && !picked {
            chosen = Some(state);
        }
    }
    ui.painter().vline(middle, rect.y_range(), Stroke::new(1_f32, EDGE));
    ui.painter().rect_stroke(rect, 2., Stroke::new(1_f32, EDGE), StrokeKind::Inside);
    chosen
}

fn word(drive: Drive) -> &'static str {
    match drive {
        Drive::Low | Drive::High => "Output",
        Drive::Floating => "Input",
        Drive::PullUp => "Pull-up",
        Drive::PullDown => "Pull-down",
        Drive::Pulse => "Pulse",
    }
}

/// What a pin is used as, with a menu for the others. An output starts HIGH, and has a switch for
/// its level. `framed` belongs to that switch.
pub(super) fn mode(
    ui: &Ui,
    rect: Rect,
    pin: &str,
    shown: Drive,
    options: &[Drive],
    framed: bool,
    enabled: bool,
) -> Option<Drive> {
    let choice = options.len() > 1;
    let response = ui.interact(rect, ui.id().with((pin, "mode")), sense(enabled && choice));
    let name = title(pin);
    response.widget_info(|| {
        WidgetInfo::labeled(WidgetType::ComboBox, enabled && choice, format!("{name} {}", word(shown)))
    });
    let hot = enabled && choice && (response.hovered() || response.has_focus());
    let p = ui.painter();
    if framed {
        p.rect(rect, 2., rgb(if hot { 0x2b2d31 } else { 0x1d1e21 }), Stroke::new(1_f32, EDGE), StrokeKind::Inside);
    } else if hot {
        p.rect_filled(rect, 2., rgb(0x2b2d31));
    }
    let ink = if hot { INK } else { MUTED };
    if rect.width() > ARROW + 1. {
        let start = rect.left_center() + vec2(if framed { 8. } else { 4. }, 0.);
        text(p, start, Align2::LEFT_CENTER, word(shown), SIZE, ink);
    }
    if !choice {
        response.on_hover_text(format!("{name} can only be an input."));
        return None;
    }
    let at = pos2(rect.right() - ARROW / 2., rect.center().y);
    let corners = vec![at + vec2(-3.5, -2.), at + vec2(3.5, -2.), at + vec2(0., 2.5)];
    p.add(Shape::convex_polygon(corners, ink, Stroke::NONE));
    let mut chosen = None;
    Popup::menu(&response).show(|ui| {
        ui.set_min_width(96.);
        for &option in options.iter().filter(|option| **option != Drive::Low) {
            if ui.add(crate::theme::choice(word(option) == word(shown), word(option))).clicked() {
                chosen = Some(option);
            }
        }
    });
    response.on_hover_text(format!(
        "{name} is {}. The sketch decides this in the end.",
        match shown {
            Drive::Low | Drive::High => "an output".to_owned(),
            Drive::Floating => "an input".into(),
            Drive::Pulse => "LOW, HIGH and LOW again".into(),
            Drive::PullUp | Drive::PullDown => format!("an input with {}", word(shown).to_lowercase()),
        }
    ));
    chosen.filter(|chosen| word(*chosen) != word(shown))
}

/// A slider with its value.
pub(super) fn slider(
    ui: &mut Ui,
    rect: Rect,
    id: &str,
    range: Level,
    mut level: f64,
    enabled: bool,
) -> Option<f64> {
    let room = [range.min, range.max].map(|end| width(ui, &range.text(end.into()))).into_iter().fold(0., f32::max);
    let tip = if range.name == "Wiper" { "Wiper, from 1 to 2" } else { range.name };
    let track =
        Rect::from_center_size(rect.center(), vec2(rect.width(), 14.)).with_max_x(rect.right() - room - 7.);
    let area =
        UiBuilder::new().id_salt((id, "level")).max_rect(track).layout(Layout::left_to_right(Align::Center));
    let changed = ui
        .scope_builder(area, |ui| {
            ui.spacing_mut().slider_width = track.width();
            ui.spacing_mut().interact_size.y = track.height();
            // It is as tall as a line of text.
            ui.style_mut().text_styles.insert(TextStyle::Body, FontId::monospace(9.));
            // The track of a slider.
            ui.visuals_mut().widgets.inactive.bg_fill = rgb(0x45474b);
            let slider =
                Slider::new(&mut level, range.min.into()..=range.max.into()).step_by(1.).show_value(false);
            ui.add_enabled(enabled, slider).on_hover_text(tip).changed()
        })
        .inner;
    text(ui.painter(), rect.right_center(), Align2::RIGHT_CENTER, &range.text(level), SIZE, MUTED);
    changed.then_some(level)
}
