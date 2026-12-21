//! Fusion palette and logical geometry from the original SiFlux desktop.
use eframe::egui::*;
pub const fn rgb(v: u32) -> Color32 {
    Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
}
pub const PANEL: Color32 = rgb(0x1a1b1d);
pub const PAPER: Color32 = rgb(0x131416);
pub const INK: Color32 = rgb(0xe0e1e3);
pub const MUTED: Color32 = rgb(0xadafb4);
pub const BORDER: Color32 = rgb(0x38393c);
pub const FIELD: Color32 = rgb(0x151618);
pub const BUTTON_BORDER: Stroke = Stroke { width: 1., color: rgb(0x454649) };
/// Simulator destination accent; USB board destinations use `canvas::TEAL`.
pub const SIM: Color32 = rgb(0x8fa8ff);
pub const SEP: Stroke = Stroke { width: 1., color: BORDER };

pub fn setup(ctx: &Context) {
    let mut fonts = FontDefinitions::default();
    // Use only fixed system font locations, never fonts selected by a project.
    for path in [
        "/usr/share/fonts/TTF/JetBrainsMonoNerdFont-Regular.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf",
    ] {
        if let Ok(bytes) = std::fs::read(path) {
            fonts.font_data.insert("host".into(), FontData::from_owned(bytes).into());
            fonts.families.entry(FontFamily::Monospace).or_default().insert(0, "host".into());
            break;
        }
    }
    ctx.set_fonts(fonts);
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
pub fn flat(ui: &mut Ui, r: Rect, label: &str, on: bool) -> Response {
    let res = ui.interact(r, ui.id().with(label), Sense::click());
    let fill = if on || res.hovered() || res.has_focus() { rgb(0x343639) } else { rgb(0x222326) };
    ui.painter().rect(r, 2., fill, BUTTON_BORDER, StrokeKind::Inside);
    text(ui.painter(), r.center(), Align2::CENTER_CENTER, label, 13., INK);
    res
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
pub fn gradient(p: &Painter, r: Rect, from: Color32, to: Color32) {
    let mut mesh = Mesh::default();
    for (point, color) in
        [(r.left_top(), from), (r.right_top(), from), (r.right_bottom(), to), (r.left_bottom(), to)]
    {
        mesh.colored_vertex(point, color)
    }
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(2, 3, 0);
    p.add(mesh);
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

pub fn chat_message(ui: &mut Ui, role: &str, body: &str) {
    ui.add_space(9.);
    if role == "You" {
        Frame::new()
            .outer_margin(Margin { left: 16, ..Default::default() })
            .inner_margin(Margin::symmetric(10, 7))
            .corner_radius(6)
            .fill(rgb(0x27292c))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.add(Label::new(body).wrap().selectable(true));
            });
    } else {
        ui.colored_label(crate::TEAL, role);
        ui.add(Label::new(body).wrap().selectable(true));
    }
}

/// Warnings, such as tools that run without a sandbox.
pub const AMBER: Color32 = rgb(0xdfbf93);

/// Commands for the user to run in their own terminal. SiFlux shows and copies
/// them exactly as validated and never runs them.
pub fn suggested_commands(ui: &mut Ui, commands: &[crate::project::Suggestion]) {
    ui.add_space(6.);
    ui.add(
        Label::new(
            RichText::new("Run these in your own terminal only if you agree with them. SiFlux never runs them.")
                .color(MUTED)
                .size(12.),
        )
        .wrap(),
    );
    for (index, suggestion) in commands.iter().enumerate() {
        ui.push_id(("command", index), |ui| {
            ui.add_space(6.);
            ui.add(Label::new(&suggestion.purpose).wrap());
            for warning in &suggestion.warnings {
                ui.add(Label::new(RichText::new(format!("Warning: {warning}")).color(AMBER).size(12.)).wrap());
            }
            Frame::new().inner_margin(Margin::symmetric(8, 6)).corner_radius(4).fill(FIELD).stroke(SEP).show(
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
            if ui.small_button("Copy").on_hover_text("Copy this command exactly as shown").clicked() {
                ui.ctx().copy_text(suggestion.command.clone());
            }
        });
    }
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

pub fn search_field(
    ui: &mut Ui,
    id: Id,
    query: &mut String,
    hint: &str,
    size: Vec2,
    focus_color: Color32,
) -> Response {
    let (_, rect) = ui.allocate_space(size);
    let p = ui.painter().clone();
    let radius = ui.visuals().widgets.inactive.corner_radius;
    p.rect_filled(rect, radius, PAPER);
    let mut field = rect;
    let mut cleared = false;
    if !query.is_empty() {
        let (input, clear) = rect.split_left_right_at_x(rect.right() - 26.);
        field = input;
        let button = ui.interact(clear, id.with("clear"), Sense::click());
        button.widget_info(|| WidgetInfo::labeled(WidgetType::Button, ui.is_enabled(), "Clear search"));
        if button.hovered() || button.has_focus() {
            p.circle_filled(clear.center(), 9., BORDER);
        }
        text(&p, clear.center(), Align2::CENTER_CENTER, "×", 15., INK);
        if button.on_hover_cursor(CursorIcon::PointingHand).on_hover_text("Clear search").clicked() {
            query.clear();
            cleared = true;
        }
    }
    let mut edit = pane(ui, field, "search").add(
        TextEdit::singleline(query)
            .id(id)
            .hint_text(RichText::new(hint).color(MUTED))
            .char_limit(256)
            .frame(false)
            .margin(Margin { left: 28, right: 5, top: 0, bottom: 0 })
            .min_size(field.size())
            .desired_width(field.width() - 33.)
            .vertical_align(Align::Center),
    );
    if cleared {
        edit.mark_changed();
        edit.request_focus();
    }
    let accent = if edit.has_focus() { focus_color } else { MUTED };
    let border = if edit.has_focus() {
        focus_color
    } else if edit.hovered() {
        MUTED
    } else {
        BORDER
    };
    p.rect_stroke(rect, radius, Stroke::new(1_f32, border), StrokeKind::Inside);
    let center = rect.left_center() + vec2(12., -1.);
    let stroke = Stroke::new(1.5_f32, accent);
    p.circle_stroke(center, 4.5, stroke);
    p.line_segment([center + vec2(3., 3.), center + vec2(7., 7.)], stroke);
    edit
}
