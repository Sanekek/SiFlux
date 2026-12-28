//! Saved chats: when they are written, and the list to reopen, pin or delete them.
use crate::{
    App, Result,
    assistant::provider::Provider,
    project::Project,
    project::store::{
        Book,
        chats::{Header, List, Message, UNSAVED},
    },
    theme::{
        ChatBtnStyle, ChatIcon, INK, chat_button, chat_heading, chat_menu_row, chat_popup_frame, chat_row,
        edge_rows, rgb,
    },
};
use eframe::egui::*;
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Clone, Copy, PartialEq)]
enum Confirm {
    One(u64),
    All,
}

enum Action {
    Open(u64),
    Pin(u64, bool),
    Delete(u64),
    DeleteAll,
}

pub struct Pane {
    /// Where this project's chats are kept. The project's own folder is never used.
    folder: String,
    /// When this project was opened, in milliseconds since the Unix epoch.
    opened: u64,
    list: List,
    confirm: Option<Confirm>,
    error: String,
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis() as u64
}

/// How long ago a chat was used, in the largest whole unit.
fn ago(used: u64, now: u64) -> String {
    let minutes = now.saturating_sub(used) / 60_000;
    let (count, unit) = match minutes {
        0 => return "just now".into(),
        1..60 => return format!("{minutes} min ago"),
        60..1440 => return format!("{} h ago", minutes / 60),
        1440..10_080 => (minutes / 1440, "day"),
        10_080..525_600 => (minutes / 10_080, "week"),
        _ => (minutes / 525_600, "year"),
    };
    format!("{count} {unit}{} ago", if count == 1 { "" } else { "s" })
}

impl Default for Pane {
    fn default() -> Self {
        Self { folder: UNSAVED.into(), opened: now(), list: List::default(), confirm: None, error: String::new() }
    }
}

impl Pane {
    pub fn folder(&self) -> &str {
        &self.folder
    }
    pub fn project_opened(&mut self, project: &Project, saved: bool) {
        *self = Self::default();
        if saved {
            self.folder.clone_from(&project.name);
        }
    }
    /// A recovered draft continues with the chats it had before the restart.
    pub fn draft_recovered(&mut self, book: &Book, project: &Project) -> Result<()> {
        let saved = book.names()?.contains(&project.name);
        self.project_opened(project, saved);
        if !saved && let Some(last) = book.chats(UNSAVED)?.entries.iter().max_by_key(|e| e.header.used) {
            self.opened = last.header.opened;
        }
        Ok(())
    }
}

