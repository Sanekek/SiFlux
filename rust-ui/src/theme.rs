//! Fusion palette and logical geometry from the original SiFlux desktop.
//!
//! Sections: palette colors and fonts (`setup`); base controls, menus, dialogs and scrollbars
//! (`pane`, `switch`, `segments`, `show_menu`, `dialog_header`, `scroll_ends`); chat styles,
//! icons and widgets (`ChatBtnStyle`, `ChatIcon`, `paint_chat_icon`, `chat_button`,
//! `chat_menu_row`, `chat_row`, `chat_message`, `suggested_commands`, `show_diff`); search inputs
//! (`search_line`, `search_field`).
use crate::assistant::provider::Provider;
use eframe::egui::*;
pub const fn rgb(v: u32) -> Color32 {
    Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
}
pub const PANEL: Color32 = rgb(0x1a1b1d);
pub const HEADER: Color32 = rgb(0x1e1f22);
pub const PAPER: Color32 = rgb(0x131416);
pub const INK: Color32 = rgb(0xe0e1e3);
pub const MUTED: Color32 = rgb(0xadafb4);
/// An icon without a frame that is not in use: a closed panel, the speaker, a plus.
pub const ICON: Color32 = rgb(0x85888e);
pub const BORDER: Color32 = rgb(0x38393c);
pub const FIELD: Color32 = rgb(0x151618);
pub const BUTTON_BORDER: Stroke = Stroke { width: 1., color: rgb(0x454649) };
/// Simulator destination accent; USB board destinations use [`TEAL`].
pub const SIM: Color32 = rgb(0x8fa8ff);
/// The line below a search in use, darker than its [`SIM`] icon.
const SEARCH_LINE: Color32 = rgb(0x7389d6);
/// The texts of a circuit: what a part or a supply of the board is called, the other pins of the board, and the
/// rest, which is less important.
pub const NAME: Color32 = rgb(0xcbced3);
pub const PIN: Color32 = rgb(0x9b9fa6);
pub const DETAIL: Color32 = rgb(0x8b9098);
/// Around selected parts, inside of that, for their texts and for their symbols, which are almost white.
pub const SELECTED: Color32 = rgb(0x3d8bff);
pub const SELECTED_FILL: Color32 = rgb(0x15539e);
pub const SELECTED_INK: Color32 = rgb(0x7db5ff);
pub const SELECTED_SYMBOL: Color32 = rgb(0xc6dbfb);
/// Around the area that selects parts. It is paler than what it selects.
pub const SELECTING: Color32 = rgb(0x8ab4f0);
/// Accent for USB boards, selection and progress.
pub const TEAL: Color32 = rgb(0x48d4be);
/// Around a field that differs from its standard value. Only a little brighter than [`BUTTON_BORDER`].
pub const CHANGED_BORDER: Stroke = Stroke { width: 1., color: rgb(0x5a543e) };
pub const SEP: Stroke = Stroke { width: 1., color: BORDER };

pub fn bold_family() -> FontFamily {
    FontFamily::Name("bold".into())
}

pub fn setup(ctx: &Context) {
    let mut fonts = FontDefinitions::default();
    // It has the arrows that the other text font lacks.
    fonts.families.entry(FontFamily::Proportional).or_default().push("Hack".into());
    // Use only fixed system font locations, never fonts selected by a project.
    // Tests use the bundled fonts, because other systems have nothing else.
    // Each pair is a regular font, if it replaces the bundled one, and the bold
    // font that goes with it. The number is the place of a font in its file.
    let installed: &[(Option<&str>, &str, u32)] = if cfg!(test) {
        &[]
    } else if cfg!(target_os = "windows") {
        &[(None, r"C:\Windows\Fonts\consolab.ttf", 0)]
    } else if cfg!(target_os = "macos") {
        &[(None, "/System/Library/Fonts/Menlo.ttc", 1)]
    } else {
        &[
            (
                Some("/usr/share/fonts/TTF/JetBrainsMonoNerdFont-Regular.ttf"),
                "/usr/share/fonts/TTF/JetBrainsMonoNerdFont-Bold.ttf",
                0,
            ),
            (
                Some("/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf"),
                "/usr/share/fonts/truetype/dejavu/DejaVuSansMono-Bold.ttf",
                0,
            ),
        ]
    };
    let mut bold = None;
    for (regular, path, index) in installed {
        if let Some(regular) = regular {
            let Ok(bytes) = std::fs::read(regular) else { continue };
            fonts.font_data.insert("host".into(), FontData::from_owned(bytes).into());
            fonts.families.entry(FontFamily::Monospace).or_default().insert(0, "host".into());
        }
        bold = std::fs::read(path).ok().map(|bytes| FontData { index: *index, ..FontData::from_owned(bytes) });
        break;
    }
    // Without a bold font, bold text is only brighter.
    let mut family = fonts.families[&FontFamily::Monospace].clone();
    if let Some(bold) = bold {
        fonts.font_data.insert("bold".into(), bold.into());
        family.insert(0, "bold".into());
    }
    fonts.families.insert(bold_family(), family);
    ctx.set_fonts(fonts);
    // SiFlux has one dark theme, whatever the system prefers.
    ctx.set_theme(Theme::Dark);
    ctx.set_visuals(Visuals::dark());
    ctx.style_mut(|s| {
        for (style, id) in &mut s.text_styles {
            *id = FontId::monospace(match style {
                TextStyle::Heading => 16.,
                TextStyle::Small => 12.,
                _ => 13.,
            });
        }
        s.spacing.scroll = style::ScrollStyle {
            bar_width: 5.,
            active_handle_opacity: 0.28,
            interact_handle_opacity: 0.46,
            ..style::ScrollStyle::floating()
        };
        s.spacing.item_spacing = vec2(6., 6.);
        s.spacing.button_padding = vec2(9., 5.);
        s.spacing.interact_size.y = 29.;
        s.visuals.text_alpha_from_coverage = epaint::AlphaFromCoverage::Linear;
        s.visuals.panel_fill = PANEL;
        s.visuals.window_fill = PANEL;
        s.visuals.extreme_bg_color = FIELD;
        s.visuals.faint_bg_color = rgb(0x1c1d20);
        s.visuals.selection.bg_fill = rgb(0x50545a);
        s.visuals.widgets.noninteractive.fg_stroke.color = INK;
        s.visuals.widgets.inactive.fg_stroke.color = INK;
        s.visuals.widgets.noninteractive.bg_stroke = SEP;
        for w in [&mut s.visuals.widgets.inactive, &mut s.visuals.widgets.hovered, &mut s.visuals.widgets.active] {
            w.corner_radius = 2.into();
            w.bg_stroke = BUTTON_BORDER;
            w.weak_bg_fill = rgb(0x292a2d);
            w.bg_fill = FIELD;
        }
        s.visuals.widgets.hovered.weak_bg_fill = rgb(0x383a3d);
        s.visuals.widgets.active.weak_bg_fill = rgb(0x343639);
    });
}
pub fn pane(ui: &mut Ui, r: Rect, id: &str) -> Ui {
    let mut child = ui.new_child(UiBuilder::new().id_salt(id).max_rect(r).layout(Layout::top_down(Align::Min)));
    child.set_clip_rect(r.intersect(ui.clip_rect()));
    child
}
pub fn text(p: &Painter, at: Pos2, align: Align2, s: &str, size: f32, color: Color32) {
    p.text(at, align, s, FontId::monospace(size), color);
}

/// Whether the Wayland window runs without vsync so hidden workspaces never stall it.
pub fn wayland_no_vsync() -> bool {
    static WAYLAND: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *WAYLAND.get_or_init(|| {
        !cfg!(test)
            && ["WAYLAND_DISPLAY", "WAYLAND_SOCKET"]
                .iter()
                .any(|key| std::env::var(key).is_ok_and(|value| !value.is_empty()))
    })
}

