//! The key for a service that SiFlux talks to directly.
use super::icon::Icon;
use crate::{
    App, Result,
    assistant::{
        keys::{Secret, State},
        provider::Provider,
    },
    theme::{self, AMBER, INK, MUTED, SIM, TEAL, dialog_close, dialog_header, fit_label, rgb},
};
use eframe::egui::*;

/// The text field. Its state goes when the window does, so that no copy of the key stays there.
pub(super) const FIELD: &str = "api-key";
const WIDTH: f32 = 432.;

/// Short name of where remembered keys are stored on this OS.
const STORE_SHORT: &str = if cfg!(windows) {
    "Windows Credential Manager"
} else if cfg!(target_os = "macos") {
    "macOS Keychain"
} else {
    "your desktop keyring"
};

pub struct ApiKey {
    pub provider: Provider,
    pub key: zeroize::Zeroizing<String>,
    pub remember: bool,
    /// Whether the password store had the key when this last looked.
    known: bool,
    error: String,
    opened: bool,
    reveal: bool,
}

impl ApiKey {
    pub fn new(provider: Provider, remember: bool) -> Self {
        Self {
            provider,
            key: Default::default(),
            remember,
            known: remember,
            error: String::new(),
            opened: true,
            reveal: false,
        }
    }
}

/// The host portion of a provider key-management URL.
fn server(url: &str) -> &str {
    let rest = url.trim_start_matches("https://");
    rest.split('/').next().unwrap_or(rest)
}

#[derive(Clone, Copy)]
enum BtnKind {
    Primary,
    Quiet,
    Danger,
}

fn footer_button(ui: &mut Ui, label: &str, kind: BtnKind) -> Response {
    let font = FontId::monospace(11.5);
    let galley = ui.painter().layout_no_wrap(label.into(), font, Color32::PLACEHOLDER);
    let width = (galley.size().x + 22.).max(68.);
    let (rect, res) = ui.allocate_exact_size(vec2(width, 25.), Sense::click());
    res.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, label));
    let active = res.is_pointer_button_down_on();
    let hot = res.hovered() || res.has_focus();
    let (fill, stroke, ink) = match kind {
        BtnKind::Primary => {
            if active {
                (rgb(0x23252a), rgb(0x52555c), Color32::WHITE)
            } else if hot {
                (rgb(0x33363c), rgb(0x5a5d64), Color32::WHITE)
            } else {
                (rgb(0x282a2f), rgb(0x45474c), INK)
            }
        }
        BtnKind::Quiet => {
            if active {
                (rgb(0x181a1d), rgb(0x3c3e44), INK)
            } else if hot {
                (rgb(0x27292e), rgb(0x45474d), INK)
            } else {
                (rgb(0x1d1f23), rgb(0x2e3035), rgb(0x9b9fa6))
            }
        }
        BtnKind::Danger => {
            if active {
                (rgb(0x231719), rgb(0x4d3135), rgb(0xf0b4b6))
            } else if hot {
                (rgb(0x2c1e20), rgb(0x5b3a3e), rgb(0xf0b4b6))
            } else {
                (rgb(0x1d1f23), rgb(0x3c2a2c), rgb(0xd89b96))
            }
        }
    };
    let p = ui.painter();
    p.rect(rect, 2., fill, Stroke::new(1_f32, stroke), StrokeKind::Inside);
    p.galley(rect.center() - galley.size() / 2., galley, ink);
    res.on_hover_cursor(CursorIcon::PointingHand)
}

fn provider_link(ui: &mut Ui, label: &str, url: &str, max_width: f32) -> Response {
    let font = FontId::monospace(11.);
    let shown = fit_label(ui.painter(), label, &font, max_width);
    let galley = ui.painter().layout_no_wrap(shown, font, Color32::PLACEHOLDER);
    let size = galley.size();
    let (rect, res) = ui.allocate_exact_size(vec2(size.x, 16.), Sense::click());
    res.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, label));
    let hot = res.hovered() || res.has_focus();
    let fg = if hot { rgb(0xb5c6ff) } else { SIM };
    let p = ui.painter();
    p.galley(pos2(rect.left(), rect.center().y - size.y / 2.), galley, fg);
    if hot {
        let y = rect.center().y + size.y / 2. + 1.;
        p.hline(rect.x_range(), y, Stroke::new(1_f32, fg));
    }
    res.on_hover_cursor(CursorIcon::PointingHand).on_hover_text(url)
}

