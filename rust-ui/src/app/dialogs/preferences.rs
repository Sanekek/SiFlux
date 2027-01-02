//! What the user can choose, one section at a time. Every choice counts at once.
use super::{Dialog, External, Shortcuts};
use crate::{
    App,
    app::{config, preferences::Choices},
    editor::{FONT_SIZES, TAB_WIDTHS},
    project::{
        folder,
        store::{self, Book},
    },
    theme::{self, AMBER, INK, MUTED, SIM, dialog_button, dialog_close, dialog_header, rgb},
};
use eframe::egui::*;

const WIDTH: f32 = 620.;
const SIDE: f32 = 132.;
const ROW: f32 = 53.;
/// Every section fits, so the window keeps its size.
const HEIGHT: f32 = 8. * ROW + 8.;
const SECTIONS: [&str; 5] = ["Editor", "Assistant", "Boards", "Updates", "Developer"];

#[derive(Default)]
pub struct Window {
    section: usize,
    error: String,
    sketchbook_pending: Option<folder::Request>,
    sketchbook_changed: Option<std::path::PathBuf>,
}

/// One choice with a short line below it. Returns where its control goes, and the part beside that.
fn row(ui: &mut Ui, title: &str, detail: &str, hint: &str) -> (Rect, Response) {
    let (place, response) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::CLICK);
    let inner = place.shrink2(vec2(14., 0.));
    // No line above the first one.
    if place.top() > ui.clip_rect().top() + 1. {
        ui.painter().hline(place.x_range(), place.top(), Stroke::new(1_f32, rgb(0x26272a)));
    }
    let at = |y| pos2(inner.left(), place.top() + y);
    theme::text(ui.painter(), at(18.), Align2::LEFT_CENTER, title, 13., INK);
    theme::text(ui.painter(), at(36.), Align2::LEFT_CENTER, detail, 11.5, MUTED);
    let response = if hint.is_empty() { response } else { response.on_hover_text(hint) };
    (inner, response)
}

/// A choice that is on or off. A click anywhere in the row changes it.
fn switch(ui: &mut Ui, title: &str, detail: &str, hint: &str, on: &mut bool) {
    let (place, row) = row(ui, title, detail, hint);
    let at = Rect::from_center_size(place.right_center() - vec2(14., 0.), vec2(30., 24.));
    if theme::switch(ui, at, title, *on).clicked() || row.clicked() {
        *on = !*on;
    }
}

fn number(ui: &mut Ui, title: &str, detail: &str, value: DragValue) {
    let (place, _) = row(ui, title, detail, "");
    let at = Align2::RIGHT_CENTER.anchor_size(place.right_center(), vec2(84., 24.));
    ui.scope(|ui| {
        ui.spacing_mut().button_padding.y = 0.;
        ui.spacing_mut().interact_size = at.size();
        let widgets = &mut ui.visuals_mut().widgets;
        for look in [&mut widgets.inactive, &mut widgets.hovered, &mut widgets.active] {
            (look.weak_bg_fill, look.bg_stroke) = (rgb(0x151618), theme::BUTTON_BORDER);
            look.expansion = 0.;
        }
        ui.put(at, value).on_hover_text("Drag it, or click it and type");
    });
}

fn button(ui: &mut Ui, title: &str, detail: &str, label: &str) -> bool {
    let (place, _) = row(ui, title, detail, "");
    let at = Align2::RIGHT_CENTER.anchor_size(place.right_center(), vec2(84., 30.));
    ui.scope_builder(UiBuilder::new().max_rect(at), |ui| {
        dialog_button(ui, label, at.width(), false, INK).clicked()
    })
    .inner
}