/// Requests the next animation frame without spinning at hundreds of FPS when vsync is off.
pub fn request_animation_frame(ctx: &Context) {
    if wayland_no_vsync() {
        ctx.request_repaint_after(std::time::Duration::from_millis(8));
    } else {
        ctx.request_repaint();
    }
}
pub fn flat(ui: &mut Ui, r: Rect, label: &str, on: bool) -> Response {
    let res = ui.interact(r, ui.id().with(label), Sense::click());
    let fill = if on || res.hovered() || res.has_focus() { rgb(0x343639) } else { rgb(0x222326) };
    ui.painter().rect(r, 2., fill, BUTTON_BORDER, StrokeKind::Inside);
    text(ui.painter(), r.center(), Align2::CENTER_CENTER, label, 13., INK);
    res
}
/// An option that is on or off by itself. It is blue while on, so that pointing at one that is off never
/// looks the same.
pub fn toggle(ui: &mut Ui, r: Rect, label: &str, on: bool) -> Response {
    let res = ui.interact(r, ui.id().with(label), Sense::click());
    let lit = res.hovered() || res.has_focus();
    let (fill, border, ink) = match (on, lit) {
        (true, false) => (rgb(0x26324f), rgb(0x5a72ad), SIM),
        (true, true) => (rgb(0x2e3c5e), SIM, SIM),
        (false, false) => (Color32::TRANSPARENT, BORDER, MUTED),
        (false, true) => (rgb(0x28292d), BUTTON_BORDER.color, INK),
    };
    ui.painter().rect(r, 2., fill, Stroke::new(1_f32, border), StrokeKind::Inside);
    text(ui.painter(), r.center(), Align2::CENTER_CENTER, label, 13., ink);
    res
}
/// Turns something on or off at once. The label is for screen readers.
pub fn switch(ui: &mut Ui, r: Rect, label: &str, on: bool) -> Response {
    let res = ui.interact(r, ui.id().with(label), Sense::click());
    res.widget_info(|| WidgetInfo::selected(WidgetType::Checkbox, ui.is_enabled(), on, label));
    let lit = res.hovered() || res.has_focus();
    let (fill, knob) = match (on, lit && ui.is_enabled()) {
        (true, false) => (rgb(0x3a5fae), INK),
        (true, true) => (rgb(0x476fc4), INK),
        (false, false) => (BORDER, ICON),
        (false, true) => (rgb(0x46484c), MUTED),
    };
    let track = Rect::from_center_size(r.center(), vec2(28., 16.));
    ui.painter().rect_filled(track, 8., fill);
    let side = if on { 6. } else { -6. };
    ui.painter().circle_filled(track.center() + vec2(side, 0.), 5.5, knob);
    res
}
/// Options side by side that end at `right`, with the chosen one in blue. Returns the one that was clicked.
/// The name is for screen readers.
pub fn segments(ui: &mut Ui, right: Pos2, name: &str, options: &[&str], chosen: usize) -> Option<usize> {
    const SIZE: Vec2 = vec2(58., 24.);
    let all = Align2::RIGHT_CENTER.anchor_size(right, vec2(SIZE.x * options.len() as f32, SIZE.y));
    let mut clicked = None;
    for (index, option) in options.iter().enumerate() {
        let place = Rect::from_min_size(all.min + vec2(SIZE.x * index as f32, 0.), SIZE);
        let part = ui.interact(place, ui.id().with((name, index)), Sense::click());
        let on = index == chosen;
        let label = format!("{name}: {option}");
        part.widget_info(|| WidgetInfo::selected(WidgetType::RadioButton, ui.is_enabled(), on, &label));
        let (fill, ink) = match (on, ui.is_enabled() && (part.hovered() || part.has_focus())) {
            (true, _) => (rgb(0x26324f), SIM),
            (false, true) => (rgb(0x28292d), INK),
            (false, false) => (Color32::TRANSPARENT, MUTED),
        };
        ui.painter().rect_filled(place, 2., fill);
        text(ui.painter(), place.center(), Align2::CENTER_CENTER, option, 12., ink);
        clicked = part.clicked().then_some(index).or(clicked);
    }
    ui.painter().rect_stroke(all, 2., Stroke::new(1_f32, BORDER), StrokeKind::Inside);
    clicked
}
/// One of a few options side by side or in a list. The chosen one is only a little brighter.
pub fn choice<'a>(on: bool, label: impl IntoAtoms<'a>) -> Button<'a> {
    let button = Button::selectable(on, label);
    if on { button.fill(rgb(0x2c2e33)) } else { button }
}
/// The row under the pointer in menus and lists.
pub const HOT: Color32 = rgb(0x1c3555);
/// The corners of popups inside their line. Highlights at an edge follow them.
const CORNER: u8 = 3;

type Fills = Vec<(Rect, Color32)>;

/// Shows rows without space around them. The background of a row at the edge gets the corners of the popup.
pub fn edge_rows<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    let id = Id::new("edge-rows");
    let slot = ui.painter().add(Shape::Noop);
    ui.data_mut(|d| d.insert_temp(id, Fills::default()));
    let shown = ui.scope(|ui| {
        ui.spacing_mut().item_spacing = Vec2::ZERO;
        ui.visuals_mut().clip_rect_margin = 0.;
        add(ui)
    });
    let whole = shown.response.rect;
    let fills = ui.data_mut(|d| d.remove_temp::<Fills>(id)).unwrap_or_default();
    let shapes = fills.into_iter().map(|(rect, color)| {
        let near = |a: f32, b: f32| (a - b).abs() < 1.;
        let corner = |x: bool, y: bool| if x && y { CORNER } else { 0 };
        let (left, right) = (near(rect.left(), whole.left()), near(rect.right(), whole.right()));
        let (top, bottom) = (near(rect.top(), whole.top()), near(rect.bottom(), whole.bottom()));
        let corners = CornerRadius {
            nw: corner(left, top),
            ne: corner(right, top),
            sw: corner(left, bottom),
            se: corner(right, bottom),
        };
        Shape::rect_filled(rect, corners, color)
    });
    ui.painter().set(slot, Shape::Vec(shapes.collect()));
    shown.inner
}

/// The background of a row, see [`edge_rows`].
pub fn fill_row(ui: &Ui, rect: Rect, color: Color32) {
    let rect = rect.intersect(ui.clip_rect());
    let id = Id::new("edge-rows");
    match ui.data(|d| d.get_temp::<Fills>(id)) {
        Some(mut fills) => {
            fills.push((rect, color));
            ui.data_mut(|d| d.insert_temp(id, fills));
        }
        None => _ = ui.painter().rect_filled(rect, 0., color),
    }
}

/// How every menu looks.
pub fn menu_frame() -> Frame {
    let shadow = epaint::Shadow { offset: [0, 6], blur: 16, spread: 0, color: Color32::from_black_alpha(0x80) };
    Frame::NONE.fill(PANEL).stroke((1., rgb(0x454649))).corner_radius(CORNER + 1).shadow(shadow)
}

pub fn show_menu<R>(menu: Popup, add: impl FnOnce(&mut Ui) -> R) -> Option<R> {
    menu.frame(menu_frame()).show(|ui| edge_rows(ui, add)).map(|shown| shown.inner)
}

pub fn context_menu(res: &Response, add: impl FnOnce(&mut Ui)) {
    show_menu(Popup::context_menu(res), add);
}

