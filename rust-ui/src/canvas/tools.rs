//! The row above the wiring: what changes the circuit or the run on the left, how it is shown on the right.
use super::*;

const SIZE: Vec2 = vec2(28., 28.);
const GAP: f32 = 2.;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tool {
    Undo,
    Redo,
    Pause,
    Resume,
    Restart,
    Diff,
    Highlight,
    Free,
    Fit,
}

impl Tool {
    fn name(self) -> &'static str {
        match self {
            Self::Undo => "Undo",
            Self::Redo => "Redo",
            Self::Pause => "Pause",
            Self::Resume => "Resume",
            Self::Restart => "Restart",
            Self::Diff => "Last circuit diff",
            Self::Highlight => "Highlight connections",
            Self::Free => "Free placement",
            Self::Fit => "Reset view",
        }
    }

    /// Pause and Resume are one button, so it keeps the keyboard focus.
    fn id(self) -> Id {
        Id::new(("circuit-tool", if self == Self::Resume { Self::Pause } else { self }.name()))
    }

    /// A quiet icon that gets its frame under the pointer. `on` is set for a switch.
    fn button(self, ui: &mut Ui, enabled: bool, on: Option<bool>) -> bool {
        let name = self.name();
        let response = ui.add_enabled(enabled, |ui: &mut Ui| {
            let (_, rect) = ui.allocate_space(SIZE);
            let response = ui.interact(rect, self.id(), Sense::click());
            let enabled = ui.is_enabled();
            response.widget_info(|| match on {
                Some(on) => WidgetInfo::selected(WidgetType::Checkbox, enabled, on, name),
                None => WidgetInfo::labeled(WidgetType::Button, enabled, name),
            });
            let on = on == Some(true);
            let hot = enabled && (response.hovered() || response.has_focus());
            if hot {
                ui.painter().rect(rect, 2., rgb(0x292a2d), BUTTON_BORDER, StrokeKind::Inside);
            } else if on {
                ui.painter().rect_filled(rect, 2., TEAL.gamma_multiply(0.1));
            }
            let color = match (on, hot) {
                (true, _) => TEAL,
                (_, true) => Color32::WHITE,
                _ => MUTED,
            };
            // A disabled painter fades the color by itself.
            self.paint(ui.painter(), rect.center(), color);
            response
        });
        let hint = match self {
            Self::Undo => format!("{name} · {}", crate::shortcuts::mac_or("Ctrl+Z", "Cmd+Z")),
            Self::Redo => format!("{name} · {}", crate::shortcuts::mac_or("Ctrl+Shift+Z", "Cmd+Shift+Z")),
            Self::Pause => Shortcut::Pause.hint(ui.ctx(), name),
            Self::Resume => Shortcut::Run.hint(ui.ctx(), name),
            _ => name.into(),
        };
        response
            .on_hover_cursor(CursorIcon::PointingHand)
            .on_hover_text(&hint)
            .on_disabled_hover_text(hint)
            .clicked()
    }

    fn paint(self, p: &Painter, center: Pos2, color: Color32) {
        let stroke = Stroke::new(1.4_f32, color);
        let at = |x: f32, y: f32| center + vec2(x, y);
        let line = |points: Vec<Pos2>| p.add(Shape::line(points, stroke));
        match self {
            Self::Undo | Self::Redo => {
                let side = if self == Self::Undo { 1. } else { -1. };
                let at = |x: f32, y: f32| at(x * side, y);
                line(vec![at(-2.6, -5.4), at(-6., -2.), at(-2.6, 1.4)]);
                let mut tail = vec![at(-6., -2.)];
                tail.extend((0..=12).map(|step| {
                    let turn = Vec2::angled((step as f32 / 12. - 0.5) * std::f32::consts::PI) * 3.9;
                    at(1.6 + turn.x, 1.9 + turn.y)
                }));
                tail.push(at(-2., 5.8));
                line(tail);
            }
            Self::Pause => {
                // Whole pixels keep both bars sharp and equally wide.
                let scale = p.pixels_per_point();
                let snap = |v: f32| (v * scale).round() / scale;
                let size = vec2(snap(3.), snap(12.));
                for x in [-5., 2.] {
                    let corner = at(x, -6.);
                    p.rect_filled(Rect::from_min_size(pos2(snap(corner.x), snap(corner.y)), size), 0., color);
                }
            }
            Self::Resume => {
                let points = vec![at(-4., -6.), at(6., 0.), at(-4., 6.)];
                p.add(Shape::convex_polygon(points, color, Stroke::NONE));
            }
            Self::Restart => paint_chat_icon(p, center, ChatIcon::Refresh, color),
            Self::Diff => {
                line(vec![at(-4., -2.5), at(4., -2.5)]);
                line(vec![at(0., -6.5), at(0., 1.5)]);
                line(vec![at(-4., 5.5), at(4., 5.5)]);
            }
            Self::Highlight => {
                // A bright wire between two dark pins.
                line(vec![at(-5., 5.), at(-5., 0.), at(5., 0.), at(5., -5.)]);
                for (x, y) in [(-5., 5.), (5., -5.)] {
                    p.circle_filled(at(x, y), 2.4, color);
                    p.circle_filled(at(x, -y), 1.2, color.gamma_multiply(0.6));
                }
            }
            Self::Free => {
                // A part beside the grid dots, not on them.
                for (x, y) in [(-6., -6.), (0., -6.), (6., -6.), (-6., 0.), (-6., 6.)] {
                    p.circle_filled(at(x, y), 1., color);
                }
                p.rect_stroke(Rect::from_min_max(at(-1.8, -1.8), at(6.2, 6.2)), 0.6, stroke, StrokeKind::Middle);
            }
            Self::Fit => {
                for (x, y) in [(-1., -1.), (1., -1.), (1., 1.), (-1., 1.)] {
                    line(vec![at(x * 6.5, y * 3.), at(x * 6.5, y * 6.5), at(x * 3., y * 6.5)]);
                }
                p.rect_stroke(Rect::from_center_size(center, vec2(5.4, 4.4)), 0.5, stroke, StrokeKind::Middle);
            }
        }
    }
}

