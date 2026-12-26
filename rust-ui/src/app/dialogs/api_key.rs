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
    error: String,
    opened: bool,
}

impl ApiKey {
    pub fn new(provider: Provider, remember: bool) -> Self {
        Self { provider, key: Default::default(), remember, error: String::new(), opened: true }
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
            let missing = self.agent.keys.available.clone().and_then(|known| known.err());
            state.remember &= missing.is_none();
            let remember = ui.add_enabled(missing.is_none(), Checkbox::new(&mut state.remember, "Remember"));
            match missing {
                Some(reason) => {
                    remember.on_disabled_hover_text(&reason);
                    below(ui, "No password store found.", false).on_hover_text(reason);
                }
                None => {
                    remember.on_hover_text(format!(
                        "Saved in {STORE}. Otherwise SiFlux forgets the key when it closes."
                    ));
                }
            }
            field
        });
        ui.add_space(14.);
        let (save, cancel, remove) = dialog_footer(ui, |ui| {
            let save = dialog_button(ui, "Save", 73., true, INK).clicked();
            let cancel = dialog_button(ui, "Cancel", 73., false, MUTED).clicked();
            let remove = saved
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
            self.remove_api_key(provider, ui.ctx())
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
        let old = self.agent.keys.get(state.provider).cloned();
        if old.is_none() && state.key.trim().is_empty() && self.agent.keys.remembered(state.provider) {
            // The key is still in the password store, and may stay there.
            return if state.remember { Ok(()) } else { self.remove_api_key(state.provider, ctx) };
        }
        let secret = match &old {
            _ if !state.key.trim().is_empty() => Secret::new(&state.key)?,
            Some(old) => old.clone(),
            None => return Err("Paste a key first.".into()),
        };
        let changed = old.as_ref() != Some(&secret);
        self.agent.keys.set(state.provider, secret, state.remember, &self.book, ctx)?;
        self.save_key_list();
        if changed && self.agent.provider == state.provider {
            self.agent.catalog.reset();
        }
        Ok(())
    }

    fn remove_api_key(&mut self, provider: Provider, ctx: &Context) -> Result<()> {
        self.agent.keys.remove(provider, &self.book, ctx)?;
        self.save_key_list();
        if self.agent.provider == provider {
            self.agent.catalog.reset();
        }
        Ok(())
    }
}