/// A list that opens below its value. Fill it with [`option_row`].
pub fn drop_down<R>(ui: &mut Ui, list: ComboBox, add: impl FnOnce(&mut Ui) -> R) -> InnerResponse<Option<R>> {
    let style = |style: &mut Style| {
        style.spacing.menu_margin = Margin::ZERO;
        style.visuals.clip_rect_margin = 0.;
        style.visuals.menu_corner_radius = (CORNER + 1).into();
        style.visuals.window_stroke = Stroke::new(1_f32, rgb(0x454649));
    };
    list.icon(combo_arrow).popup_style(style.into()).show_ui(ui, |ui| edge_rows(ui, add))
}

/// A row of a [`drop_down`] list.
pub fn option_row(ui: &mut Ui, on: bool, label: &str) -> Response {
    let label = ui.painter().layout_no_wrap(label.into(), FontId::monospace(12.), Color32::PLACEHOLDER);
    let need = label.size().x + 20.;
    let width = if ui.is_sizing_pass() { need } else { ui.available_width().max(need) };
    let (rect, res) = ui.allocate_exact_size(vec2(width, 26.), Sense::click());
    res.widget_info(|| WidgetInfo::selected(WidgetType::SelectableLabel, true, on, label.text()));
    let hot = res.hovered() || res.has_focus();
    if on || hot {
        fill_row(ui, rect, if hot { HOT } else { rgb(0x2c2e33) });
    }
    let color = if on || hot { Color32::WHITE } else { INK };
    ui.painter().galley(rect.left_center() + vec2(10., -label.size().y / 2.), label, color);
    res
}

/// A [`choice`] that sets `current` to `option`.
pub fn choice_value<'a, T: PartialEq>(
    ui: &mut Ui,
    current: &mut T,
    option: T,
    label: impl IntoAtoms<'a>,
) -> Response {
    let mut res = ui.add(choice(*current == option, label));
    if res.clicked() && *current != option {
        *current = option;
        res.mark_changed();
    }
    res
}
/// Brightens a text field in `rect` a little under the pointer, until it is in use.
pub fn field_hover(p: &Painter, rect: Rect, field: &Response) {
    if field.hovered() && !field.has_focus() {
        p.rect_filled(rect, 2., Color32::from_white_alpha(6));
    }
}
/// A plus of whole pixels, so that its lines cross in the middle at every scale.
pub fn paint_plus(p: &Painter, center: Pos2, size: f32, color: Color32) {
    let scale = p.pixels_per_point();
    let line = (1.4 * scale).round().max(1.);
    let arm = ((size * scale - line) / 2.).round();
    let middle = Rect::from_min_size((center * scale - Vec2::splat(line / 2.)).round(), Vec2::splat(line));
    for arms in [vec2(arm, 0.), vec2(0., arm)] {
        p.rect_filled(middle.expand2(arms) / scale, 0., color);
    }
}
/// A square button with a plus, and a wider one if it has a label before that. The square and the lines
/// have an odd or both an even number of pixels, so the plus is exactly in its middle.
pub fn plus_button(ui: &Ui, center: Pos2, size: f32, id: Id, label: &str, hint: &str) -> Response {
    let scale = ui.pixels_per_point();
    let line = (1.4 * scale).round().max(1.);
    let side = ((size * scale - line) / 2.).round() * 2. + line;
    let square = Rect::from_min_size((center * scale - Vec2::splat(side / 2.)).round(), Vec2::splat(side)) / scale;
    let p = ui.painter();
    let space = if label.is_empty() { 0. } else { 8. };
    let label = p.layout_no_wrap(label.into(), FontId::monospace(12.), Color32::PLACEHOLDER);
    let rect = square.with_min_x(square.left() - label.size().x - space);
    let res = ui.interact(rect, id, Sense::click());
    res.widget_info(|| WidgetInfo::labeled(WidgetType::Button, ui.is_enabled(), hint));
    let hot = res.hovered() || res.has_focus();
    let color = if hot { Color32::WHITE } else { ICON };
    if hot {
        p.rect(rect, 2., rgb(0x292a2d), BUTTON_BORDER, StrokeKind::Inside);
    }
    p.galley(pos2(rect.left() + 9., rect.center().y - label.size().y / 2.), label, color);
    paint_plus(p, square.center(), 11., color);
    res.on_hover_cursor(CursorIcon::PointingHand).on_hover_text(hint)
}
pub fn tab(ui: &mut Ui, x: f32, label: &str, width: f32, on: bool) -> Response {
    let r = Rect::from_min_size(ui.max_rect().min + vec2(x, 0.), vec2(width, 39.));
    let res = ui.interact(r, ui.id().with(label), Sense::click());
    let p = ui.painter();
    p.rect_filled(
        r,
        0.,
        if on {
            PAPER
        } else if res.hovered() {
            rgb(0x292a2d)
        } else {
            rgb(0x1c1d20)
        },
    );
    p.vline(r.right() - 0.5, r.y_range(), SEP);
    if on {
        p.rect_filled(Rect::from_min_size(r.min, vec2(width, 2.)), 0., rgb(0xd6d8db));
    }
    text(
        p,
        r.left_center() + vec2(17., 1.),
        Align2::LEFT_CENTER,
        label,
        13.,
        if on { Color32::WHITE } else { MUTED },
    );
    res
}
/// Paints a dialog title bar and returns its area for an icon and title.
pub fn dialog_header(ui: &mut Ui, width: f32, height: f32) -> Rect {
    let (header, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
    let p = ui.painter();
    p.rect_filled(header, CornerRadius { nw: 3, ne: 3, ..Default::default() }, HEADER);
    p.hline(header.x_range(), header.bottom() - 0.5, SEP);
    header
}
/// The × at the right end of a title bar.
pub fn dialog_close(ui: &Ui, header: Rect, hint: &str) -> Response {
    let place = Rect::from_center_size(header.right_center() - vec2(20., 0.), Vec2::splat(24.));
    let close = ui.interact(place, ui.id().with("close"), Sense::click());
    close.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, hint));
    let color = if close.hovered() || close.has_focus() { INK } else { MUTED };
    text(ui.painter(), place.center(), Align2::CENTER_CENTER, "×", 16., color);
    close.on_hover_text(hint)
}
pub fn dialog_button(ui: &mut Ui, label: &str, width: f32, primary: bool, color: Color32) -> Response {
    let widgets = &mut ui.visuals_mut().widgets;
    widgets.inactive.weak_bg_fill = if primary { BORDER } else { rgb(0x222326) };
    widgets.hovered.weak_bg_fill = rgb(if primary { 0x46484c } else { 0x292a2d });
    widgets.hovered.expansion = 0.;
    let button = Button::new(RichText::new(label).color(color)).corner_radius(2);
    ui.add_sized([width, 30.], button)
}
/// The buttons below a dialog, from the right. The row is as tall as they are, also if the dialog
/// before was taller and left more room.
pub fn dialog_footer<R>(ui: &mut Ui, content: impl FnOnce(&mut Ui) -> R) -> R {
    let size = vec2(ui.available_width(), 30.);
    ui.allocate_ui_with_layout(size, Layout::right_to_left(Align::Center), content).inner
}