fn eye_button(ui: &mut Ui, revealed: bool) -> Response {
    let hint = if revealed { "Hide key" } else { "Show key" };
    let (rect, res) = ui.allocate_exact_size(vec2(24., 24.), Sense::click());
    res.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, hint));
    let hot = res.hovered() || res.has_focus();
    let p = ui.painter();
    if hot {
        p.rect_filled(rect, 2., rgb(0x23252a));
    }
    let fg = if hot { INK } else { rgb(0x7c7f86) };
    let stroke = Stroke::new(1.25_f32, fg);
    let c = rect.center();
    // Upper and lower eye arcs
    let arc = |sign: f32| -> Vec<Pos2> {
        (-6..=6)
            .map(|i| {
                let t = i as f32 / 6.;
                pos2(c.x + t * 5.8, c.y + sign * (1. - t * t) * 3.4)
            })
            .collect()
    };
    p.add(Shape::line(arc(-1.), stroke));
    p.add(Shape::line(arc(1.), stroke));
    p.circle_stroke(c, 1.5, stroke);
    if revealed {
        p.line_segment([c + vec2(-5., -4.5), c + vec2(5., 4.5)], stroke);
    }
    res.on_hover_cursor(CursorIcon::PointingHand).on_hover_text(hint)
}

fn amber_notice(ui: &mut Ui, message: &str, hover: &str) {
    let res = Frame::new()
        .fill(Color32::from_rgba_unmultiplied(223, 191, 147, 20))
        .stroke(Stroke::new(1_f32, Color32::from_rgba_unmultiplied(223, 191, 147, 62)))
        .corner_radius(3)
        .inner_margin(Margin::symmetric(10, 7))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.with_layout(Layout::left_to_right(Align::Min), |ui| {
                ui.spacing_mut().item_spacing.x = 8.;
                let (icon, _) = ui.allocate_exact_size(vec2(14., 16.), Sense::hover());
                let at = |x, y| icon.min + vec2(x, y);
                let stroke = Stroke::new(1.25_f32, AMBER);
                let p = ui.painter();
                p.add(Shape::closed_line(vec![at(7., 2.), at(13.2, 13.), at(0.8, 13.)], stroke));
                p.line_segment([at(7., 5.5), at(7., 9.2)], stroke);
                p.circle_filled(at(7., 11.2), 0.75, AMBER);
                ui.add(Label::new(RichText::new(message).size(11.).color(AMBER)).wrap());
            });
        })
        .response;
    res.on_hover_text(hover);
}

fn status_pill(p: &Painter, left: f32, center_y: f32, label: &str, fg: Color32, bg: Color32) {
    let font = FontId::monospace(10.5);
    let galley = p.layout_no_wrap(label.into(), font, fg);
    let w = 22. + galley.size().x;
    let h = 18.;
    let rect = Rect::from_min_size(pos2(left, center_y - h / 2.), vec2(w, h));
    p.rect_filled(rect, 2., bg);
    p.circle_filled(pos2(rect.left() + 8.5, center_y), 2.5, fg);
    p.galley(pos2(rect.left() + 15.5, center_y - galley.size().y / 2.), galley, fg);
}