impl App {
    pub(super) fn preferences_dialog(&mut self, ui: &mut Ui, window: &mut Window) -> bool {
        ui.set_width(WIDTH);
        ui.spacing_mut().item_spacing = Vec2::ZERO;
        let header = dialog_header(ui, WIDTH, 39.);
        let title = header.left_center() + vec2(14., 0.);
        theme::text(ui.painter(), title, Align2::LEFT_CENTER, "Preferences", 13., INK);
        let closed = dialog_close(ui, header, "Close").clicked();
        let (area, _) = ui.allocate_exact_size(vec2(WIDTH, HEIGHT), Sense::hover());
        let (side, content) = area.split_left_right_at_x(area.left() + SIDE);
        sections(&mut ui.new_child(UiBuilder::new().max_rect(side)), &mut window.section);
        ui.painter().vline(side.right(), area.y_range(), theme::SEP);
        let mut choices = self.choices();
        let content = content.with_min_x(content.left() + 1.);
        let ui = &mut ui.new_child(UiBuilder::new().id_salt(window.section).max_rect(content));
        ui.set_clip_rect(content.intersect(ui.clip_rect()));
        let next = match window.section {
            0 => self.editor_choices(ui, &mut choices, window),
            1 => self.assistant_choices(ui, &mut choices),
            2 => {
                let hint = "Shows the port, the reset warning and the hashes of the program before every upload \
                    and serial connection. Also before uploads that you allowed an assistant.";
                let on = &mut choices.confirm_hardware;
                switch(ui, "Ask before upload and serial", "Shows the port and what will be written.", hint, on);
                None
            }
            3 => self.updates_choices(ui, &mut choices),
            _ => {
                switch(ui, "Dev menu", "Sample windows and Restart app.", "", &mut choices.dev);
                None
            }
        };
        if !window.error.is_empty() {
            let at = content.left_bottom() + vec2(14., -10.);
            let text =
                ui.painter().layout(window.error.clone(), FontId::monospace(12.), AMBER, content.width() - 28.);
            ui.painter().galley(at - vec2(0., text.size().y), text, AMBER);
        }
        let old_choices = self.choices();
        if choices != old_choices {
            let saved = self.save_choices(choices);
            window.error = saved.err().map(|e| format!("Could not save this. {e}")).unwrap_or_default();
            if window.error.is_empty() && choices.update_channel != old_choices.update_channel {
                self.updater.reset_for_channel_change(ui.ctx(), true);
            }
        }
        if let Some(open) = next {
            self.dialog = Some(open(Dialog::Preferences(std::mem::take(window))));
            return false;
        }
        let open = !closed && !ui.input(|i| i.key_pressed(Key::Escape));
        if !open {
            self.leave_preferences();
        }
        open
    }