// Keep egui's wheel, track and thumb handling. Reserve space at each end for
// the step buttons and draw a thin outline around the movable thumb.
pub fn scroll_style(ui: &mut Ui) {
    let scroll = &mut ui.style_mut().spacing.scroll;
    *scroll = style::ScrollStyle::solid();
    scroll.bar_width = 14.;
    scroll.bar_inner_margin = 0.;
    scroll.foreground_color = true;
    ui.visuals_mut().widgets.inactive.fg_stroke.color = PANEL;
}
pub fn scroll_ends<R>(ui: &mut Ui, mut scroll: scroll_area::ScrollAreaOutput<R>, vertical: bool) {
    let axis = usize::from(vertical);
    let content = scroll.content_size[axis];
    let visible = scroll.inner_rect.size()[axis];
    if content <= visible || visible < 50. {
        return;
    }
    let direction = if vertical { Vec2::Y } else { Vec2::X };
    let start = if vertical { scroll.inner_rect.right_top() } else { scroll.inner_rect.left_bottom() };
    let mut button = Rect::from_min_size(start, Vec2::splat(14.));
    let p = ui.painter();
    for sign in [-1, 1] {
        let res = ui.interact(button, scroll.id.with(("arrow", sign)), Sense::click());
        p.rect(
            button.shrink(0.5),
            0.,
            if res.hovered() { BORDER } else { PANEL },
            Stroke::new(1_f32, MUTED),
            StrokeKind::Inside,
        );
        let at = button.center();
        let v = direction * sign as f32;
        p.add(Shape::convex_polygon(
            vec![at + v * 2., at - v * 2. + v.rot90() * 3., at - v * 2. - v.rot90() * 3.],
            MUTED,
            Stroke::NONE,
        ));
        if res.clicked() {
            scroll.state.offset[axis] =
                (scroll.state.offset[axis] + sign as f32 * 24.).clamp(0., content - visible);
            scroll.state.store(ui.ctx(), scroll.id);
            ui.ctx().request_repaint();
        }
        button = button.translate(direction * (visible - 14.));
    }
    let length = visible - 28.;
    let thumb = (length * visible / content).clamp(12., length);
    let at = start + direction * (14. + (length - thumb) * scroll.state.offset[axis] / (content - visible));
    let size = direction * thumb + direction.rot90().abs() * 14.;
    p.rect_stroke(Rect::from_min_size(at, size).shrink(0.5), 0., Stroke::new(1_f32, INK), StrokeKind::Inside);
}

/// A scroll bar for a list or text in a dialog.
pub fn thin_scroll(ui: &mut Ui) {
    ui.spacing_mut().scroll = style::ScrollStyle::solid();
    ui.spacing_mut().scroll.bar_width = 5.;
    let widgets = &mut ui.visuals_mut().widgets;
    widgets.inactive.bg_fill = rgb(0x48494c);
    widgets.hovered.bg_fill = rgb(0x696b70);
    widgets.active.bg_fill = rgb(0x85888e);
}

/// Warnings, such as builds that can read every file.
pub const AMBER: Color32 = rgb(0xdfbf93);
/// Healthy/ready indicators.
pub const GREEN: Color32 = rgb(0x52dc99);

/// Consistent button styles for the chat workbench so every interactive
/// control shares crisp hover glow, active press, and focus feedback.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ChatBtnStyle {
    Default,
    /// Like `Default`, but fainter until the pointer is over it.
    Dim,
    /// Transparent at rest with crisp foreground text; subtle fill on hover.
    Ghost,
    Quiet,
    Primary,
    Blue,
    Amber,
    Danger,
}

impl ChatBtnStyle {
    pub fn colors(self, hovered: bool, active: bool, enabled: bool) -> (Color32, Stroke, Color32) {
        if !enabled {
            return match self {
                Self::Ghost | Self::Quiet => (Color32::TRANSPARENT, Stroke::NONE, rgb(0x6c6e74)),
                _ => (rgb(0x1f2023), Stroke::new(1_f32, rgb(0x323438)), rgb(0x6c6e74)),
            };
        }
        match self {
            Self::Default | Self::Dim => {
                if active {
                    (rgb(0x323439), Stroke::new(1_f32, rgb(0x5c5f66)), Color32::WHITE)
                } else if hovered {
                    (rgb(0x37393e), Stroke::new(1_f32, rgb(0x5a5d64)), Color32::WHITE)
                } else if self == Self::Dim {
                    (rgb(0x1c1d20), Stroke::new(1_f32, rgb(0x2f3033)), rgb(0x8b8d93))
                } else {
                    (rgb(0x27282c), BUTTON_BORDER, INK)
                }
            }
            Self::Ghost | Self::Quiet => {
                if active {
                    (rgb(0x2e3036), Stroke::new(1_f32, rgb(0x4b4e56)), Color32::WHITE)
                } else if hovered {
                    (rgb(0x26282d), Stroke::new(1_f32, rgb(0x3a3c42)), Color32::WHITE)
                } else if self == Self::Ghost {
                    (Color32::TRANSPARENT, Stroke::NONE, INK)
                } else {
                    (Color32::TRANSPARENT, Stroke::NONE, MUTED)
                }
            }
            Self::Primary => {
                if active {
                    (rgb(0x224540), Stroke::new(1_f32, TEAL), Color32::WHITE)
                } else if hovered {
                    (rgb(0x29524c), Stroke::new(1_f32, TEAL), Color32::WHITE)
                } else {
                    (rgb(0x1f3c38), Stroke::new(1_f32, rgb(0x367b70)), TEAL)
                }
            }
            Self::Blue => {
                if active {
                    (rgb(0x222c42), Stroke::new(1_f32, SIM), Color32::WHITE)
                } else if hovered {
                    (rgb(0x27324a), Stroke::new(1_f32, SIM), Color32::WHITE)
                } else {
                    (rgb(0x1e2638), Stroke::new(1_f32, rgb(0x465a84)), SIM)
                }
            }
            Self::Amber => {
                if active {
                    (rgb(0x352c21), Stroke::new(1_f32, AMBER), rgb(0xf4dfc4))
                } else if hovered {
                    (rgb(0x3d3326), Stroke::new(1_f32, AMBER), rgb(0xf4dfc4))
                } else {
                    (rgb(0x2d261d), Stroke::new(1_f32, rgb(0x786347)), AMBER)
                }
            }
            Self::Danger => {
                if active {
                    (rgb(0x452429), Stroke::new(1_f32, rgb(0xe6555d)), Color32::WHITE)
                } else if hovered {
                    (rgb(0x4f2a30), Stroke::new(1_f32, rgb(0xe6555d)), Color32::WHITE)
                } else {
                    (rgb(0x3a2024), Stroke::new(1_f32, rgb(0x6c353d)), rgb(0xf0b4b6))
                }
            }
        }
    }
}

/// Leading icon painted from vectors or embedded images so it never depends on
/// host font glyphs or triggers missing-glyph boxes.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ChatIcon {
    Provider(Provider),
    Send,
    Stop,
    Turbo,
    Refresh,
    History,
    Copy,
    Plug,
    Image,
    /// A real board.
    Dot,
}

/// Brand icon size in the header button and in the taller menu rows.
const HEADER_ICON: f32 = 18.;
const MENU_ICON: f32 = 20.;

/// Shrinks a square image to `side` pixels, each the average of the area it covers. The
/// graphics card would blend two smaller copies instead, which blurs marks this small.
fn shrink(icon: &IconData, side: usize) -> ColorImage {
    let from = icon.width as usize;
    let ratio = from as f32 / side as f32;
    // The source pixels under a target pixel, and how much of each it covers.
    let covered = |to: usize| {
        let (start, end) = (to as f32 * ratio, (to + 1) as f32 * ratio);
        (start as usize..(end.ceil() as usize).min(from))
            .map(move |at| (at, end.min((at + 1) as f32) - start.max(at as f32)))
    };
    let mut pixels = Vec::with_capacity(side * side);
    for y in 0..side {
        for x in 0..side {
            // Premultiplied, so transparent pixels do not change the color of edges.
            let mut sum = [0.; 4];
            for (row, height) in covered(y) {
                for (column, width) in covered(x) {
                    let at = (row * from + column) * 4;
                    let [r, g, b, a] = std::array::from_fn(|i| f32::from(icon.rgba[at + i]) / 255.);
                    for (sum, part) in sum.iter_mut().zip([r * a, g * a, b * a, a]) {
                        *sum += part * width * height;
                    }
                }
            }
            let [r, g, b, a] = sum.map(|c| (c / (ratio * ratio) * 255.).round() as u8);
            pixels.push(Color32::from_rgba_premultiplied(r, g, b, a));
        }
    }
    ColorImage::new([side, side], pixels)
}

