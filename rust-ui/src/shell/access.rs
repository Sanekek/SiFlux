//! The bar below the header while an external app waits for the user: for permission to use the project,
//! or for trust in it before a build.
use super::*;
use crate::assistant::{provider::Provider, runs::reach};

const HEIGHT: f32 = 40.;
const NEEDS: &str = " needs permission to access your project.";
const WANTS: &str = " wants to build and simulate this project.";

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
        if let Some((connection, client)) = self.bridge.asks() {
            let client = client.to_owned();
            let hint = "It can read and change this project, and build and simulate it once you trust it. You can \
                undo each change. This ends when it disconnects or you open another project.";
            let hints = [hint, "It can ask again after it reconnects"];
            if let Some(allow) = self.question(ctx, &client, NEEDS, ["Allow", "Don’t allow"], hints) {
                self.decide_bridge(connection, allow);
            }
        } else if let Some(client) = self.bridge.runs.undecided() {
            let client = client.to_owned();
            let hint = format!(
                "Assistants can then build and simulate it by themselves. {} SiFlux asks again after changes from \
                 another program, new libraries or another board.",
                reach().0
            );
            let hints = [hint.as_str(), "Nothing is built"];
            match self.question(ctx, &client, WANTS, ["Trust", "Don’t trust"], hints) {
                Some(true) => self.trust_app_run(ctx),
                Some(false) => self.decline_app_run(),
                None => {}
            }
        }
    }

    /// Asks about an app. The answer is there in the frame of the click.
    fn question(
        &self,
        ctx: &Context,
        client: &str,
        about: &str,
        [yes, no]: [&str; 2],
        [yes_hint, no_hint]: [&str; 2],
    ) -> Option<bool> {
        let frame = Frame::NONE.fill(rgb(0x1b2024));
        TopBottomPanel::top("access")
            .exact_height(HEIGHT)
            .frame(frame)
            .show(ctx, |ui| {
                if self.dialog.is_some() {
                    ui.disable();
                }
                let bar = ui.max_rect();
                let buttons = UiBuilder::new()
                    .max_rect(bar.shrink2(vec2(10., 0.)))
                    .layout(Layout::right_to_left(Align::Center));
                let (allow, deny, right) = ui
                    .scope_builder(buttons, |ui| {
                        let allow = dialog_button(ui, yes, 73., true, INK).on_hover_text(yes_hint);
                        let deny = dialog_button(ui, no, 102., false, MUTED).on_hover_text(no_hint);
                        (allow.clicked(), deny.clicked(), deny.rect.left())
                    })
                    .inner;
                paint_chat_icon(ui.painter(), bar.left_center() + vec2(22., 0.), app_icon(client), INK);
                let room = Rect::from_min_max(bar.min + vec2(40., 0.), pos2(right - 8., bar.bottom()));
                let p = ui.painter().with_clip_rect(room);
                let font = FontId::monospace(13.);
                // A long name must not hide what the app wants.
                let rest = p.layout_no_wrap(about.into(), font.clone(), INK).size().x;
                let line = fit_label(&p, client, &font, room.width() - rest) + about;
                text(&p, room.left_center(), Align2::LEFT_CENTER, &line, 13., INK);
                ui.interact(room, ui.id().with("client"), Sense::hover())
                    .on_hover_text(format!("The app calls itself “{client}”. SiFlux cannot check that."));
                (allow || deny).then_some(allow)
            })
            .inner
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
