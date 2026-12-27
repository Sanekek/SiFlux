//! The bar below the header while an external app waits for the user: for permission to use the project,
//! for trust in it before a build, or for an upload. It also shows each upload of an app.
use super::*;
use crate::assistant::{provider::Provider, runs::reach};
use std::time::Duration;

const HEIGHT: f32 = 40.;
const NEEDS: &str = " needs permission to access your project.";
const WANTS: &str = " wants to build and simulate this project.";
/// Buttons that appear below the mouse take no click for a moment.
const GUARD: Duration = Duration::from_millis(if cfg!(test) { 0 } else { 500 });

/// Its label, width and hint.
type BarButton<'a> = (&'a str, f32, &'a str);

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
            let buttons = [("Allow", 73., hints[0]), ("Don’t allow", 102., hints[1])];
            if let Some(button) = self.app_bar(ctx, &client, NEEDS, "", &buttons, true) {
                self.decide_bridge(connection, button == 0);
            }
        } else if let Some(client) = self.bridge.runs.undecided() {
            let client = client.to_owned();
            let hint = format!(
                "Assistants can then build and simulate it by themselves. {} SiFlux asks again after changes from \
                 another program, new libraries or another board.",
                reach().0
            );
            let buttons = [("Trust", 73., hint.as_str()), ("Don’t trust", 102., "Nothing is built")];
            match self.app_bar(ctx, &client, WANTS, "", &buttons, true) {
                Some(0) => self.trust_app_run(ctx),
                Some(_) => self.decline_app_run(),
                None => {}
            }
        } else if let Some((_, client, asks)) = self.bridge.runs.upload_asks() {
            let client = client.to_owned();
            match asks {
                Some(since) => self.ask_app_upload(ctx, &client, since.elapsed()),
                None => self.show_app_upload(ctx, &client),
            }
        }
    }

    fn ask_app_upload(&mut self, ctx: &Context, client: &str, since: Duration) {
        let about = format!(" wants to upload to {}.", self.board().name);
        let complete = self.proven_fully();
        let [allow, once] = self.upload_hints(client);
        let skip = ("Skip", 73., "Nothing is uploaded");
        // As in the chat, the user then decides about each upload.
        let each = self.confirm_hardware || !complete;
        let note = match each {
            true if !complete => " Not every state of the circuit could be checked.",
            true => "",
            false => " Allow lasts until you unplug it.",
        };
        let buttons: &[BarButton] = if each {
            &[("Upload", 73., &once), skip]
        } else {
            &[("Allow", 73., &allow), ("Once", 73., &once), skip]
        };
        let free = since >= GUARD && self.ready_to_upload();
        if since < GUARD {
            ctx.request_repaint_after(GUARD - since);
        }
        match self.app_bar(ctx, client, &about, note, buttons, free) {
            Some(button) if button + 1 == buttons.len() => self.skip_app_upload(),
            Some(button) => self.allow_app_upload(ctx, !each && button == 0),
            None => {}
        }
    }

    fn show_app_upload(&mut self, ctx: &Context, client: &str) {
        let board = self.board().name;
        let about = match self.upload_activity() {
            Some(("Uploading", _, scope, _)) => format!(" uploads to {scope}"),
            Some(("Reading Serial", ..)) => format!(" reads what {board} prints."),
            _ => format!(" wants to upload to {board}. SiFlux checks the program first."),
        };
        let stop = [("Stop", 73., "Stop this upload")];
        if self.app_bar(ctx, client, &about, "", &stop, true).is_some() {
            self.stop_app_upload();
        }
    }

    /// Shows what an app wants, with buttons from the right. The one that was clicked is there in the same
    /// frame. The note goes away first when there is little room.
    fn app_bar(
        &self,
        ctx: &Context,
        client: &str,
        about: &str,
        note: &str,
        buttons: &[BarButton],
        free: bool,
    ) -> Option<usize> {
        let frame = Frame::NONE.fill(rgb(0x1b2024));
        TopBottomPanel::top("access")
            .exact_height(HEIGHT)
            .frame(frame)
            .show(ctx, |ui| {
                if self.dialog.is_some() {
                    ui.disable();
                }
                let bar = ui.max_rect();
                let place = UiBuilder::new()
                    .max_rect(bar.shrink2(vec2(10., 0.)))
                    .layout(Layout::right_to_left(Align::Center));
                let (clicked, right) = ui
                    .scope_builder(place, |ui| {
                        if !free {
                            ui.disable();
                        }
                        let (mut clicked, mut right) = (None, bar.right());
                        for (index, (label, width, hint)) in buttons.iter().enumerate() {
                            let main = index == 0;
                            let color = if main { INK } else { MUTED };
                            let button = dialog_button(ui, label, *width, main, color).on_hover_text(*hint);
                            clicked = button.clicked().then_some(index).or(clicked);
                            right = button.rect.left();
                        }
                        (clicked, right)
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
                let wide = |line: &str| p.layout_no_wrap(line.into(), font.clone(), INK).size().x;
                let end = room.left() + wide(&line);
                if end + wide(note) <= room.right() {
                    text(&p, pos2(end, room.center().y), Align2::LEFT_CENTER, note, 13., MUTED);
                }
                ui.interact(room, ui.id().with("client"), Sense::hover())
                    .on_hover_text(format!("The app calls itself “{client}”. SiFlux cannot check that."));
                clicked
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