/// Paints a provider's brand icon, drawn once per size for the screen's own pixels.
fn paint_provider_icon(p: &Painter, center: Pos2, size: f32, provider: Provider, enabled: bool) {
    let scale = p.pixels_per_point();
    let side = (size * scale).round().max(1.);
    let id = Id::new(("provider-icon", provider.id(), side as usize));
    let cached = p.ctx().data(|d| d.get_temp::<TextureHandle>(id));
    let texture = cached.unwrap_or_else(|| {
        // Compiled-in files. A test decodes every one.
        let icon =
            eframe::icon_data::from_png_bytes(provider.icon()).expect("embedded provider icon is a valid PNG");
        let image = shrink(&icon, side as usize);
        let texture = p.ctx().load_texture(provider.id(), image, TextureOptions::NEAREST);
        p.ctx().data_mut(|d| d.insert_temp(id, texture.clone()));
        texture
    });
    // One texture pixel per screen pixel.
    let min = (center * scale - Vec2::splat(side / 2.)).round() / scale;
    let tint = if enabled { Color32::WHITE } else { Color32::WHITE.gamma_multiply(0.4) };
    let uv = Rect::from_min_max(Pos2::ZERO, pos2(1., 1.));
    p.image(texture.id(), Rect::from_min_size(min, Vec2::splat(side / scale)), uv, tint);
}

pub fn paint_chat_icon(p: &Painter, center: Pos2, icon: ChatIcon, color: Color32) {
    match icon {
        ChatIcon::Provider(provider) => paint_provider_icon(p, center, HEADER_ICON, provider, true),
        ChatIcon::Send => {
            // Crisp upward arrow for the compact composer send button.
            let stroke = Stroke::new(1.5_f32, color);
            p.line_segment([center + vec2(0., 4.5), center + vec2(0., -4.2)], stroke);
            p.line_segment([center + vec2(-3.5, -0.7), center + vec2(0., -4.2)], stroke);
            p.line_segment([center + vec2(3.5, -0.7), center + vec2(0., -4.2)], stroke);
        }
        ChatIcon::Stop => {
            p.rect_filled(Rect::from_center_size(center, vec2(8.0, 8.0)), 1.5, color);
        }
        ChatIcon::Turbo => {
            // Classic two-triangle lightning bolt with an overlapping center waist
            // so anti-aliasing never splits or detaches the tips.
            p.add(Shape::convex_polygon(
                vec![center + vec2(1.4, -5.2), center + vec2(-3.8, 0.6), center + vec2(0.8, 0.6)],
                color,
                Stroke::NONE,
            ));
            p.add(Shape::convex_polygon(
                vec![center + vec2(-0.8, -0.6), center + vec2(3.8, -0.6), center + vec2(-1.4, 5.2)],
                color,
                Stroke::NONE,
            ));
        }
        ChatIcon::History => {
            let stroke = Stroke::new(1.4_f32, color);
            p.circle_stroke(center, 6., stroke);
            p.add(Shape::line(vec![center + vec2(0., -3.5), center, center + vec2(2.8, 1.6)], stroke));
        }
        ChatIcon::Copy => {
            // A sheet in front of another, of which only the free edges show.
            let stroke = Stroke::new(1.3_f32, color);
            let front = Rect::from_min_max(center + vec2(-2., -2.5), center + vec2(5., 6.));
            p.rect_stroke(front, 1., stroke, StrokeKind::Middle);
            let back = [(-4., 3.5), (-5., 3.5), (-5., -5.5), (2., -5.5), (2., -4.5)];
            p.add(Shape::line(back.map(|(x, y)| center + vec2(x, y)).to_vec(), stroke));
        }
        ChatIcon::Plug => {
            let stroke = Stroke::new(1.4_f32, color);
            for x in [-2.5, 2.5] {
                p.line_segment([center + vec2(x, -7.), center + vec2(x, -3.)], stroke);
            }
            let outline = [(-5., -3.), (5., -3.), (5., 0.5), (2.5, 3.5), (-2.5, 3.5), (-5., 0.5)];
            p.add(Shape::closed_line(outline.map(|(x, y)| center + vec2(x, y)).to_vec(), stroke));
            p.line_segment([center + vec2(0., 3.5), center + vec2(0., 7.)], stroke);
        }
        ChatIcon::Image => {
            let stroke = Stroke::new(1.3_f32, color);
            let frame = Rect::from_center_size(center, vec2(12., 10.));
            p.rect_stroke(frame, 1.5, stroke, StrokeKind::Inside);
            p.circle_filled(center + vec2(-2.6, -2.0), 1.1, color);
            let hills = [
                center + vec2(-4.8, 3.6),
                center + vec2(-1.4, 0.2),
                center + vec2(0.8, 2.2),
                center + vec2(2.6, 0.5),
                center + vec2(4.8, 3.6),
            ];
            p.add(Shape::line(hills.to_vec(), stroke));
        }
        ChatIcon::Dot => {
            p.circle_filled(center, 3., color);
        }
        ChatIcon::Refresh => {
            // Clockwise arc open at the upper right, ending in a solid arrowhead along its tangent.
            let r = 5_f32;
            let (start, end) = (0.25_f32, std::f32::consts::TAU - 0.95);
            let at = |a: f32| center + Vec2::angled(a) * r;
            let steps = 28;
            let arc = (0..=steps).map(|i| at(start + (end - start) * i as f32 / steps as f32)).collect();
            p.add(Shape::line(arc, Stroke::new(1.4_f32, color)));
            let (tip, along) = (at(end), Vec2::angled(end + std::f32::consts::FRAC_PI_2));
            let side = along.rot90() * 3.;
            p.add(Shape::convex_polygon(vec![tip + along * 4., tip + side, tip - side], color, Stroke::NONE));
        }
    }
}

pub fn paint_chevron_down(p: &Painter, center: Pos2, color: Color32) {
    let stroke = Stroke::new(1.4_f32, color);
    p.line_segment([center + vec2(-3.5, -1.5), center + vec2(0., 2.0)], stroke);
    p.line_segment([center + vec2(0., 2.0), center + vec2(3.5, -1.5)], stroke);
}

/// Points right while something is folded, and down while it is open.
pub fn paint_fold(p: &Painter, center: Pos2, open: bool, color: Color32) {
    if open {
        paint_chevron_down(p, center, color);
    } else {
        let points = [vec2(-1.5, -3.5), vec2(2., 0.), vec2(-1.5, 3.5)].map(|d| center + d);
        p.add(Shape::line(points.to_vec(), Stroke::new(1.4_f32, color)));
    }
}

/// The arrow of every `ComboBox`.
pub fn combo_arrow(ui: &Ui, rect: Rect, visuals: &style::WidgetVisuals, _open: bool) {
    paint_chevron_down(ui.painter(), rect.center(), visuals.fg_stroke.color);
}

pub fn paint_checkmark(p: &Painter, center: Pos2, color: Color32) {
    let stroke = Stroke::new(1.6_f32, color);
    p.line_segment([center + vec2(-3.8, 0.2), center + vec2(-1.0, 3.0)], stroke);
    p.line_segment([center + vec2(-1.0, 3.0), center + vec2(4.2, -2.8)], stroke);
}

pub fn paint_search_icon(p: &Painter, center: Pos2, color: Color32) {
    let stroke = Stroke::new(1.4_f32, color);
    let c = center + vec2(-1.0, -1.0);
    p.circle_stroke(c, 4.2, stroke);
    p.line_segment([c + vec2(3.0, 3.0), c + vec2(6.5, 6.5)], stroke);
}