impl App {
    pub(super) fn api_key_dialog(&mut self, ui: &mut Ui, state: &mut ApiKey) -> bool {
        let provider = state.provider;
        let key_state = self.agent.keys.state(provider);
        let has_key = key_state != State::Missing;
        let removable = self.agent.keys.removable(provider);

        ui.set_width(WIDTH);
        ui.spacing_mut().item_spacing = Vec2::ZERO;

        // Header
        let header = dialog_header(ui, WIDTH, 40.);
        Icon::Key.paint(ui.painter(), header.left_center() + vec2(15., -9.));
        let title = format!("{} API key", provider.label());
        let title_rect = ui.painter().text(
            header.left_center() + vec2(40., 0.),
            Align2::LEFT_CENTER,
            &title,
            FontId::monospace(13.5),
            INK,
        );
        match key_state {
            State::Remembered | State::Waiting => {
                status_pill(
                    ui.painter(),
                    title_rect.right() + 9.,
                    header.center().y,
                    "Saved",
                    TEAL,
                    Color32::from_rgba_unmultiplied(72, 212, 190, 30),
                );
            }
            State::Session => {
                status_pill(
                    ui.painter(),
                    title_rect.right() + 9.,
                    header.center().y,
                    "Session only",
                    MUTED,
                    rgb(0x282a2f),
                );
            }
            State::Failed(_) => {
                status_pill(
                    ui.painter(),
                    title_rect.right() + 9.,
                    header.center().y,
                    "Unavailable",
                    AMBER,
                    Color32::from_rgba_unmultiplied(223, 191, 147, 26),
                );
            }
            State::Missing => {}
        }
        let closed = dialog_close(ui, header, "Close").clicked();

        // Body
        let body_w = WIDTH - 32.;
        let field = Frame::NONE
            .inner_margin(Margin::symmetric(16, 14))
            .show(ui, |ui| {
                ui.set_width(body_w);
                ui.spacing_mut().item_spacing = Vec2::ZERO;

                // Label + clickable provider console link
                ui.horizontal(|ui| {
                    ui.label(RichText::new("API key").size(11.5).color(MUTED));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let page = provider.key_page();
                        let label = format!("{} ↗", server(page));
                        if provider_link(ui, &label, page, body_w - 70.).clicked() {
                            ui.ctx().open_url(OpenUrl::new_tab(page));
                        }
                    });
                });

                ui.add_space(6.);

                // Password field + inline Show/Hide eye toggle inside one crisp bordered box.
                // Left-to-right keeps Tab order natural (field -> eye); clicking eye keeps field focus.
                let bg_idx = ui.painter().add(Shape::Noop);
                let (box_rect, (field, eye)) = ui
                    .allocate_ui_with_layout(vec2(body_w, 31.), Layout::left_to_right(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing = Vec2::ZERO;
                        let field = ui
                            .allocate_ui_with_layout(
                                vec2(body_w - 28., 31.),
                                Layout::left_to_right(Align::Center),
                                |ui| {
                                    let edit = TextEdit::singleline(&mut *state.key)
                                        .id(Id::new(FIELD))
                                        .password(!state.reveal)
                                        .hint_text(if has_key {
                                            "Paste a new key to replace…"
                                        } else {
                                            "Paste key…"
                                        })
                                        .char_limit(512)
                                        .frame(false)
                                        .desired_width(f32::INFINITY)
                                        .margin(Margin { left: 9, right: 4, top: 6, bottom: 6 });
                                    let res = ui.add(edit);
                                    if std::mem::take(&mut state.opened) {
                                        res.request_focus();
                                    }
                                    if res.changed() {
                                        state.error.clear();
                                    }
                                    res
                                },
                            )
                            .inner;
                        let eye = eye_button(ui, state.reveal);
                        if eye.clicked() {
                            state.reveal = !state.reveal;
                            if field.lost_focus() {
                                field.request_focus();
                            }
                        }
                        ui.add_space(4.);
                        (field, eye)
                    })
                    .into_inner_and_rect();
                let border = if !state.error.is_empty() {
                    rgb(0xcf7976)
                } else if field.has_focus() {
                    rgb(0x5b78b8)
                } else if field.hovered() || eye.hovered() || ui.rect_contains_pointer(box_rect) {
                    rgb(0x4c5059)
                } else {
                    rgb(0x35373d)
                };
                ui.painter().set(
                    bg_idx,
                    epaint::RectShape::new(box_rect, 3., rgb(0x131416), Stroke::new(1_f32, border), StrokeKind::Inside),
                );

                // Reassurance or error line directly beneath input
                ui.add_space(6.);
                if state.error.is_empty() {
                    let host = provider.api().map(|api| api.host().header()).unwrap_or_default();
                    ui.label(RichText::new(format!("Only sent to {host} over TLS.")).size(11.).color(rgb(0x7c7f86)))
                        .on_hover_text(format!("SiFlux sends the key only to {}", provider.destination()));
                } else {
                    ui.add(Label::new(RichText::new(&state.error).size(11.5).color(rgb(0xff9794))).wrap());
                }

                // Remember in password store switch row
                ui.add_space(12.);
                let known = self.agent.keys.remembered(provider);
                state.remember |= known && !std::mem::replace(&mut state.known, known);
                let absent = self.agent.keys.absent.clone();
                let enabled = absent.is_none();
                let on = enabled && state.remember;

                let mut toggle_clicked = false;
                ui.add_enabled_ui(enabled, |ui| {
                    ui.with_layout(Layout::left_to_right(Align::Min), |ui| {
                        ui.spacing_mut().item_spacing.x = 10.;
                        let (sw_rect, _) = ui.allocate_exact_size(vec2(28., 18.), Sense::hover());
                        let sw = theme::switch(ui, sw_rect, "Remember in password store", on);
                        let sw = if let Some(reason) = &absent {
                            sw.on_disabled_hover_text(reason)
                        } else {
                            sw.on_hover_cursor(CursorIcon::PointingHand).on_hover_text(format!(
                                "Saved in {STORE_SHORT}. Otherwise SiFlux forgets the key when it closes."
                            ))
                        };
                        if sw.clicked() {
                            toggle_clicked = true;
                        }
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 2.;
                            let label = ui.add(
                                Label::new(RichText::new("Remember in password store").size(12.).color(INK))
                                    .selectable(false)
                                    .sense(if enabled { Sense::CLICK } else { Sense::hover() }),
                            );
                            let label = if let Some(reason) = &absent {
                                label.on_disabled_hover_text(reason)
                            } else {
                                label.on_hover_cursor(CursorIcon::PointingHand)
                            };
                            if label.clicked() {
                                toggle_clicked = true;
                            }
                            let sub = if absent.is_some() {
                                "No password store found. Session only.".to_owned()
                            } else {
                                format!("Saved in {STORE_SHORT}, or this session only.")
                            };
                            let sub_res =
                                ui.add(Label::new(RichText::new(sub).size(10.5).color(rgb(0x7c7f86))).wrap());
                            if let Some(reason) = &absent {
                                sub_res.on_disabled_hover_text(reason);
                            }
                        });
                    });
                });
                if enabled && toggle_clicked {
                    state.remember = !state.remember;
                }

                if enabled && self.agent.keys.plain {
                    ui.add_space(10.);
                    amber_notice(
                        ui,
                        "Not encrypted: your keyring has no password. Set a keyring password in Passwords and Keys.",
                        "Anyone with a copy of your files can read what it has. Give the keyring a password, for \
                         example in the app Passwords and Keys.",
                    );
                }

                field
            })
            .inner;

        // Framed footer with 1px divider and fixed 25px height
        let (sep, _) = ui.allocate_exact_size(vec2(WIDTH, 1.), Sense::hover());
        ui.painter().rect_filled(sep, 0., rgb(0x2b2d31));

        let (remove, cancel, save) = Frame::new()
            .fill(rgb(0x151618))
            .corner_radius(CornerRadius { sw: 3, se: 3, ..Default::default() })
            .inner_margin(Margin { left: 16, right: 12, top: 8, bottom: 8 })
            .show(ui, |ui| {
                ui.allocate_ui_with_layout(vec2(WIDTH - 28., 25.), Layout::left_to_right(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 8.;
                    let remove = removable && footer_button(ui, "Remove key", BtnKind::Danger).clicked();
                    let (save, cancel) = ui
                        .with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.spacing_mut().item_spacing.x = 8.;
                            let save = footer_button(ui, "Save", BtnKind::Primary).clicked();
                            let cancel = footer_button(ui, "Cancel", BtnKind::Quiet).clicked();
                            (save, cancel)
                        })
                        .inner;
                    (remove, cancel, save)
                })
                .inner
            })
            .inner;

        if closed || cancel || ui.input(|i| i.key_pressed(Key::Escape)) {
            return false;
        }
        let done = if remove {
            self.remove_api_key(provider, ui.ctx());
            Ok(())
        } else if save || field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
            self.save_api_key(state, ui.ctx())
        } else {
            return true;
        };
        let Err(error) = done else { return false };
        state.error = error.to_string();
        field.request_focus();
        true
    }

    /// Without a new key only whether it is remembered changes.
    fn save_api_key(&mut self, state: &ApiKey, ctx: &Context) -> Result<()> {
        let provider = state.provider;
        let absent = self.agent.keys.absent.is_some();
        let old = self.agent.keys.get(provider).cloned();
        let secret = match &old {
            _ if !state.key.trim().is_empty() => Secret::new(&state.key)?,
            // Nothing changes, and without a password store nothing can.
            Some(_) if absent || state.remember == self.agent.keys.remembered(provider) => return Ok(()),
            Some(old) => old.clone(),
            // The key is still in the password store.
            None if self.agent.keys.remembered(provider) => {
                if !state.remember && !absent {
                    self.remove_api_key(provider, ctx);
                }
                return Ok(());
            }
            None => return Err("Paste a key first.".into()),
        };
        let changed = old.as_ref() != Some(&secret);
        self.agent.keys.set(provider, secret, state.remember && !absent, &self.book, ctx);
        self.save_key_list();
        if changed && self.agent.provider == provider {
            self.agent.catalog.reset();
        }
        Ok(())
    }

    fn remove_api_key(&mut self, provider: Provider, ctx: &Context) {
        self.agent.keys.remove(provider, &self.book, ctx);
        self.save_key_list();
        if self.agent.provider == provider {
            self.agent.catalog.reset();
        }
    }
}

trait InnerAndRect<T> {
    fn into_inner_and_rect(self) -> (Rect, T);
}

impl<T> InnerAndRect<T> for InnerResponse<T> {
    fn into_inner_and_rect(self) -> (Rect, T) {
        (self.response.rect, self.inner)
    }
}
