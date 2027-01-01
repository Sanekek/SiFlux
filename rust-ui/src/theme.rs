//! Fusion palette and logical geometry from the original SiFlux desktop.
//!
//! Chat workbench styles, icons and widgets live in `theme/chat.rs` and are re-exported here.
mod chat;
pub use chat::*;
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
    let windows_bold =
        windows_bold_font_path(std::env::var_os("SystemRoot").or_else(|| std::env::var_os("WINDIR")).as_deref());
    let installed: Vec<(Option<&str>, std::path::PathBuf, u32)> = if cfg!(test) {
        Vec::new()
    } else if cfg!(target_os = "windows") {
        vec![(None, windows_bold, 0)]
    } else if cfg!(target_os = "macos") {
        vec![(None, std::path::PathBuf::from("/System/Library/Fonts/Menlo.ttc"), 1)]
    } else {
        vec![
            (
                Some("/usr/share/fonts/TTF/JetBrainsMonoNerdFont-Regular.ttf"),
                std::path::PathBuf::from("/usr/share/fonts/TTF/JetBrainsMonoNerdFont-Bold.ttf"),
                0,
            ),
            (
                Some("/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf"),
                std::path::PathBuf::from("/usr/share/fonts/truetype/dejavu/DejaVuSansMono-Bold.ttf"),
                0,
            ),
        ]
    };
    let mut bold = None;
    for (regular, path, index) in &installed {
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
    ctx.options_mut(|o| {
        o.input_options.line_scroll_speed = LINE_SCROLL_SPEED;
        o.input_options.scroll_zoom_speed = SCROLL_ZOOM_SPEED;
    });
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
pub(crate) const CORNER: u8 = 3;

type Fills = Vec<(Rect, Color32)>;

/// Shows rows without space around them. The background of a row at the edge gets the corners of the popup.
pub fn edge_rows<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    let id = Id::new("edge-rows");
    let slot = ui.painter().add(Shape::Noop);
    let outer = ui.data_mut(|d| d.remove_temp::<Fills>(id));
    ui.data_mut(|d| d.insert_temp(id, Fills::default()));
    let shown = ui.scope(|ui| {
        ui.spacing_mut().item_spacing = Vec2::ZERO;
        ui.visuals_mut().clip_rect_margin = 0.;
        add(ui)
    });
    let whole = shown.response.rect;
    let fills = ui.data_mut(|d| d.remove_temp::<Fills>(id)).unwrap_or_default();
    if let Some(outer) = outer {
        ui.data_mut(|d| d.insert_temp(id, outer));
    }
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

/// Quiet text tab with a 2px bottom accent line while active.
pub fn underline_tab(ui: &mut Ui, active: bool, label: &str) -> Response {
    let text_w = ui.painter().layout_no_wrap(label.into(), FontId::monospace(13.), INK).size().x;
    let (rect, res) = ui.allocate_exact_size(vec2(text_w + 8., 24.), Sense::click());
    let res = res.on_hover_cursor(CursorIcon::PointingHand);
    res.widget_info(|| WidgetInfo::selected(WidgetType::RadioButton, true, active, label));
    let color = if active {
        INK
    } else if res.hovered() || res.has_focus() {
        rgb(0xd0d2d6)
    } else {
        DETAIL
    };
    let p = ui.painter();
    text(p, rect.center(), Align2::CENTER_CENTER, label, 13., color);
    if active {
        let line =
            Rect::from_min_max(pos2(rect.left() + 4., rect.bottom() - 2.), pos2(rect.right() - 4., rect.bottom()));
        p.rect_filled(line, 0., SIM);
    }
    res
}

/// An [`underline_tab`] that sets `current` to `option`.
pub fn underline_tab_value<T: PartialEq>(ui: &mut Ui, current: &mut T, option: T, label: &str) -> Response {
    let mut res = underline_tab(ui, *current == option, label);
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
pub(crate) const OUTPUT_BAR_HEIGHT: f32 = 32.;

pub fn tab(ui: &mut Ui, x: f32, label: &str, width: f32, on: bool) -> Response {
    let r = Rect::from_min_size(ui.max_rect().min + vec2(x, 0.), vec2(width, OUTPUT_BAR_HEIGHT));
    let res = ui.interact(r, ui.id().with(label), Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
    let p = ui.painter();
    if on {
        p.rect_filled(r, 0., PAPER);
        p.rect_filled(Rect::from_min_size(r.min, vec2(width, 2.)), 0., SIM);
    } else if res.hovered() || res.has_focus() {
        p.rect_filled(r.with_max_y(r.bottom() - 1.), 0., rgb(0x26282c));
    }
    let divider = Stroke::new(1_f32, Color32::from_rgba_unmultiplied(0x38, 0x39, 0x3c, 90));
    p.vline(r.right() - 0.5, r.y_range(), divider);
    let color = if on {
        INK
    } else if res.hovered() || res.has_focus() {
        rgb(0xd0d2d6)
    } else {
        DETAIL
    };
    text(p, r.left_center() + vec2(12., 0.5), Align2::LEFT_CENTER, label, 13., color);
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

/// Logical pixels per mouse-wheel line notch across scrollable panes.
pub const LINE_SCROLL_SPEED: f32 = 72.;
/// Zoom speed for Ctrl/Cmd+scroll, keeping one wheel notch at one step.
pub const SCROLL_ZOOM_SPEED: f32 = 0.2 / LINE_SCROLL_SPEED;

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
                (scroll.state.offset[axis] + sign as f32 * 54.).clamp(0., content - visible);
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

fn windows_bold_font_path(root: Option<&std::ffi::OsStr>) -> std::path::PathBuf {
    let base = root
        .filter(|value| !value.is_empty())
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::path::PathBuf::from(r"C:\Windows"));
    base.join("Fonts").join("consolab.ttf")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_bold_font_path_uses_system_root_and_falls_back() {
        let custom = windows_bold_font_path(Some(std::ffi::OsStr::new(r"D:\Win")));
        assert_eq!(custom, std::path::PathBuf::from(r"D:\Win").join("Fonts").join("consolab.ttf"));

        let fallback = windows_bold_font_path(None);
        assert_eq!(fallback, std::path::PathBuf::from(r"C:\Windows").join("Fonts").join("consolab.ttf"));

        let empty = windows_bold_font_path(Some(std::ffi::OsStr::new("")));
        assert_eq!(empty, std::path::PathBuf::from(r"C:\Windows").join("Fonts").join("consolab.ttf"));
    }
}