pub fn paint_wave_icon(p: &Painter, center: Pos2, color: Color32) {
    let stroke = Stroke::new(1.3_f32, color);
    let pts = [
        (-5.5, 2.8),
        (-3.2, 2.8),
        (-3.2, -2.8),
        (-0.5, -2.8),
        (-0.5, 2.8),
        (1.8, 2.8),
        (1.8, -2.8),
        (4.2, -2.8),
        (4.2, 2.8),
        (5.8, 2.8),
    ];
    p.add(Shape::line(pts.map(|(x, y)| center + vec2(x, y)).to_vec(), stroke));
}

/// Truncates `text` to fit within `max_width` pixels with an ellipsis so text
/// never overflows or clips awkwardly inside a button or menu row.
pub fn fit_label(p: &Painter, text: &str, font: &FontId, max_width: f32) -> String {
    if p.layout_no_wrap(text.to_owned(), font.clone(), INK).size().x <= max_width {
        return text.to_owned();
    }
    let ellipsis = "...";
    let mut out = String::new();
    for ch in text.chars() {
        let mut candidate = out.clone();
        candidate.push(ch);
        candidate.push_str(ellipsis);
        if p.layout_no_wrap(candidate, font.clone(), INK).size().x > max_width {
            break;
        }
        out.push(ch);
    }
    if out.is_empty() {
        ellipsis.into()
    } else {
        out.push_str(ellipsis);
        out
    }
}

#[allow(clippy::too_many_arguments)]
fn chat_button_with(
    ui: &mut Ui,
    id: Option<Id>,
    label: &str,
    style: ChatBtnStyle,
    enabled: bool,
    height: f32,
    icon: Option<ChatIcon>,
    chevron: bool,
    width_limit: Option<f32>,
    compact: bool,
) -> Response {
    let font = FontId::monospace(if compact { 11.5 } else { 13. });
    let pad_x = if compact { 5. } else { 9. };
    let provider_icon = if compact { 15. } else { HEADER_ICON };
    let (icon_w, icon_x) = match icon {
        Some(ChatIcon::Provider(_)) => (provider_icon + 3., provider_icon / 2.),
        Some(_) if compact => (11., 5.),
        Some(_) => (14., 5.5),
        None => (0., 0.),
    };
    let chev_w = if chevron { if compact { 11. } else { 14. } } else { 0. };
    let has_text = !label.is_empty();
    let text_gap = if icon.is_some() && has_text { if compact { 3. } else { 4. } } else { 0. };
    let min_w = if compact { 24. } else { 28. };
    let text_w =
        if has_text { ui.painter().layout_no_wrap(label.to_owned(), font.clone(), INK).size().x } else { 0. };
    let natural_w =
        if has_text { (text_w + pad_x * 2. + icon_w + text_gap + chev_w).ceil() } else { height.max(min_w) };
    let width = width_limit.map_or(natural_w, |m| natural_w.min(m).max(min_w));
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, mut res) = match id {
        Some(id) => {
            let (rect, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
            let res = ui.interact(rect, id, sense);
            (rect, res)
        }
        None => ui.allocate_exact_size(vec2(width, height), sense),
    };
    if enabled {
        res = res.on_hover_cursor(CursorIcon::PointingHand);
    }
    let hovered = enabled && (res.hovered() || res.has_focus());
    let active = enabled && res.is_pointer_button_down_on();
    let (fill, stroke, fg) = style.colors(hovered, active, enabled);
    let p = ui.painter();
    let radius = if compact { 3. } else { 2. };
    if fill != Color32::TRANSPARENT || stroke != Stroke::NONE {
        p.rect(rect, radius, fill, stroke, StrokeKind::Inside);
    }
    let mut left = rect.left() + pad_x;
    if let Some(ic) = icon {
        let center = if has_text { pos2(left + icon_x, rect.center().y) } else { rect.center() };
        match ic {
            ChatIcon::Provider(provider) => paint_provider_icon(p, center, provider_icon, provider, true),
            other => paint_chat_icon(p, center, other, fg),
        }
        left += icon_w + text_gap;
    }
    let right = rect.right() - pad_x - chev_w;
    if chevron {
        let chev_color = if !enabled {
            rgb(0x6c6e74)
        } else if hovered {
            INK
        } else {
            MUTED
        };
        paint_chevron_down(
            p,
            pos2(rect.right() - pad_x - if compact { 3. } else { 3.5 }, rect.center().y),
            chev_color,
        );
    }
    if has_text {
        let avail = (right - left).max(8.);
        let shown = fit_label(p, label, &font, avail);
        let text_rect = Rect::from_min_max(pos2(left, rect.top()), pos2(right.max(left + 8.), rect.bottom()));
        let clip = text_rect.intersect(ui.clip_rect());
        let galley = p.layout_no_wrap(shown, font, fg);
        let pos = pos2(left, rect.center().y - galley.size().y * 0.5);
        p.with_clip_rect(clip).galley(pos, galley, fg);
    }
    res
}

/// Renders a crisp, native-scale (13pt) chat button with consistent hover glow,
/// optional leading vector icon, optional trailing dropdown chevron, and
/// guaranteed non-clipping text truncation.
#[allow(clippy::too_many_arguments)]
pub fn chat_button(
    ui: &mut Ui,
    label: &str,
    style: ChatBtnStyle,
    enabled: bool,
    height: f32,
    icon: Option<ChatIcon>,
    chevron: bool,
    width_limit: Option<f32>,
) -> Response {
    chat_button_with(ui, None, label, style, enabled, height, icon, chevron, width_limit, false)
}

/// Compact 11.5pt button for the composer footer bar and tight headers so the
/// model selector, mode toggle, Auto switch, and Send icon fit cleanly.
#[allow(clippy::too_many_arguments)]
pub fn chat_footer_button(
    ui: &mut Ui,
    label: &str,
    style: ChatBtnStyle,
    enabled: bool,
    height: f32,
    icon: Option<ChatIcon>,
    chevron: bool,
    width_limit: Option<f32>,
) -> Response {
    chat_button_with(ui, None, label, style, enabled, height, icon, chevron, width_limit, true)
}

/// Compact button with an explicit [`Id`] so callers and tests can locate it cleanly.
#[allow(clippy::too_many_arguments)]
pub fn chat_footer_button_id(
    ui: &mut Ui,
    id: Id,
    label: &str,
    style: ChatBtnStyle,
    enabled: bool,
    height: f32,
    icon: Option<ChatIcon>,
    chevron: bool,
    width_limit: Option<f32>,
) -> Response {
    chat_button_with(ui, Some(id), label, style, enabled, height, icon, chevron, width_limit, true)
}

/// Slightly cool-tinted popup frame for assistant menus (provider, model,
/// chat history) so they stand out cleanly against the neutral workbench.
pub fn chat_popup_frame(style: &Style) -> Frame {
    let mut frame = Frame::popup(style);
    frame.fill = rgb(0x1b1e25);
    frame.stroke = Stroke::new(1_f32, rgb(0x394052));
    frame.corner_radius = (CORNER + 1).into();
    frame.inner_margin = Margin::ZERO;
    frame
}

/// Backgrounds of rows in the popups of the chat.
pub const CHAT_CHOSEN: Color32 = rgb(0x252b38);
const CHAT_HOVER: Color32 = rgb(0x2d3445);

/// A line of text above rows of a chat popup.
pub fn chat_heading(ui: &mut Ui, label: &str) {
    let width = if ui.is_sizing_pass() { 0. } else { ui.available_width() };
    let (rect, _) = ui.allocate_exact_size(vec2(width, 26.), Sense::hover());
    text(ui.painter(), rect.left_center() + vec2(9., 0.), Align2::LEFT_CENTER, label, 12., MUTED);
}

