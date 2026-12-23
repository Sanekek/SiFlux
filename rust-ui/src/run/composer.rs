//! The line below the serial output and the plot that sends messages to the sketch.
use super::{controls::*, *};
use eframe::egui::text::{CCursor, CCursorRange};
use embedded_lab::desktop::UART_MESSAGE_LIMIT;

/// What follows each message: its name, how code writes it and its bytes.
const ENDINGS: [(&str, &str, &str); 4] =
    [("Newline", "\\n", "\n"), ("Carriage return", "\\r", "\r"), ("Both", "\\r\\n", "\r\n"), ("Nothing", "", "")];
const HISTORY: usize = 100;

#[derive(Default)]
pub(super) struct Composer {
    pub(super) message: String,
    /// Which of [`ENDINGS`].
    ending: usize,
    /// Sent messages, the latest last and each only once.
    history: Vec<String>,
    /// The message that Up brought back, and what the person had typed before.
    recalled: Option<(usize, String)>,
    /// The keys go to the message.
    pub(super) typing: bool,
}

impl Composer {
    /// Bring back an older message, or a newer one down to what the person had typed.
    fn recall(&mut self, older: bool) {
        // An edited message is a new one.
        let recalled = self.recalled.take().filter(|(n, _)| self.history.get(*n) == Some(&self.message));
        let at = recalled.as_ref().map_or(self.history.len(), |(n, _)| *n);
        let next = if older { at.checked_sub(1) } else { Some(at + 1) };
        let Some(next) = next.filter(|n| *n <= self.history.len()) else {
            self.recalled = recalled;
            return;
        };
        let draft = recalled.map_or_else(|| self.message.clone(), |(_, draft)| draft);
        match self.history.get(next) {
            Some(message) => {
                self.message.clone_from(message);
                self.recalled = Some((next, draft));
            }
            None => self.message = draft,
        }
    }

    fn remember(&mut self) {
        self.recalled = None;
        let message = std::mem::take(&mut self.message);
        if !message.is_empty() {
            self.history.retain(|old| *old != message);
            self.history.push(message);
            if self.history.len() > HISTORY {
                self.history.remove(0);
            }
        }
    }

