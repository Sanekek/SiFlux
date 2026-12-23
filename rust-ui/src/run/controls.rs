//! Quiet buttons and menus for the bars around the serial output and the plot.
use crate::theme::*;
use eframe::egui::*;

pub(super) const FAINT: Color32 = rgb(0x7d8087);
pub(super) const MARK: Color32 = rgb(0xabc7e6);
pub(super) const BUTTON: Color32 = rgb(0x292a2d);
/// Text of controls and names.
pub(super) const TEXT: f32 = 12.5;

/// A button that stays quiet until the pointer is over it.
pub(super) fn quiet(ui: &mut Ui, name: &str, width: f32, on: bool) -> Response {
    let (rect, response) = ui.allocate_exact_size(vec2(width, 26.), Sense::click());
    if on || response.hovered() || response.has_focus() {
        let border = if response.has_focus() { Stroke::new(1.5_f32, MARK) } else { BUTTON_BORDER };
        ui.painter().rect(rect, 2., BUTTON, border, StrokeKind::Inside);
    }
    response.widget_info(|| WidgetInfo::selected(WidgetType::Button, true, on, name));
    response.on_hover_cursor(CursorIcon::PointingHand)
}

/// The arrow of a button that opens a menu.
pub(super) fn arrow(p: &Painter, center: Pos2, color: Color32) {
    let points = [vec2(-4., -2.), vec2(0., 2.), vec2(4., -2.)].map(|d| center + d).to_vec();
    p.add(Shape::line(points, Stroke::new(1.6_f32, color)));
}

/// Opens the menu with the rest.
pub(super) fn more(ui: &mut Ui) -> Response {
    let more = quiet(ui, "More", 30., false);
    text(ui.painter(), more.rect.center(), Align2::CENTER_CENTER, "⋯", TEXT, INK);
    more
}

/// Opens the choice of how much time is on screen.
pub(super) fn span(ui: &mut Ui, label: &str, width: f32) -> Response {
    let name = "Time across the plot";
    let span = quiet(ui, name, width, false).on_hover_text(name);
    let rect = span.rect.shrink2(vec2(9., 0.));
    text(ui.painter(), rect.left_center(), Align2::LEFT_CENTER, label, TEXT, INK);
    arrow(ui.painter(), rect.right_center() - vec2(4., 0.), INK);
    span
}

/// Pauses the plot or follows the run again. `live` says whether more can arrive.
/// Returns whether the person wants the other of the two.
pub(super) fn follow(ui: &mut Ui, follows: bool, live: bool) -> bool {
    let (name, tip) = match (live, follows) {
        (true, true) => ("Live", "Pause the plot (Space)"),
        (true, false) => ("Paused", "Back to live (Space)"),
        (false, true) => ("Stopped", "Nothing new arrives"),
        (false, false) => ("Stopped", "Go to the end (Space)"),
    };
    let button = quiet(ui, name, 86., false).on_hover_text(tip);
    let left = button.rect.left_center() + vec2(9., 0.);
    if !live {
        ui.painter().rect_filled(Rect::from_center_size(left + vec2(3.5, 0.), Vec2::splat(7.)), 1., FAINT);
    } else if follows {
        ui.painter().circle_filled(left + vec2(3.5, 0.), 3.5, TEAL);
    } else {
        for x in [1., 6.] {
            ui.painter().vline(left.x + x, Rangef::point(left.y).expand(4.5), Stroke::new(2.5_f32, AMBER));
        }
    }
    text(ui.painter(), left + vec2(14., 0.), Align2::LEFT_CENTER, name, TEXT, INK);
    button.clicked() && (live || !follows)
}

/// Copies what is on screen.
pub(super) fn copy_icon(p: &Painter, center: Pos2, color: Color32) {
    let stroke = Stroke::new(1.25_f32, color);
    let at = |(x, y)| center + vec2(x, y) * 0.92;
    let back = [(-6.5, 5.), (-6.5, -7.), (-6., -8.), (1., -8.), (2., -7.)];
    p.add(Shape::line(back.map(at).to_vec(), stroke));
    let front = [(-4., -5.5), (2.5, -5.5), (6.5, -1.5), (6.5, 7.), (5.5, 8.), (-3., 8.), (-4., 7.)];
    p.add(Shape::closed_line(front.map(at).to_vec(), stroke));
}

/// What the mouse and the keys do, below the rows of a menu.
pub(super) fn hints(ui: &mut Ui, hints: &[(&str, &str)]) {
    divider(ui);
    for (action, keys) in hints {
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 20.), Sense::hover());
        let rect = rect.shrink2(vec2(9., 0.));
        text(ui.painter(), rect.left_center(), Align2::LEFT_CENTER, action, 11.5, MUTED);
        text(ui.painter(), rect.right_center(), Align2::RIGHT_CENTER, keys, 11.5, INK);
    }
}

pub(super) fn divider(ui: &mut Ui) {
    let (space, _) = ui.allocate_exact_size(vec2(ui.available_width(), 11.), Sense::hover());
    ui.painter().hline(space.x_range(), space.top() + 5., SEP);
}

/// A row of a menu.
pub(super) fn row(ui: &mut Ui, label: &str, key: &str, color: Color32) -> bool {
    let response = quiet(ui, label, ui.available_width(), false);
    let rect = response.rect.shrink2(vec2(9., 0.));
    text(ui.painter(), rect.left_center(), Align2::LEFT_CENTER, label, TEXT, color);
    text(ui.painter(), rect.right_center(), Align2::RIGHT_CENTER, key, TEXT, FAINT);
    response.clicked()
}

pub(super) fn menu(button: &Response, align: RectAlign, width: f32, content: impl FnOnce(&mut Ui)) {
    let frame = Frame::NONE.fill(HEADER).stroke(BUTTON_BORDER).corner_radius(3).inner_margin(5).shadow(Shadow {
        offset: [0, 8],
        blur: 24,
        spread: 0,
        color: Color32::from_black_alpha(0x99),
    });
    Popup::menu(button)
        .align(align)
        .frame(frame)
        .width(width)
        .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
        .show(|ui| {
            ui.set_width(width - 10.);
            ui.spacing_mut().item_spacing.y = 0.;
            content(ui);
        });
}

/// A plot takes the keys after a click, or under the pointer while nothing else has them.
#[derive(Default)]
pub(super) struct Keys {
    /// Take them as soon as the plot shows.
    pub wanted: bool,
    /// They came by Tab instead of a click.
    ring: bool,
    pub on: bool,
}

impl Keys {
    /// For the next run.
    pub fn again(&self) -> Self {
        Self { wanted: self.wanted, ..Self::default() }
    }

    /// `escape` says whether the plot has a use for that key.
    pub fn update(&mut self, ui: &Ui, plot: &Response, escape: bool) {
        if std::mem::take(&mut self.wanted) || plot.is_pointer_button_down_on() && !plot.has_focus() {
            plot.request_focus();
            self.ring = false;
        } else if plot.gained_focus() {
            self.ring = true;
        }
        if plot.has_focus() {
            let filter = EventFilter { horizontal_arrows: true, escape, ..EventFilter::default() };
            ui.memory_mut(|m| m.set_focus_lock_filter(plot.id, filter));
        }
        self.on = plot.has_focus() || (plot.hovered() && ui.memory(|m| m.focused().is_none()));
    }

    pub fn paint(&self, ui: &Ui, plot: &Response) {
        if plot.has_focus() && self.ring {
            ui.painter().rect_stroke(plot.rect, 0., Stroke::new(1.5_f32, MARK), StrokeKind::Inside);
        }
    }
}
