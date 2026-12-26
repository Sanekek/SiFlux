//! The bar below the header while an external app waits for permission to use the project.
use super::*;
use crate::assistant::provider::Provider;

const HEIGHT: f32 = 40.;
const NEEDS: &str = " needs permission to access your project.";

/// The icon of the company behind an app, by the name that the app gives itself.
fn app_icon(name: &str) -> ChatIcon {
    const KNOWN: [(&str, Provider); 8] = [
        ("claude code", Provider::ClaudeCode),
        ("claude", Provider::Anthropic),
        ("codex", Provider::Codex),
        ("chatgpt", Provider::OpenAi),
        ("gemini", Provider::Gemini),
        ("antigravity", Provider::Antigravity),
        ("opencode", Provider::OpenCode),
        ("lm studio", Provider::LmStudio),
    ];
    let name = name.to_lowercase().replace(['-', '_'], " ");
    let known = KNOWN.iter().find(|(app, _)| name.starts_with(app));
    known.map_or(ChatIcon::Plug, |(_, provider)| ChatIcon::Provider(*provider))
}

impl App {
    /// It stays until the user decides or the app disconnects.
    pub(super) fn access_bar(&mut self, ctx: &Context) {
        let Some((connection, client)) = self.bridge.asks() else { return };
        let client = client.to_owned();
        let frame = Frame::NONE.fill(rgb(0x1b2024));
        TopBottomPanel::top("access").exact_height(HEIGHT).frame(frame).show(ctx, |ui| {
            if self.dialog.is_some() {
                ui.disable();
            }
            let bar = ui.max_rect();
            let buttons =
                UiBuilder::new().max_rect(bar.shrink2(vec2(10., 0.))).layout(Layout::right_to_left(Align::Center));
            let (allow, deny, right) = ui
                .scope_builder(buttons, |ui| {
                    let allow = dialog_button(ui, "Allow", 73., true, INK).on_hover_text(
                        "It can read this project and suggest changes. You decide about each one. This ends when \
                         it disconnects or you open another project.",
                    );
                    let deny = dialog_button(ui, "Don’t allow", 102., false, MUTED)
                        .on_hover_text("It can ask again after it reconnects");
                    (allow.clicked(), deny.clicked(), deny.rect.left())
                })
                .inner;
            paint_chat_icon(ui.painter(), bar.left_center() + vec2(22., 0.), app_icon(&client), INK);
            let room = Rect::from_min_max(bar.min + vec2(40., 0.), pos2(right - 8., bar.bottom()));
            let p = ui.painter().with_clip_rect(room);
            let font = FontId::monospace(13.);
            // A long name must not hide what the app wants.
            let rest = p.layout_no_wrap(NEEDS.into(), font.clone(), INK).size().x;
            let line = fit_label(&p, &client, &font, room.width() - rest) + NEEDS;
            text(&p, room.left_center(), Align2::LEFT_CENTER, &line, 13., INK);
            ui.interact(room, ui.id().with("client"), Sense::hover())
                .on_hover_text(format!("The app calls itself “{client}”. SiFlux cannot check that."));
            if allow || deny {
                self.decide_bridge(connection, allow);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn apps_get_the_icon_of_their_provider() {
        let provider = |name: &str| match app_icon(name) {
            ChatIcon::Provider(provider) => Some(provider),
            _ => None,
        };
        assert_eq!(provider("Claude Desktop"), Some(Provider::Anthropic));
        assert_eq!(provider("claude-code"), Some(Provider::ClaudeCode));
        assert_eq!(provider("codex-mcp-client"), Some(Provider::Codex));
        assert_eq!(provider("Cursor"), None);
        assert_eq!(provider("Not Claude"), None);
    }
}