/// Full-width interactive row for provider, model, and reasoning popups.
/// Clicking anywhere on the entire row selects it.
pub fn chat_menu_row(
    ui: &mut Ui,
    label: &str,
    meta: Option<(&str, Color32)>,
    icon: Option<ChatIcon>,
    selected: bool,
    enabled: bool,
    check_right: bool,
) -> Response {
    let width = ui.available_width().max(120.);
    let height = if icon.is_some() { 36. } else { 28. };
    let (rect, mut res) =
        ui.allocate_exact_size(vec2(width, height), if enabled { Sense::click() } else { Sense::hover() });
    if enabled {
        res = res.on_hover_cursor(CursorIcon::PointingHand);
    }
    let hovered = enabled && (res.hovered() || res.has_focus());
    let p = ui.painter();
    if selected || hovered {
        fill_row(ui, rect, if hovered { CHAT_HOVER } else { CHAT_CHOSEN });
    }
    if selected {
        let bar = Rect::from_min_max(
            pos2(rect.left() + 1., rect.top() + 5.),
            pos2(rect.left() + 3., rect.bottom() - 5.),
        );
        p.rect_filled(bar, 1., SIM);
    }
    let mut left = rect.left() + 9.;
    if let Some(icon) = icon {
        let center = pos2(left + MENU_ICON / 2., rect.center().y);
        match icon {
            ChatIcon::Provider(provider) => paint_provider_icon(p, center, MENU_ICON, provider, enabled),
            _ => paint_chat_icon(p, center, icon, MUTED),
        }
        left += MENU_ICON + 10.;
    }
    let mut right = rect.right() - 8.;
    if check_right && selected {
        paint_checkmark(p, pos2(right - 5., rect.center().y), SIM);
        right -= 16.;
    } else if let Some((meta_text, meta_color)) = meta {
        let meta_galley = p.layout_no_wrap(meta_text.to_owned(), FontId::monospace(12.), meta_color);
        let mw = meta_galley.size().x;
        let mpos = pos2(right - mw, rect.center().y - meta_galley.size().y * 0.5);
        p.galley(mpos, meta_galley, meta_color);
        right -= mw + 10.;
    }
    let fg = if !enabled {
        rgb(0x6c6e74)
    } else if selected || hovered {
        Color32::WHITE
    } else {
        INK
    };
    let font = FontId::monospace(13.);
    let avail = (right - left).max(16.);
    let shown = fit_label(p, label, &font, avail);
    let text_rect = Rect::from_min_max(pos2(left, rect.top()), pos2(right.max(left + 16.), rect.bottom()));
    let clip = text_rect.intersect(ui.clip_rect());
    let galley = p.layout_no_wrap(shown, font, fg);
    let pos = pos2(left, rect.center().y - galley.size().y * 0.5);
    p.with_clip_rect(clip).galley(pos, galley, fg);
    res
}

#[derive(Default)]
pub struct ChatRow {
    pub open: bool,
    pub pin: bool,
    pub delete: bool,
}

/// One line that ends with an ellipsis instead of overflowing.
fn single_line(p: &Painter, text: &str, size: f32, color: Color32, width: f32) -> std::sync::Arc<Galley> {
    let mut job = text::LayoutJob::simple_singleline(text.into(), FontId::monospace(size), color);
    job.wrap = text::TextWrapping::truncate_at_width(width);
    p.layout_job(job)
}

/// A saved chat: click to open, with pin and delete on the right while the row is in use.
pub fn chat_row(
    ui: &mut Ui,
    title: &str,
    detail: &str,
    provider: Option<Provider>,
    selected: bool,
    pinned: bool,
) -> ChatRow {
    let (rect, res) = ui.allocate_exact_size(vec2(ui.available_width(), 44.), Sense::click());
    if !ui.is_rect_visible(rect) {
        return ChatRow::default();
    }
    // Later widgets are on top, so these take the click instead of the row.
    let slot =
        |n: f32| Rect::from_center_size(pos2(rect.right() - 18. - n * 28., rect.center().y), Vec2::splat(28.));
    let action = |rect, name: &str, hint| {
        ui.interact(rect, res.id.with(name), Sense::click())
            .on_hover_cursor(CursorIcon::PointingHand)
            .on_hover_text(hint)
    };
    let delete = action(slot(1.), "delete", "Delete chat");
    let pin = action(slot(0.), "pin", if pinned { "Unpin" } else { "Pin to the top and always keep" });
    let res = res.on_hover_cursor(CursorIcon::PointingHand);
    let hovered = ui.rect_contains_pointer(rect) || res.has_focus() || pin.has_focus() || delete.has_focus();
    let p = ui.painter();
    if selected || hovered {
        fill_row(ui, rect, if hovered { CHAT_HOVER } else { CHAT_CHOSEN });
    }
    if selected {
        let bar = Rect::from_min_max(
            pos2(rect.left() + 1., rect.top() + 6.),
            pos2(rect.left() + 3., rect.bottom() - 6.),
        );
        p.rect_filled(bar, 1., SIM);
    }
    let mut left = rect.left() + 8.;
    if let Some(provider) = provider {
        paint_provider_icon(p, pos2(left + MENU_ICON / 2., rect.center().y), MENU_ICON, provider, true);
    }
    left += MENU_ICON + 10.;
    let right = if hovered {
        slot(1.).left()
    } else if pinned {
        slot(0.).left()
    } else {
        rect.right() - 8.
    };
    let line = single_line(p, title, 13., if selected { Color32::WHITE } else { INK }, right - left);
    let shortened = line.elided;
    p.galley(pos2(left, rect.top() + 6.), line, INK);
    let detail = single_line(p, detail, 11.5, MUTED, right - left);
    p.galley(pos2(left, rect.bottom() - 6. - detail.size().y), detail, MUTED);
    let color = |res: &Response| if res.hovered() || res.has_focus() { Color32::WHITE } else { MUTED };
    if hovered {
        paint_trash_icon(p, slot(1.).center(), color(&delete));
    }
    if pinned {
        paint_pin_icon(p, slot(0.).center(), if pin.hovered() { Color32::WHITE } else { TEAL }, true);
    } else if hovered {
        paint_pin_icon(p, slot(0.).center(), color(&pin), false);
    }
    let res = if shortened { res.on_hover_text(title) } else { res };
    ChatRow { open: res.clicked(), pin: pin.clicked(), delete: delete.clicked() }
}

fn paint_pin_icon(p: &Painter, center: Pos2, color: Color32, filled: bool) {
    let stroke = Stroke::new(1.3_f32, color);
    let at = |x, y| center + vec2(x, y);
    let body = vec![at(-2., -5.), at(2., -5.), at(2.6, 0.5), at(-2.6, 0.5)];
    p.add(Shape::convex_polygon(body, if filled { color } else { Color32::TRANSPARENT }, stroke));
    p.line_segment([at(-3.6, -5.5), at(3.6, -5.5)], stroke);
    p.line_segment([at(-4.6, 1.), at(4.6, 1.)], stroke);
    p.line_segment([at(0., 1.), at(0., 6.)], stroke);
}

fn paint_trash_icon(p: &Painter, center: Pos2, color: Color32) {
    let stroke = Stroke::new(1.3_f32, color);
    let at = |x, y| center + vec2(x, y);
    p.line_segment([at(-5.2, -3.6), at(5.2, -3.6)], stroke);
    p.add(Shape::line(vec![at(-1.8, -3.6), at(-1.8, -5.6), at(1.8, -5.6), at(1.8, -3.6)], stroke));
    p.add(Shape::line(vec![at(-4., -3.6), at(-3.4, 5.6), at(3.4, 5.6), at(4., -3.6)], stroke));
    p.line_segment([at(-1.3, -1.), at(-1.3, 3.2)], stroke);
    p.line_segment([at(1.3, -1.), at(1.3, 3.2)], stroke);
}

