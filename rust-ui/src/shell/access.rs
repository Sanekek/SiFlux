//! The bar below the header while an external app waits for the user: for permission to use the project,
//! for trust in it before a build, or for an upload. It also shows each upload of an app.
use super::*;
use crate::assistant::uploads::Asker;
use crate::assistant::{provider::Provider, runs::reach};
use std::time::{Duration, Instant};

const HEIGHT: f32 = 40.;
const NEEDS: &str = " needs permission to access your project.";
const WANTS: &str = " wants to build and simulate this project.";
/// Buttons that appear below the mouse take no click for a moment.
const GUARD: Duration = Duration::from_millis(if cfg!(test) { 0 } else { 500 });

/// How long this bar is there without a break.
fn shown_for(ctx: &Context, key: &str) -> Duration {
    let (frame, now) = (ctx.cumulative_frame_nr(), Instant::now());
    let since = ctx.data_mut(|data| {
        let shown = data.get_temp_mut_or_insert_with(Id::new("access bar"), || (String::new(), 0_u64, now));
        if shown.0 != key || shown.1 + 1 < frame {
            *shown = (key.to_owned(), frame, now);
        }
        shown.1 = frame;
        shown.2
    });
    now - since
}

/// Its label, width and hint.
type BarButton<'a> = (&'a str, f32, &'a str);

/// The icon of the company behind an app, by the name that the app gives itself.
pub(crate) fn app_icon(name: &str) -> ChatIcon {
    const KNOWN: [(&str, Provider); 10] = [
        ("claude code", Provider::ClaudeCode),
        ("claude", Provider::Anthropic),
        ("codex", Provider::Codex),
        ("chatgpt", Provider::OpenAi),
        ("gemini", Provider::Gemini),
        ("antigravity", Provider::Antigravity),
        ("opencode", Provider::OpenCode),
        ("github copilot", Provider::Copilot),
        ("copilot", Provider::Copilot),
        ("lm studio", Provider::LmStudio),
    ];
    let name = name.to_lowercase().replace(['-', '_'], " ");
    let known = KNOWN.iter().find(|(app, _)| name.starts_with(app));
    known.map_or(ChatIcon::Plug, |(_, provider)| ChatIcon::Provider(*provider))
}

impl App {
    /// It stays until the user decides or the app disconnects.
    pub(super) fn access_bar(&mut self, ctx: &Context) {
        // What is on comes before any question.
        if self.bridge.runs.uploading() || matches!(self.agent.uploads.asker(), Some(Asker::App(_))) {
            return self.show_app_upload(ctx);
        }
        if let Some((connection, client)) = self.bridge.asks() {
            let client = client.to_owned();
            let uploads = if self.app_uploads_allowed() { " It can also upload to your board." } else { "" };
            let hint = format!(
                "It can read and change this project, and build and simulate it once you trust it.{uploads} You can \
                 undo each change. This ends when it disconnects or you open another project."
            );
            let buttons =
                [("Allow", 73., hint.as_str()), ("Don’t allow", 102., "It can ask again after it reconnects")];
            if let Some(button) = self.app_bar(ctx, connection, &client, [NEEDS, ""], &buttons, true) {
                self.decide_bridge(connection, button == 0);
            }
        } else if let Some(client) = self.bridge.runs.undecided() {
            let client = client.to_owned();
            let hint = format!(
                "Assistants can then build and simulate it by themselves. {} SiFlux asks again after changes from \
                 another program.",
                reach().0
            );
            let buttons = [("Trust", 73., hint.as_str()), ("Don’t trust", 102., "Nothing is built")];
            match self.app_bar(ctx, 0, &client, [WANTS, ""], &buttons, true) {
                Some(0) => self.trust_app_run(ctx),
                Some(_) => self.decline_app_run(),
                None => {}
            }
        } else if let Some((connection, client)) = self.bridge.runs.upload_asks() {
            let client = client.to_owned();
            self.ask_app_upload(ctx, connection, &client);
        }
    }