    /// `unavailable` says why a message cannot go out now, `live` whether that may change by itself.
    pub(super) fn show(
        &mut self,
        ui: &mut Ui,
        preview: bool,
        unavailable: Option<&str>,
        live: bool,
        send: impl FnOnce(&[u8]) -> bool,
    ) {
        let area = ui.max_rect();
        let id = |name: &str| Id::new(("serial", preview, name));
        let p = ui.painter().clone();
        p.rect_filled(area, 0., PAPER);
        let tip = pos2(area.left() + 22., area.center().y);
        let prompt = [vec2(-4., -4.), Vec2::ZERO, vec2(-4., 4.)].map(|d| tip + d).to_vec();
        p.add(Shape::line(prompt, Stroke::new(1.6_f32, if live { MARK } else { FAINT })));

        let field = id("Message");
        if self.typing {
            let pressed = |key| ui.input_mut(|i| i.consume_key(Modifiers::NONE, key));
            if let Some(older) =
                pressed(Key::ArrowUp).then_some(true).or_else(|| pressed(Key::ArrowDown).then_some(false))
            {
                self.recall(older);
                let mut state = TextEdit::load_state(ui.ctx(), field).unwrap_or_default();
                let end = CCursor::new(self.message.chars().count());
                state.cursor.set_char_range(Some(CCursorRange::one(end)));
                state.store(ui.ctx(), field);
            }
        }

        let used = self.message.len() + ENDINGS[self.ending].2.len();
        let too_long = used > UART_MESSAGE_LIMIT;
        let reason = unavailable
            .or_else(|| too_long.then_some("Shorten the message to 255 UTF-8 bytes including the line ending."));
        let empty = self.message.is_empty();
        let (mut clicked, mut chosen) = (false, false);
        let mut right = area.right() - 10.;
        if live && !empty {
            let (label, color) = if too_long {
                let room = UART_MESSAGE_LIMIT - ENDINGS[self.ending].2.len();
                (format!("{} / {room}", self.message.len()), Color32::LIGHT_RED)
            } else {
                ("Enter ↵".into(), if reason.is_some() { FAINT } else { MARK })
            };
            let label = p.layout_no_wrap(label, FontId::monospace(12.), color);
            let size = vec2(label.size().x + 18., 24.);
            let rect = Rect::from_min_size(pos2(right - size.x, area.center().y - size.y / 2.), size);
            let sense = if reason.is_none() { Sense::click() } else { Sense::hover() };
            let button = ui.interact(rect, id("Send"), sense);
            button.widget_info(|| WidgetInfo::labeled(WidgetType::Button, reason.is_none(), "Send"));
            if !too_long {
                let fill = match reason {
                    Some(_) => BUTTON,
                    None if button.hovered() => rgb(0x33465a),
                    None => rgb(0x293747),
                };
                p.rect_filled(rect, 2., fill);
            }
            if button.has_focus() {
                p.rect_stroke(rect, 2., Stroke::new(1.5_f32, MARK), StrokeKind::Inside);
            }
            p.galley(rect.center() - label.size() / 2., label, color);
            clicked = match reason {
                Some(reason) => button.on_hover_text(reason).clicked(),
                None => button.on_hover_cursor(CursorIcon::PointingHand).on_hover_text("Send").clicked(),
            };
            right = rect.left() - 4.;
        }
        if live {
            let code = ENDINGS[self.ending].1;
            let label = p.layout_no_wrap(
                if code.is_empty() { "none" } else { code }.into(),
                FontId::monospace(12.),
                Color32::PLACEHOLDER,
            );
            let width = label.size().x + 32.;
            let rect = Rect::from_min_size(pos2(right - width, area.center().y - 13.), vec2(width, 26.));
            let mut place = pane(ui, rect, "line-ending");
            let button = quiet(&mut place, "Line ending", width, false);
            let open = Popup::is_id_open(ui.ctx(), Popup::default_response_id(&button));
            if open {
                p.rect(rect, 2., BUTTON, BUTTON_BORDER, StrokeKind::Inside);
            }
            let color = if button.hovered() || open { INK } else { FAINT };
            p.galley(pos2(rect.left() + 8., rect.center().y - label.size().y / 2.), label, color);
            arrow(&p, pos2(rect.right() - 12., rect.center().y + 0.5), color);
            let button = button.on_hover_text("Added after each message");
            menu(&button, RectAlign::TOP_END, 216., |ui| {
                for (n, (name, code, _)) in ENDINGS.into_iter().enumerate() {
                    if row(ui, name, code, if n == self.ending { MARK } else { INK }) {
                        (self.ending, chosen) = (n, true);
                        ui.close();
                    }
                }
            });
            right = rect.left() - 8.;
        }

        let rect = Rect::from_min_max(pos2(area.left() + 35., area.top() + 1.), pos2(right, area.bottom()));
        // The draft comes back with the next run.
        let mut nothing = String::new();
        let edit = pane(ui, rect.with_max_x(rect.right().max(rect.left() + 20.)), "message").add(
            TextEdit::singleline(if live { &mut self.message } else { &mut nothing })
                .id(field)
                .interactive(live)
                .font(FontId::monospace(TEXT))
                .text_color(INK)
                .hint_text(RichText::new(unavailable.unwrap_or("Send a message")).size(TEXT).color(FAINT))
                .frame(false)
                .margin(Margin::ZERO)
                .min_size(rect.size())
                .desired_width(rect.width())
                .vertical_align(Align::Center),
        );
        let enter = edit.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
        if live && (clicked || enter) {
            let bytes = format!("{}{}", self.message, ENDINGS[self.ending].2);
            if reason.is_none() && !bytes.is_empty() && send(bytes.as_bytes()) {
                self.remember();
            }
        }
        if live && (clicked || enter || chosen) {
            edit.request_focus();
        }
        self.typing = live && edit.has_focus();
        if empty != self.message.is_empty() {
            ui.ctx().request_repaint();
        }
        let line = if self.typing { Stroke::new(1_f32, MARK) } else { SEP };
        p.hline(area.x_range(), area.top() + 0.5, line);
    }
}

#[cfg(test)]
mod tests;
