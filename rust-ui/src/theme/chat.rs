//! Chat workbench styles, icons, buttons, popups, rows, messages, command suggestions and diffs.
use super::*;
use crate::assistant::provider::Provider;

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