pub fn chat_message_header(ui: &mut Ui, role: &str, copy_body: Option<&str>) {
    let provider = Provider::ALL.iter().copied().find(|p| p.label() == role);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.;
        if let Some(provider) = provider {
            let (icon_rect, _) = ui.allocate_exact_size(vec2(15., 15.), Sense::hover());
            paint_provider_icon(ui.painter(), icon_rect.center(), 15., provider, true);
        }
        ui.label(RichText::new(role).size(12.).color(MUTED));
        if let Some(body) = copy_body {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let (rect, copy) = ui.allocate_exact_size(vec2(28., 22.), Sense::click());
                let copy = copy.on_hover_cursor(CursorIcon::PointingHand);
                let hovered = copy.hovered() || copy.has_focus();
                let pressed = copy.is_pointer_button_down_on();
                if hovered || pressed {
                    let fill = if pressed { rgb(0x282a30) } else { rgb(0x212328) };
                    ui.painter().rect_filled(rect, 2., fill);
                }
                let fg = if pressed {
                    INK
                } else if hovered {
                    MUTED
                } else {
                    rgb(0x5c6068)
                };
                paint_chat_icon(ui.painter(), rect.center(), ChatIcon::Copy, fg);
                copy.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, "Copy reply"));
                if copy.on_hover_text("Copy reply").clicked() {
                    ui.ctx().copy_text(body.to_owned());
                }
            });
        }
    });
}

pub fn chat_message(ui: &mut Ui, role: &str, body: &str) {
    ui.add_space(10.);
    if role == "You" {
        Frame::new()
            .inner_margin(Margin::symmetric(10, 8))
            .corner_radius(3)
            .fill(rgb(0x1f2125))
            .stroke(Stroke::new(1_f32, rgb(0x2e3136)))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.add(Label::new(body).wrap().selectable(true));
            });
    } else {
        chat_message_header(ui, role, Some(body));
        ui.add_space(2.);
        crate::markdown::show(ui, body, 13.);
    }
}

/// Commands for the user to run in their own terminal. SiFlux shows and copies
/// them exactly as validated and never runs them.
pub fn suggested_commands(ui: &mut Ui, commands: &[crate::project::Suggestion]) {
    ui.add_space(6.);
    Frame::new().inner_margin(Margin::symmetric(8, 7)).corner_radius(3).fill(PANEL).stroke(SEP).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.add(
            Label::new(
                RichText::new(
                    "Run these in your own terminal only if you agree with them. SiFlux never runs them.",
                )
                .color(MUTED)
                .size(11.5),
            )
            .wrap(),
        );
        for (index, suggestion) in commands.iter().enumerate() {
            ui.push_id(("command", index), |ui| {
                ui.add_space(6.);
                ui.add(Label::new(crate::markdown::inline(&suggestion.purpose, 13., INK)).wrap());
                for warning in &suggestion.warnings {
                    ui.add(
                        Label::new(RichText::new(format!("Warning: {warning}")).color(AMBER).size(11.5)).wrap(),
                    );
                }
                Frame::new().inner_margin(Margin::symmetric(8, 6)).corner_radius(2).fill(FIELD).stroke(SEP).show(
                    ui,
                    |ui| {
                        ui.set_width(ui.available_width());
                        ui.add(
                            Label::new(RichText::new(&suggestion.command).monospace().color(INK))
                                .wrap()
                                .selectable(true),
                        );
                    },
                );
                ui.add_space(2.);
                if ui.small_button("Copy").on_hover_text("Copy this command exactly as shown").clicked() {
                    ui.ctx().copy_text(suggestion.command.clone());
                }
            });
        }
    });
}

pub fn show_diff(ui: &mut Ui, diff: &str) {
    let colors = |line: &str| match line.as_bytes() {
        [b'+', b' ', ..] => (rgb(0xb1e5c2), rgb(0x173327)),
        [b'-', b' ', ..] => (rgb(0xf0b4b6), rgb(0x3c2126)),
        _ => (INK, Color32::TRANSPARENT),
    };
    // Group adjacent lines so large file replacements stay selectable as blocks.
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.y = 0.;
        let mut remaining = diff;
        let mut lines = diff.split_inclusive('\n').peekable();
        while let Some(line) = lines.next() {
            let (fg, bg) = colors(line);
            let mut len = line.len();
            while let Some(next) = lines.next_if(|next| colors(next) == (fg, bg)) {
                len += next.len();
            }
            let (block, rest) = remaining.split_at(len);
            remaining = rest;
            let text = block.strip_suffix('\n').unwrap_or(block);
            Frame::new().fill(bg).inner_margin(Margin::symmetric(4, 2)).show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.add(Label::new(RichText::new(text).monospace().color(fg)).selectable(true));
            });
        }
    });
}

/// A search on one line without a box: an icon, the text and a line below them.
pub fn search_line(ui: &mut Ui, rect: Rect, id: Id, edit: TextEdit, hint: &str) -> Response {
    search_line_in(ui, rect, rect, id, edit, hint)
}

/// The text only takes `room`, and the line is as wide as `rect`.
fn search_line_in(ui: &mut Ui, rect: Rect, room: Rect, id: Id, edit: TextEdit, hint: &str) -> Response {
    let icon = ui.interact(rect.with_max_x(rect.left() + 24.), id.with("icon"), Sense::CLICK);
    let field = Rect::from_min_max(room.min + vec2(24., 3.), room.max - vec2(4., 4.));
    let edit = pane(ui, field, "search-line").add(
        edit.id(id)
            .hint_text(RichText::new(hint).color(MUTED))
            .frame(false)
            .desired_width(field.width())
            .min_size(field.size())
            .vertical_align(Align::Center),
    );
    let icon = icon.on_hover_cursor(CursorIcon::Text);
    if icon.clicked() {
        edit.request_focus();
    }
    let focused = edit.has_focus();
    let p = ui.painter();
    field_hover(p, rect, &edit.union(icon));
    paint_search_icon(p, pos2(rect.left() + 10., rect.center().y), if focused { SIM } else { MUTED });
    let line = if focused { Stroke::new(1.5_f32, SEARCH_LINE) } else { Stroke::new(1_f32, BORDER) };
    p.hline(rect.x_range(), rect.bottom() - 1., line);
    edit
}

/// Draws a button that empties a search with text in it. Returns the room before it, and whether it was used.
fn clear_search(ui: &Ui, rect: Rect, id: Id, query: &mut String) -> (Rect, bool) {
    if query.is_empty() {
        return (rect, false);
    }
    let p = ui.painter();
    let (field, clear) = rect.split_left_right_at_x(rect.right() - 26.);
    let button = ui.interact(clear, id.with("clear"), Sense::click());
    button.widget_info(|| WidgetInfo::labeled(WidgetType::Button, ui.is_enabled(), "Clear search"));
    if button.hovered() || button.has_focus() {
        p.circle_filled(clear.center(), 9., BORDER);
    }
    text(p, clear.center(), Align2::CENTER_CENTER, "×", 15., INK);
    let cleared = button.on_hover_cursor(CursorIcon::PointingHand).on_hover_text("Clear search").clicked();
    if cleared {
        query.clear();
    }
    (field, cleared)
}

/// A [`search_line`] with a button that empties it.
pub fn search_field(ui: &mut Ui, id: Id, query: &mut String, hint: &str, size: Vec2) -> Response {
    let (_, rect) = ui.allocate_space(size);
    let (field, cleared) = clear_search(ui, rect, id, query);
    let edit = TextEdit::singleline(query).char_limit(256);
    let mut edit = search_line_in(ui, rect, field, id, edit, hint);
    if cleared {
        edit.mark_changed();
        edit.request_focus();
    }
    edit
}
