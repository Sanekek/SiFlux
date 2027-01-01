//! Unsaved changes: before quitting, and before another project opens.
use super::{
    Dialog,
    icon::Icon,
    question::{Answer, failure, note, question, save_buttons},
};
use crate::{
    App, Project,
    theme::{INK, MUTED, dialog_button, dialog_footer},
};
use eframe::egui::*;

/// Another project to open.
#[derive(Clone)]
pub struct Switch {
    pub project: Project,
    pub saved: bool,
    /// External sketchbook folder when opening a sketch outside the default sketchbook.
    pub folder: Option<std::path::PathBuf>,
    /// See [`App::own`].
    pub own: bool,
    /// A new sketch or circuit, which also clears the chats of unsaved projects.
    pub blank: bool,
}

impl Switch {
    /// Ends a sentence like “Save changes before …?”
    fn doing(&self) -> String {
        match &self.project {
            project if self.blank => {
                format!("starting a new {}", if project.graph.is_some() { "circuit" } else { "sketch" })
            }
            project if self.saved || project.name != "Untitled" => format!("opening {}", project.name),
            _ => "opening the example".into(),
        }
    }
}

/// What a saved project makes room for.
#[derive(Clone)]
pub enum Then {
    Stay,
    Quit,
    Switch(Box<Switch>),
}

impl Then {
    /// The button that saves.
    pub(super) fn save_label(&self) -> &'static str {
        match self {
            Self::Stay => "Save",
            Self::Quit => "Save and quit",
            Self::Switch(to) if to.blank => "Save and start",
            Self::Switch(_) => "Save and open",
        }
    }
}

impl App {
    /// Goes on with what waited until the project was saved.
    pub(super) fn after_save(&mut self, ctx: &Context, after: Then) {
        match after {
            Then::Stay => {}
            Then::Quit => {
                self.closing = true;
                ctx.send_viewport_cmd(ViewportCommand::Close);
            }
            // The same project was read before its changes were saved, and it is open already.
            Then::Switch(to)
                if to.saved && to.project.name == self.project.name && self.same_folder(to.folder.as_deref()) => {}
            Then::Switch(to) => self.switch(*to),
        }
    }

    /// Saves and goes on. A project without a name gets one first. Returns what went wrong.
    fn save_then(&mut self, ctx: &Context, after: Then) -> Option<String> {
        if !self.finish_fields() {
            self.notice = "Fix the invalid value before saving".into();
            return Some(self.notice.clone());
        }
        if !self.saved {
            self.dialog = Some(Dialog::save(&self.project, after));
            return None;
        }
        if !self.look_at_disk(Some(after.clone())) {
            // Either the user chooses a version first, or the folder cannot be read.
            return self.dialog.is_none().then(|| self.notice.clone());
        }
        if let Err(e) = self.save(None) {
            self.notice = e.to_string();
            return Some(self.notice.clone());
        }
        self.after_save(ctx, after);
        None
    }

    pub(super) fn switch_dialog(&mut self, ui: &mut Ui, to: &Switch, error: &mut Option<String>) -> bool {
        ui.set_width(430.);
        question(ui, Icon::Save, &format!("Save changes before {}?", to.doing()), |ui| {
            note(ui, format!("{} has unsaved changes.", self.project.main()));
            if to.blank && !self.ai_disabled {
                note(ui, "This also deletes chats of unsaved projects, except pinned ones.");
            }
            failure(ui, error.as_deref());
        });
        let after = Then::Switch(Box::new(to.clone()));
        match save_buttons(ui, after.save_label(), "The changes are lost") {
            None => return true,
            Some(Answer::Cancel) => {}
            Some(Answer::Skip) => self.switch(to.clone()),
            Some(Answer::Save) => {
                *error = self.save_then(ui.ctx(), after);
                return error.is_some();
            }
        }
        false
    }

    pub(super) fn close_dialog(&mut self, ui: &mut Ui, ctx: &Context, error: &mut Option<String>) -> bool {
        let dirty = self.dirty();
        let busy = self.monitor.busy() || self.agent.busy() || self.upload_busy();
        let offer_save = dirty || !self.saved;
        ui.set_width(if offer_save || busy || error.is_some() { 402. } else { 260. });
        let (icon, title) =
            if offer_save { (Icon::Save, "Save changes before quitting?") } else { (Icon::Quit, "Quit SiFlux?") };
        question(ui, icon, title, |ui| {
            if offer_save {
                let status = if dirty { "has unsaved changes." } else { "hasn't been saved yet." };
                note(ui, format!("{} {status}", self.project.main()));
            }
            if busy {
                ui.colored_label(Color32::LIGHT_RED, "Active operations will be cancelled.");
            }
            failure(ui, error.as_deref());
        });
        let answer = if offer_save {
            let skipped = if dirty { "Quit and keep a recovery draft" } else { "Quit without saving" };
            save_buttons(ui, "Save and quit", skipped)
        } else {
            ui.add_space(11.);
            let escape = ctx.input(|i| i.key_pressed(Key::Escape));
            dialog_footer(ui, |ui| {
                let quit = dialog_button(ui, "Quit", 73., true, INK).clicked();
                let cancel = dialog_button(ui, "Cancel", 73., false, MUTED)
                    .on_hover_text("Return to SiFlux (Esc)")
                    .clicked();
                (cancel || escape).then_some(Answer::Cancel).or(quit.then_some(Answer::Skip))
            })
        };
        match answer {
            None => return true,
            Some(Answer::Cancel) => {}
            Some(Answer::Save) => {
                *error = self.save_then(ctx, Then::Quit);
                return error.is_some();
            }
            Some(Answer::Skip) => {
                if let Err(e) = self.book.recoverable(dirty.then_some(&self.project)) {
                    self.notice = e.to_string();
                    *error = Some(self.notice.clone());
                    return true;
                }
                self.after_save(ctx, Then::Quit);
            }
        }
        false
    }
}