impl App {
    /// Keeps the open chat on disk. A failure is reported and never blocks the chat.
    pub fn save_chat(&mut self) {
        let Some((_, first)) = self.agent.messages.first().filter(|_| self.save_chats) else { return };
        let (id, header) = match &self.agent.chat {
            Some(chat) => (Some(chat.id), chat.header.clone()),
            None => {
                let title = if first.trim().is_empty() {
                    self.agent
                        .attachments
                        .get(&0)
                        .and_then(|v| v.first())
                        .map(|a| a.display_name())
                        .unwrap_or("Image")
                } else {
                    first.as_str()
                };
                (None, Header::new(title))
            }
        };
        self.write_chat(id, header);
    }
    fn write_chat(&mut self, id: Option<u64>, mut header: Header) {
        let agent = &mut self.agent;
        header.provider = agent.provider.id().into();
        header.chat_only = agent.chat_only;
        header.used = now();
        header.opened = self.chats.opened;
        header.messages = agent.messages.len();
        let messages: Vec<_> = agent
            .messages
            .iter()
            .enumerate()
            .map(|(index, (role, text))| {
                let thought = agent.thoughts.get(&index);
                Message {
                    role: role.clone(),
                    text: text.clone(),
                    commands: agent.commands.get(&index).cloned().unwrap_or_default(),
                    edited: agent.edits.contains_key(&index),
                    edit: agent.edits.get(&index).cloned().flatten(),
                    build: agent.builds.get(&index).cloned(),
                    chat_only: (role == "You").then(|| agent.chat_questions.contains(&index)),
                    thinking: thought.map(|t| t.text.clone()),
                    thinking_secs: thought.and_then(|t| t.seconds),
                    images: agent.attachments.get(&index).cloned().unwrap_or_default(),
                }
            })
            .collect();
        let folder = &self.chats.folder;
        for msg in &messages {
            for att in &msg.images {
                if let Some(bytes) = agent.images.memory.get(&att.hash) {
                    let _ = self.book.save_chat_image(folder, att, bytes);
                }
            }
        }
        let keep = agent.keep_image_hashes();
        let result = self.book.save_chat(folder, id, &header, &messages).and_then(|saved| {
            agent.chat = Some(crate::project::store::chats::Entry { id: saved, header });
            // Only a new chat can go over the limit.
            if id.is_none() { self.book.prune_chats(folder, Some(saved), &keep) } else { Ok(()) }
        });
        if let Err(e) = result {
            self.notice = format!("Chat not saved. {e}");
        }
    }
    /// After a save: an unsaved project takes its chats along. A copy starts with the open chat only.
    pub fn move_chats(&mut self) {
        if self.chats.folder == self.project.name {
            return;
        }
        let old = std::mem::replace(&mut self.chats.folder, self.project.name.clone());
        let current = self.agent.chat.as_ref().map(|c| c.id);
        let keep = self.agent.keep_image_hashes();
        self.agent.images.folder_changed();
        if old == UNSAVED {
            match self.book.adopt_chats(&self.chats.folder, self.chats.opened, current, &keep) {
                Ok(Some(id)) => {
                    if let Some(chat) = &mut self.agent.chat {
                        chat.id = id;
                    }
                    return;
                }
                Ok(None) => {}
                Err(e) => self.notice = format!("Saved. Some chats stayed with unsaved projects. {e}"),
            }
        }
        if self.save_chats {
            let all_att: Vec<_> = self.agent.attachments.values().flatten().cloned().collect();
            let _ = self.book.copy_chat_images(&old, &self.chats.folder, &all_att);
            if let Some(chat) = self.agent.chat.take() {
                self.write_chat(None, chat.header);
            }
        }
    }
    pub fn open_chat(&mut self, id: u64) -> Result<()> {
        if self.ai_disabled {
            return Err("AI features are disabled".into());
        }
        if !self.agent.ready() {
            return Err("Finish the current request first.".into());
        }
        let (header, messages) = self.book.chat(&self.chats.folder, id)?;
        self.panes.close_changes();
        self.panes.close_thoughts();
        let agent = &mut self.agent;
        // Approvals and pending wiring never come back with a chat.
        agent.reset();
        // Continue in the mode that was used last.
        agent.chat_only = header.chat_only;
        for (index, message) in messages.into_iter().enumerate() {
            if !message.commands.is_empty() {
                agent.commands.insert(index, message.commands);
            }
            if message.edited {
                agent.edits.insert(index, message.edit);
            }
            if let Some(build) = message.build {
                agent.builds.insert(index, build);
            }
            if message.role == "You" && message.chat_only.unwrap_or(header.chat_only) {
                agent.chat_questions.insert(index);
            }
            if let Some(thinking) = message.thinking.filter(|t| !t.trim().is_empty()) {
                agent.thoughts.insert(index, super::Thought { text: thinking, seconds: message.thinking_secs });
            }
            if !message.images.is_empty() {
                agent.attachments.insert(index, message.images);
            }
            agent.messages.push((message.role, message.text));
        }
        if agent.messages.last().is_some_and(|(role, _)| super::asks(role)) {
            agent.status = "No reply was saved".into();
        } else if header.provider != agent.provider.id() {
            let started = Provider::from_id(&header.provider).map_or("another assistant", Provider::label);
            agent.status =
                format!("Started with {started}. If you continue, {} receives this chat.", agent.provider.label());
        }
        agent.chat = Some(crate::project::store::chats::Entry { id, header });
        Ok(())
    }
    fn refresh_chats(&mut self) -> Result<()> {
        self.chats.list = self.book.chats(&self.chats.folder)?;
        Ok(())
    }
    fn chat_action(&mut self, action: Action) -> Result<()> {
        let folder = self.chats.folder.clone();
        let current = self.agent.chat.as_ref().map(|c| c.id);
        if self.agent.uploads.busy() && matches!(action, Action::Delete(_) | Action::DeleteAll) {
            return Err("Wait until the upload ends, or stop it.".into());
        }
        match action {
            Action::Open(id) => return self.open_chat(id),
            Action::Pin(id, pinned) => {
                self.book.pin_chat(&folder, id, pinned)?;
                if let Some(chat) = self.agent.chat.as_mut().filter(|c| c.id == id) {
                    chat.header.pinned = pinned;
                }
                if !pinned {
                    let keep = self.agent.keep_image_hashes();
                    self.book.prune_chats(&folder, current, &keep)?;
                }
            }
            Action::Delete(id) => {
                self.book.delete_chat(&folder, id)?;
                if current == Some(id) {
                    self.agent.reset();
                }
                let keep = self.agent.keep_image_hashes();
                let _ = self.book.gc_chat_images(&folder, &keep);
            }
            Action::DeleteAll => {
                for entry in &self.chats.list.entries {
                    self.book.delete_chat(&folder, entry.id)?;
                }
                self.agent.reset();
                let keep = self.agent.keep_image_hashes();
                let _ = self.book.gc_chat_images(&folder, &keep);
            }
        }
        self.refresh_chats()
    }
    pub fn chat_history(&mut self, ui: &mut Ui) {
        let button = chat_button(
            ui,
            "",
            ChatBtnStyle::Quiet,
            self.agent.ready(),
            28.,
            Some(ChatIcon::History),
            false,
            None,
        )
        .on_hover_text("Chat history");
        if button.clicked() {
            self.chats.confirm = None;
            self.chats.error = self.refresh_chats().err().map(|e| e.to_string()).unwrap_or_default();
        }
        let mut action = None;
        Popup::menu(&button)
            .frame(chat_popup_frame(ui.style()))
            .width(330.)
            .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
            .show(|ui| {
                action = edge_rows(ui, |ui| self.chat_list(ui));
                if matches!(action, Some(Action::Open(_))) {
                    ui.close();
                }
            });
        let Some(action) = action else { return };
        self.chats.confirm = None;
        let opening = matches!(action, Action::Open(_));
        let error = self.chat_action(action).err().map(|e| e.to_string()).unwrap_or_default();
        if opening && !error.is_empty() {
            self.notice = format!("Could not open the chat. {error}");
        }
        self.chats.error = error;
    }
    fn chat_list(&mut self, ui: &mut Ui) -> Option<Action> {
        let small = |text: String, color| Label::new(RichText::new(text).size(12.).color(color)).wrap();
        let mut action = None;
        let Pane { folder, list, confirm, error, .. } = &mut self.chats;
        let title =
            if folder == UNSAVED { "Chats from unsaved projects".into() } else { format!("Chats in {folder}") };
        chat_heading(ui, &title);
        // Longer notes, with the space that the rows do not need.
        let note = |ui: &mut Ui, text: String, color| {
            let space = Margin { left: 9, right: 9, top: 0, bottom: 8 };
            Frame::NONE.inner_margin(space).show(ui, |ui| ui.add(small(text, color)));
        };
        if !self.save_chats {
            note(ui, "Saving chats is off in Preferences.".into(), rgb(0xe3b566));
        }
        if !error.is_empty() {
            note(ui, error.clone(), rgb(0xf0b4b6));
        }
        if list.unreadable > 0 {
            let plural = if list.unreadable == 1 { "chat file" } else { "chat files" };
            note(ui, format!("{} {plural} could not be read.", list.unreadable), rgb(0xf0b4b6));
        }
        if list.entries.is_empty() {
            if self.save_chats {
                note(ui, "No chats yet. They are saved here as you go.".into(), INK);
            }
            return None;
        }
        let current = self.agent.chat.as_ref().map(|c| c.id);
        let now = now();
        ScrollArea::vertical().max_height(380.).show(ui, |ui| {
            let mut group = None;
            for entry in &list.entries {
                let header = &entry.header;
                if group != Some(header.pinned) {
                    group = Some(header.pinned);
                    // A list without pins needs no headings.
                    if list.entries[0].header.pinned {
                        chat_heading(ui, if header.pinned { "PINNED" } else { "RECENT" });
                    }
                }
                if *confirm == Some(Confirm::One(entry.id)) {
                    match ask(ui, "Delete this chat?", "Delete", 44.) {
                        Some(true) => action = Some(Action::Delete(entry.id)),
                        Some(false) => *confirm = None,
                        None => {}
                    }
                    continue;
                }
                let count = match header.messages {
                    1 => "1 message".into(),
                    n => format!("{n} messages"),
                };
                let detail = format!("{} · {count}", ago(header.used, now));
                let provider = Provider::from_id(&header.provider);
                let row = chat_row(ui, &header.title, &detail, provider, current == Some(entry.id), header.pinned);
                if row.pin {
                    action = Some(Action::Pin(entry.id, !header.pinned));
                } else if row.delete {
                    *confirm = Some(Confirm::One(entry.id));
                } else if row.open {
                    action = Some(Action::Open(entry.id));
                }
            }
        });
        crate::shell::separator(ui);
        if *confirm == Some(Confirm::All) {
            let pinned = list.entries.iter().filter(|e| e.header.pinned).count();
            let extra = if pinned > 0 { format!(", including {pinned} pinned") } else { String::new() };
            let count = list.entries.len();
            let plural = if count == 1 { "chat" } else { "chats" };
            note(ui, format!("Delete all {count} {plural}{extra}?"), INK);
            match ask(ui, "", "Delete all", 26.) {
                Some(true) => action = Some(Action::DeleteAll),
                Some(false) => *confirm = None,
                None => {}
            }
        } else if chat_menu_row(ui, "Delete all…", None, None, false, true, false).clicked() {
            *confirm = Some(Confirm::All);
        }
        action
    }
}

/// An inline question with its answer buttons, in place of the control that asked.
fn ask(ui: &mut Ui, question: &str, yes: &str, height: f32) -> Option<bool> {
    let mut answer = None;
    ui.allocate_ui_with_layout(vec2(ui.available_width(), height), Layout::left_to_right(Align::Center), |ui| {
        ui.set_min_height(height);
        ui.add_space(8.);
        ui.label(RichText::new(question).size(12.5).color(INK));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.add_space(8.);
            if chat_button(ui, "Cancel", ChatBtnStyle::Quiet, true, 26., None, false, None).clicked() {
                answer = Some(false);
            }
            if chat_button(ui, yes, ChatBtnStyle::Default, true, 26., None, false, None).clicked() {
                answer = Some(true);
            }
        });
    });
    answer
}

#[cfg(test)]
mod tests {}