    /// Some rows open another window, which comes back here.
    fn editor_choices(
        &mut self,
        ui: &mut Ui,
        choices: &mut Choices,
        window: &mut Window,
    ) -> Option<fn(Dialog) -> Dialog> {
        if let Some(request) = &window.sketchbook_pending {
            match request.result.try_recv() {
                Ok(Ok(Some(path))) => {
                    window.sketchbook_pending = None;
                    match Book::existing(&path).and_then(|book| book.location()).and_then(|resolved| {
                        config::save_sketchbook(&resolved)?;
                        Ok(resolved)
                    }) {
                        Ok(resolved) => {
                            window.error.clear();
                            window.sketchbook_changed = Some(resolved);
                        }
                        Err(e) => window.error = format!("Could not use that folder. {e}"),
                    }
                }
                Ok(Ok(None)) => window.sketchbook_pending = None,
                Ok(Err(msg)) => {
                    window.sketchbook_pending = None;
                    window.error = msg.into();
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
                Err(_) => {
                    window.sketchbook_pending = None;
                    window.error = "Folder chooser stopped unexpectedly.".into();
                }
            }
        }
        let (size, tab) = (&mut self.editor.font_size, &mut self.editor.tab_width);
        let size = DragValue::new(size).range(FONT_SIZES).speed(0.1).fixed_decimals(0);
        let wheel = if cfg!(target_os = "macos") { "Cmd" } else { "Ctrl" };
        number(ui, "Code text size", &format!("Also {wheel}+wheel in the code."), size);
        let tab = DragValue::new(tab).range(TAB_WIDTHS).speed(0.05);
        number(ui, "Tab width", "Files that use tabs keep them.", tab);
        let helper = match self.language.tools {
            Some(_) => "Also completes names.",
            None => "Needs the code helper. Add it in Tools → Compiler setup.",
        };
        switch(ui, "Find errors while typing", helper, "", &mut choices.helper);
        if button(ui, "Keyboard shortcuts", "See and change the keys.", "Change…") {
            self.read_shortcuts(ui.ctx());
            return Some(|back| Dialog::Shortcuts(Shortcuts::over(back)));
        }
        let env_override = std::env::var_os("SIFLUX_HOME").is_some_and(|v| !v.is_empty());
        let current = window
            .sketchbook_changed
            .clone()
            .or_else(|| self.book.location().ok())
            .map(|p| shorten_home(&p))
            .unwrap_or_default();
        if env_override {
            let detail = format!("{current} (set by SIFLUX_HOME)");
            row(ui, "Sketchbook folder", &detail, "Unset SIFLUX_HOME to change the default sketchbook here.");
        } else if window.sketchbook_changed.is_some() {
            let detail = format!("{current} · Restart to switch");
            if button(ui, "Sketchbook folder", &detail, "Restart") {
                self.restart();
            }
        } else if button(ui, "Sketchbook folder", &current, "Change…") && window.sketchbook_pending.is_none() {
            match folder::choose(ui.ctx().clone(), "Choose default sketchbook folder") {
                Ok(request) => window.sketchbook_pending = Some(request),
                Err(e) => window.error = format!("Cannot start folder chooser. {e}"),
            }
        }
        None
    }

    fn assistant_choices(&mut self, ui: &mut Ui, choices: &mut Choices) -> Option<fn(Dialog) -> Dialog> {
        let hint = "Off stops requests and usage checks, clears the open chat and unsent messages, and hides \
            everything about AI. Saved chats and project files stay.";
        switch(ui, "AI features", "Off hides the assistant and ends the open chat.", hint, &mut choices.ai);
        ui.add_enabled_ui(!self.ai_disabled, |ui| {
            let kept = format!("The last {} of each project, on this computer.", store::chats::LIMIT);
            let hint = "As plain text in your SiFlux folder, never inside the project. Pinned chats stay longer. \
                Turning this off leaves saved chats in place.";
            switch(ui, "Save chats", &kept, hint, &mut choices.save_chats);
            let hint = "Off removes the collapsible Thinking section once a reply finishes. Live thinking \
                still appears while the assistant is working.";
            switch(
                ui,
                "Keep thinking after replies",
                "Off cleans up thinking once the reply finishes.",
                hint,
                &mut choices.keep_thinking,
            );
            let hint = "Sends stars instead and puts the real values back into replies. Without it, assistants \
                and external apps get them as they are.";
            let hides = &mut choices.hides_secrets;
            switch(ui, "Hide passwords and keys", "Assistants get stars instead.", hint, hides);
            let hint = "Up to 2 more so the assistant can calculate before it answers, and 1 more to correct a \
                mistake in its wiring, at your plan or API costs. Calculated values of the open circuit are sent \
                either way.";
            let calculates = &mut choices.calculates;
            switch(ui, "Calculate before answering", "Up to 3 more requests for a circuit.", hint, calculates);
            let hint = "It gets the result of each try, fixes what is wrong and stops when it gets the same \
                result 3 times. Each result is one more request at your plan or API costs.";
            switch(
                ui,
                "Build and simulate by itself",
                "Only in projects that you trust.",
                hint,
                &mut choices.auto,
            );
            ui.add_enabled_ui(choices.auto, |ui| {
                let auto = &mut self.agent.auto;
                // Below the lowest number there is no limit.
                let mut limit = auto.limit.unwrap_or_default();
                let value = DragValue::new(&mut limit)
                    .range(0..=crate::assistant::runs::MOST_TRIES)
                    .speed(0.05)
                    .custom_formatter(|n, _| if n < 1. { "No limit".into() } else { format!("{n:.0}") })
                    .custom_parser(|text| match text.trim() {
                        "No limit" => Some(0.),
                        text => text.parse().ok(),
                    });
                number(ui, "Stop after", "Tries for each message. 0 is no limit.", value);
                auto.limit = (limit > 0).then_some(limit);
            });
            let (status, _) = self.external_apps_status();
            let detail = format!("Claude Desktop, Cursor and others · {status}");
            button(ui, "External apps", &detail, "Set up…")
                .then_some((|back| Dialog::ExternalApps(External::over(back))) as fn(Dialog) -> Dialog)
        })
        .inner
    }

    fn updates_choices(&mut self, ui: &mut Ui, choices: &mut Choices) -> Option<fn(Dialog) -> Dialog> {
        let hint =
            "Checks GitHub Releases in the background shortly after startup. Never installs without your click.";
        switch(
            ui,
            "Check for updates automatically",
            "Shows a link in the bottom bar when a new build is ready.",
            hint,
            &mut choices.auto_check_updates,
        );
        let channel_detail = if choices.update_channel == crate::update::Channel::Dev {
            "Dev builds are pre-releases and may be unstable."
        } else {
            "Stable tracks tagged releases. Dev includes pre-releases."
        };
        let channel_enabled = !self.updater.busy() && !self.updater.ready_to_restart();
        let (place, _) =
            row(ui, "Release channel", channel_detail, "You can switch between Stable and Dev at any time.");
        let at = Align2::RIGHT_CENTER.anchor_size(place.right_center(), vec2(118., 22.));
        ui.scope_builder(UiBuilder::new().max_rect(at), |ui| {
            if let Some(ch) = super::update::channel_toggle(ui, choices.update_channel, channel_enabled) {
                choices.update_channel = ch;
            }
        });
        let detail =
            format!("Current build: {} ({})", self.updater.build.version, self.updater.build.channel.label());
        let label = if self.updater.ready_to_restart() { "Restart…" } else { "Check now" };
        if button(ui, "Updates", &detail, label) {
            self.leave_preferences();
            self.updater.ensure_install_kind();
            if !self.updater.ready_to_restart() {
                self.updater.start_check(ui.ctx(), true);
            }
            return Some(|_| Dialog::Update);
        }
        None
    }
}

fn shorten_home(path: &std::path::Path) -> String {
    if let Some(home) = std::env::home_dir().filter(|h| h.components().count() > 1)
        && let Ok(rest) = path.strip_prefix(&home)
    {
        return std::path::Path::new("~").join(rest).display().to_string();
    }
    path.display().to_string()
}

fn sections(ui: &mut Ui, section: &mut usize) {
    ui.painter().rect_filled(ui.max_rect(), CornerRadius { sw: 3, ..Default::default() }, rgb(0x17181a));
    ui.add_space(8.);
    for (at, name) in SECTIONS.into_iter().enumerate() {
        let (place, response) = ui.allocate_exact_size(vec2(SIDE, 30.), Sense::click());
        let on = at == *section;
        response.widget_info(|| WidgetInfo::selected(WidgetType::SelectableLabel, true, on, name));
        let lit = response.hovered() || response.has_focus();
        let (fill, ink) = match (on, lit) {
            (true, _) => (rgb(0x26324f), SIM),
            (_, true) => (rgb(0x28292d), INK),
            _ => (Color32::TRANSPARENT, MUTED),
        };
        ui.painter().rect_filled(place, 0., fill);
        theme::text(ui.painter(), place.left_center() + vec2(14., 0.), Align2::LEFT_CENTER, name, 13., ink);
        if response.clicked() {
            *section = at;
        }
    }
}