/// The part of the row that is free for tools.
fn row(ui: &Ui, inset: f32) -> Rect {
    let r = ui.max_rect();
    Rect::from_min_max(r.min + vec2(8. + inset, 5.), r.right_top() + vec2(-8., 39.))
}

/// What is left for the drawing.
fn below(ui: &Ui) -> Rect {
    let r = ui.max_rect();
    r.with_min_y(r.top() + 40.)
}

/// Draws tools next to each other and returns the space they took.
fn tools(ui: &mut Ui, area: Rect, id: &str, content: impl FnOnce(&mut Ui)) -> Rect {
    let mut bar = pane(ui, area, id);
    bar.spacing_mut().item_spacing.x = GAP;
    bar.horizontal(content).response.rect
}

/// Where a number of tools at the right edge start, after those on the left.
fn from_right(area: Rect, count: f32, left: Rect) -> Rect {
    area.with_min_x((area.right() - count * SIZE.x - (count - 1.) * GAP).max(left.right() + GAP))
}

impl Canvas {
    pub(super) fn toolbar(
        &mut self,
        ui: &mut Ui,
        g: &mut Value,
        locked: bool,
        sample: Sample,
        contacts: &mut Contacts,
    ) -> Rect {
        if sample.ready {
            self.checks.close(ui.ctx());
            return self.live_toolbar(ui, contacts);
        }
        self.end_live();
        let area = row(ui, self.bar_inset);
        let left = tools(ui, area, "wiring-edit-tools", |ui| {
            for (tool, command) in [(Tool::Undo, Command::Undo), (Tool::Redo, Command::Redo)] {
                if tool.button(ui, !locked && self.enabled(command), None) {
                    self.command = Some(command);
                }
            }
        });
        let right = from_right(area, if self.diff_available { 4. } else { 3. }, left);
        tools(ui, right, "wiring-view-tools", |ui| {
            if self.diff_available && Tool::Diff.button(ui, true, None) {
                self.show_diff = true;
            }
            self.highlight_tool(ui);
            if Tool::Free.button(ui, !locked, Some(self.free)) {
                self.free = !self.free;
            }
            if Tool::Fit.button(ui, true, None) {
                self.zoom = 0.;
            }
        });

        let between = area.with_min_x(left.right() + 4.).with_max_x(right.left() - 4.);
        if between.is_positive() {
            let adc_shown = !locked && self.adc_choice(&mut pane(ui, between, "wiring-pin-mode"), g);
            if adc_shown {
                self.checks.close(ui.ctx());
            } else {
                self.checks_pill(ui, between);
            }
        } else {
            self.checks.close(ui.ctx());
        }
        below(ui)
    }

