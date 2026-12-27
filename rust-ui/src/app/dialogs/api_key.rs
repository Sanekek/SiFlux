//! The key for a service that SiFlux talks to directly.
use super::{
    icon::Icon,
    question::{below, field},
};
use crate::{
    App, Result,
    assistant::{
        keys::{Secret, State},
        provider::Provider,
    },
    theme::{INK, MUTED, TEAL, dialog_button, dialog_footer, dialog_header, rgb, text},
};
use eframe::egui::*;

/// The text field. Its state goes when the window does, so that no copy of the key stays there.
pub(super) const FIELD: &str = "api-key";
const WIDTH: f32 = 408.;
/// Where remembered keys go.
const STORE: &str = if cfg!(windows) {
    "the Windows Credential Manager"
} else if cfg!(target_os = "macos") {
    "your Keychain"
} else {
    "the password store of your desktop"
};
/// Room for the numbers of the steps.
const NUMBERS: f32 = 22.;

pub struct ApiKey {
    pub provider: Provider,
    pub key: zeroize::Zeroizing<String>,
    pub remember: bool,
    /// Whether the password store had the key when this last looked.
    known: bool,
    error: String,
    opened: bool,
}

impl ApiKey {
    pub fn new(provider: Provider, remember: bool) -> Self {
        Self { provider, key: Default::default(), remember, known: remember, error: String::new(), opened: true }
    }
}

/// The name of the server in an address.
fn server(url: &str) -> &str {
    let rest = url.trim_start_matches("https://");
    rest.split('/').next().unwrap_or(rest)
}

/// One step after its number, which is beside the first `height`.
fn step<R>(ui: &mut Ui, number: &str, height: f32, content: impl FnOnce(&mut Ui) -> R) -> R {
    let left = ui.max_rect().left();
    let shown = Frame::NONE.inner_margin(Margin { left: NUMBERS as i8, ..Default::default() }).show(ui, |ui| {
        ui.set_width(ui.available_width());
        content(ui)
    });
    let middle = pos2(left, shown.response.rect.top() + height / 2.);
    text(ui.painter(), middle, Align2::LEFT_CENTER, number, 13., TEAL);
    shown.inner
}

impl App {
    pub(super) fn api_key_dialog(&mut self, ui: &mut Ui, state: &mut ApiKey) -> bool {
        ui.set_width(WIDTH);
        ui.spacing_mut().item_spacing = vec2(8., 0.);
        let header = dialog_header(ui, WIDTH, 39.);
        Icon::Key.paint(ui.painter(), header.left_center() + vec2(14., -9.));
        let title = format!("{} API key", state.provider.label());
        text(ui.painter(), header.left_center() + vec2(40., 0.), Align2::LEFT_CENTER, &title, 13., INK);
        Frame::NONE.inner_margin(14).show(ui, |ui| self.api_key_steps(ui, state)).inner
    }

    fn api_key_steps(&mut self, ui: &mut Ui, state: &mut ApiKey) -> bool {
        let provider = state.provider;
        let saved = self.agent.keys.state(provider) != State::Missing;
        let removable = self.agent.keys.removable(provider);
        ui.set_width(WIDTH - 28.);
        step(ui, "1", 30., |ui| {
            ui.horizontal(|ui| {
                ui.label("Create a key");
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let page = provider.key_page();
                    let label = format!("Open {}", server(page));
                    let width = label.len() as f32 * 7.9 + 24.;
                    if dialog_button(ui, &label, width, false, INK).on_hover_text(page).clicked() {
                        ui.ctx().open_url(OpenUrl::new_tab(page));
                    }
                });
            });
        });
        ui.add_space(12.);
        let field = step(ui, "2", 36., |ui| {
            let edit = TextEdit::singleline(&mut *state.key)
                .id(Id::new(FIELD))
                .password(true)
                .hint_text(if saved { "Paste a new key" } else { "Paste key" })
                .char_limit(512);
            let field = field(ui, edit, std::mem::take(&mut state.opened), &mut state.error);
            if state.error.is_empty() {
                let host = provider.api().map(|api| api.host().header()).unwrap_or_default();
                below(ui, &format!("Only sent to {host}."), false)
                    .on_hover_text(format!("SiFlux sends the key only to {}", provider.destination()));
            } else {
                below(ui, &state.error, true);
            }
            ui.add_space(12.);
            // A key that the preferences did not know of may turn up while the window is open.
            let known = self.agent.keys.remembered(provider);
            state.remember |= known && !std::mem::replace(&mut state.known, known);
            let absent = self.agent.keys.absent.clone();
            // The tick stays as it was, in case that the store is only away for now.
            let mut off = false;
            let tick = if absent.is_some() { &mut off } else { &mut state.remember };
            let remember = ui.add_enabled(absent.is_none(), Checkbox::new(tick, "Remember"));
            if let Some(reason) = absent {
                remember.on_disabled_hover_text(&reason);
                below(ui, "No password store found.", false).on_hover_text(reason);
            } else {
                remember
                    .on_hover_text(format!("Saved in {STORE}. Otherwise SiFlux forgets the key when it closes."));
                if self.agent.keys.plain {
                    below(ui, "Not encrypted: your keyring has no password.", false).on_hover_text(
                        "Anyone with a copy of your files can read what it has. Give the keyring a password, for \
                         example in the app Passwords and Keys.",
                    );
                }
            }
            field
        });
        ui.add_space(14.);
        let (save, cancel, remove) = dialog_footer(ui, |ui| {
            let save = dialog_button(ui, "Save", 73., true, INK).clicked();
            let cancel = dialog_button(ui, "Cancel", 73., false, MUTED).clicked();
            let remove = removable
                && ui
                    .with_layout(Layout::left_to_right(Align::Center), |ui| {
                        dialog_button(ui, "Remove key", 102., false, rgb(0xd8b3ae)).clicked()
                    })
                    .inner;
            (save, cancel, remove)
        });
        if cancel || ui.input(|i| i.key_pressed(Key::Escape)) {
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