    fn ask_app_upload(&mut self, ctx: &Context, connection: u64, client: &str) {
        let about = format!(" wants to upload to {}.", self.board().name);
        let complete = self.proven_fully();
        let [allow, mut once] = self.upload_hints(client);
        let skip = ("Skip", 73., "Nothing is uploaded");
        // As in the chat, the user then decides about each upload. If they allowed all uploads of apps, one
        // click goes back to that.
        let all = self.app_uploads_allowed();
        let each = self.confirm_hardware || !complete || all;
        if all {
            once = once.replace(" this time only.", ". Later uploads of apps start without a question again.");
        }
        let note = match each {
            true if !complete => " Not every state of the circuit could be checked.",
            true if all && self.bridge.wary => " The last upload failed or was stopped.",
            true => "",
            false => " Allow lasts until you unplug it.",
        };
        let buttons: &[BarButton] = if each {
            &[("Upload", 73., &once), skip]
        } else {
            &[("Allow", 73., &allow), ("Once", 73., &once), skip]
        };
        // Another run can have taken the place of the program. Then it is built again after the click.
        let free = !self.monitor.busy()
            && !self.upload_busy()
            && !self.agent.uploads.busy()
            && (self.ready_to_upload() || self.agent.ready());
        match self.app_bar(ctx, connection, client, [&about, note], buttons, free) {
            Some(button) if button + 1 == buttons.len() => self.skip_app_upload(),
            Some(button) => self.allow_app_upload(ctx, !each && button == 0),
            None => {}
        }
    }

    fn show_app_upload(&mut self, ctx: &Context) {
        let client = self.bridge.runs.uploader().to_owned();
        let board = self.board().name;
        let about = match self.upload_activity() {
            Some(("Uploading", _, scope, _)) => format!(" uploads to {scope}"),
            Some(("Reading Serial", ..)) => format!(" reads what {board} prints."),
            _ => format!(" wants to upload to {board}. SiFlux checks the program first."),
        };
        let stop = [("Stop", 73., "Stop this upload")];
        if self.app_bar(ctx, 0, &client, [&about, ""], &stop, true).is_some() {
            self.stop_app_upload();
        }
    }

    /// Shows what an app wants, with buttons from the right. The one that was clicked is there in the same
    /// frame. If it is not `free`, only the last one works. The note goes away first when there is little room.
    fn app_bar(
        &self,
        ctx: &Context,
        connection: u64,
        client: &str,
        [about, note]: [&str; 2],
        buttons: &[BarButton],
        free: bool,
    ) -> Option<usize> {
        let labels: Vec<_> = buttons.iter().map(|(label, ..)| *label).collect();
        let shown = shown_for(ctx, &format!("{connection} {client} {}", labels.join(" ")));
        if shown < GUARD {
            ctx.request_repaint_after(GUARD - shown);
        }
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
                        if shown < GUARD {
                            ui.disable();
                        }
                        let (mut clicked, mut right) = (None, bar.right());
                        for (index, (label, width, hint)) in buttons.iter().enumerate() {
                            let main = index == 0;
                            let color = if main { INK } else { MUTED };
                            let works = free || index + 1 == buttons.len();
                            let button =
                                ui.add_enabled_ui(works, |ui| dialog_button(ui, label, *width, main, color));
                            let button = button.inner.on_hover_text(*hint);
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
    fn a_new_question_starts_over() {
        let ctx = Context::default();
        let shown = |key: &str| {
            let mut time = Duration::ZERO;
            let _ = ctx.run(RawInput::default(), |ctx| time = shown_for(ctx, key));
            time
        };
        shown("1 Claude");
        std::thread::sleep(Duration::from_millis(20));
        assert!(shown("1 Claude") >= Duration::from_millis(20));
        assert!(shown("2 Cursor") < Duration::from_millis(20));
        // The first one was hidden meanwhile.
        assert!(shown("1 Claude") < Duration::from_millis(20));
    }

    #[test]
    fn apps_get_the_icon_of_their_provider() {
        let provider = |name: &str| match app_icon(name) {
            ChatIcon::Provider(provider) => Some(provider),
            _ => None,
        };
        assert_eq!(provider("Claude Desktop"), Some(Provider::Anthropic));
        assert_eq!(provider("claude-code"), Some(Provider::ClaudeCode));
        assert_eq!(provider("codex-mcp-client"), Some(Provider::Codex));
        assert_eq!(provider("GitHub Copilot"), Some(Provider::Copilot));
        assert_eq!(provider("copilot-cli"), Some(Provider::Copilot));
        assert_eq!(provider("Cursor"), None);
        assert_eq!(provider("Not Claude"), None);
    }
}