    fn highlight_tool(&mut self, ui: &mut Ui) {
        if Tool::Highlight.button(ui, true, Some(self.highlight)) {
            self.highlight = !self.highlight;
        }
    }

    /// The same row during a run.
    fn live_toolbar(&mut self, ui: &mut Ui, contacts: &mut Contacts) -> Rect {
        self.begin_live(contacts);
        let area = row(ui, self.bar_inset);
        let left = tools(ui, area, "live-run-tools", |ui| {
            let pause = if contacts.paused { Tool::Resume } else { Tool::Pause };
            if pause.button(ui, true, None) {
                contacts.paused = !contacts.paused;
            }
            // An assistant waits for the result of its own run.
            if Tool::Restart.button(ui, !contacts.fixed, None) {
                contacts.restart = true;
            }
        });
        tools(ui, from_right(area, 2., left), "live-view-tools", |ui| {
            self.highlight_tool(ui);
            if Tool::Fit.button(ui, true, None) {
                self.live.auto_fit = true;
            }
        });
        let board = below(ui);
        if self.live.auto_fit && board.is_positive() && self.live.drag.is_none() {
            self.fit_scene(board, 2.5);
        }
        board
    }

    /// Offers the other mode of the ESP32 pin that was clicked last, if it can read a voltage.
    fn adc_choice(&mut self, ui: &mut Ui, g: &mut Value) -> bool {
        if let Some(pin) =
            self.pending.as_deref().and_then(|p| p.strip_prefix("uno.GPIO")).and_then(|n| n.parse::<u8>().ok())
            && let Some(board) = g["parts"]["uno"].as_str().and_then(embedded_lab::desktop::wiring_board)
            && let Some(cap) = embedded_lab::desktop::esp_adc_capability(board, pin)
            && cap.warning().is_none()
        {
            let enabled = g["esp_adc"].as_array().is_some_and(|pins| pins.contains(&json!(pin)));
            let (action, short) = if enabled { ("Use digital", "Digital") } else { ("Use ADC", "ADC") };
            let label = format!("GPIO{pin}");
            let full = format!("{action} · {}", printed(&self.info, &label));
            ui.spacing_mut().button_padding.x = 6.;
            let font = TextStyle::Button.resolve(ui.style());
            let room = ui.available_width() - 12.;
            let fits = |label: &str| ui.painter().layout_no_wrap(label.into(), font.clone(), INK).size().x <= room;
            let label = [&full, action].into_iter().find(|label| fits(label)).unwrap_or(short);
            if ui.add(Button::new(label).wrap_mode(TextWrapMode::Extend)).on_hover_text(&full).clicked() {
                self.edit(g, |_, next| {
                    let mut pins = next["esp_adc"].as_array().cloned().unwrap_or_default();
                    if enabled {
                        pins.retain(|p| *p != pin);
                    } else {
                        pins.push(json!(pin));
                    }
                    next["esp_adc"] = json!(pins);
                });
            }
            return true;
        }
        false
    }
}
