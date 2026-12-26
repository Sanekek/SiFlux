//! Windows that ask for a name: for a new, renamed or pasted file, and for a project to save.
use super::{Then, icon::Icon};
use crate::{
    App,
    theme::{self, INK, MUTED, dialog_button, dialog_footer, dialog_header, rgb, text},
};
use eframe::egui::{
    text::{CCursor, CCursorRange},
    text_edit::TextEditState,
    *,
};
use std::ops::Range;

/// What the user types there.
pub struct Name {
    pub text: String,
    /// Characters to select when the window opens.
    select: Option<Range<usize>>,
    error: String,
}

impl Name {
    fn new(text: String, select: Range<usize>) -> Self {
        Self { text, select: Some(select), error: String::new() }
    }
    /// With the caret at the end.
    pub(super) fn at_end(text: String) -> Self {
        let end = text.chars().count();
        Self::new(text, end..end)
    }
    /// Typing replaces all of it.
    pub(super) fn all(text: String) -> Self {
        let end = text.chars().count();
        Self::new(text, 0..end)
    }
    /// Typing replaces the name, not its folder and ending.
    pub(super) fn stem(text: String) -> Self {
        let start = text.rfind('/').map_or(0, |slash| slash + 1);
        let end = text[start..].rfind('.').map_or(text.len(), |dot| start + dot);
        let [start, end] = [start, end].map(|at| text[..at].chars().count());
        Self::new(text, start..end)
    }
}

/// What such a window says. `below` is about the name, unless there is an error.
struct Window<'a> {
    icon: Icon,
    title: &'a str,
    hint: &'a str,
    action: &'a str,
    below: Option<fn(&str) -> String>,
}

impl Window<'_> {
    /// Tries to use the name once the user says so. Returns whether the window stays.
    fn show(&self, ui: &mut Ui, name: &mut Name, apply: impl FnOnce(&str) -> crate::Result<()>) -> bool {
        ui.set_width(408.);
        ui.spacing_mut().item_spacing = vec2(8., 0.);
        let header = dialog_header(ui, ui.available_width(), 39.);
        self.icon.paint(ui.painter(), header.left_center() + vec2(14., -9.));
        text(ui.painter(), header.left_center() + vec2(40., 0.), Align2::LEFT_CENTER, self.title, 13., INK);
        Frame::NONE.inner_margin(14).show(ui, |ui| self.body(ui, name, apply)).inner
    }

    fn body(&self, ui: &mut Ui, name: &mut Name, apply: impl FnOnce(&str) -> crate::Result<()>) -> bool {
        ui.set_width(380.);
        let id = Id::new("name-field");
        let opened = name.select.take();
        if let Some(select) = &opened {
            let mut state = TextEditState::default();
            let [start, end] = [select.start, select.end].map(CCursor::new);
            state.cursor.set_char_range(Some(CCursorRange::two(start, end)));
            state.store(ui.ctx(), id);
        }
        let background = ui.painter().add(Shape::Noop);
        let field = ui.add(
            TextEdit::singleline(&mut name.text)
                .id(id)
                .frame(false)
                .hint_text(self.hint)
                .desired_width(f32::INFINITY)
                .margin(Margin::symmetric(10, 10))
                .char_limit(256),
        );
        theme::field_hover(ui.painter(), field.rect, &field);
        if opened.is_some() {
            field.request_focus();
        }
        if field.changed() {
            name.error.clear();
        }
        let border = if !name.error.is_empty() {
            rgb(0xcf7976)
        } else if field.has_focus() {
            rgb(0x86898f)
        } else {
            rgb(0x67696e)
        };
        let stroke = Stroke::new(1_f32, border);
        ui.painter()
            .set(background, epaint::RectShape::new(field.rect, 2., theme::FIELD, stroke, StrokeKind::Inside));
        let small = |text: &str, color| Label::new(RichText::new(text).size(12.).color(color));
        if !name.error.is_empty() {
            ui.add_space(7.);
            ui.add(small(&name.error, rgb(0xff9794)).wrap());
        } else if let Some(below) = self.below {
            ui.add_space(7.);
            ui.add(small(&below(&name.text), rgb(0x8b9098)).truncate());
        }
        ui.add_space(12.);
        let (submit, cancel) = dialog_footer(ui, |ui| {
            let width = if self.action.len() > 8 { 125. } else { 73. };
            let submit = dialog_button(ui, self.action, width, true, INK).clicked();
            (submit, dialog_button(ui, "Cancel", 73., false, MUTED).clicked())
        });
        if cancel || ui.input(|i| i.key_pressed(Key::Escape)) {
            return false;
        }
        if !(submit || field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter))) {
            return true;
        }
        let result = if name.text.is_empty() { Err("Enter a name.".into()) } else { apply(&name.text) };
        let Err(e) = result else { return false };
        name.error = e.to_string();
        field.request_focus();
        true
    }
}

impl App {
    /// Without an original it is a new file.
    pub(super) fn file_name_dialog(&mut self, ui: &mut Ui, original: Option<&str>, name: &mut Name) -> bool {
        let (icon, title, action) = match original {
            Some(_) => (Icon::RenameFile, "Rename file", "Rename"),
            None => (Icon::NewFile, "New file", "Create"),
        };
        Window { icon, title, hint: "File name", action, below: None }.show(ui, name, |name| {
            self.project = self.project.with_file_name(original, name)?;
            let Some(old) = original else {
                self.show_new_file(name);
                return Ok(());
            };
            self.panes.clear_selection();
            self.edited_here();
            self.clear_cut(old);
            self.editor.rename(old, name);
            for tab in self.panes.tabs.iter_mut().chain([&mut self.active]).filter(|tab| *tab == old) {
                *tab = name.into();
            }
            Ok(())
        })
    }

    pub(super) fn paste_dialog(&mut self, ui: &mut Ui, name: &mut Name, text: &str) -> bool {
        let window =
            Window { icon: Icon::Copy, title: "Paste file", hint: "File name", action: "Paste", below: None };
        window.show(ui, name, |name| {
            self.project = self.project.with_copy(name, text)?;
            self.show_new_file(name);
            Ok(())
        })
    }

    fn show_new_file(&mut self, name: &str) {
        self.panes.clear_selection();
        self.edited_here();
        self.active = name.into();
        self.wiring = false;
    }

    /// Saves under a new name and goes on.
    pub(super) fn save_dialog(&mut self, ui: &mut Ui, name: &mut Name, after: &Then) -> bool {
        let below = |name: &str| match name.trim_end_matches(".ino") {
            "" => "Sketchbook".into(),
            name => format!("Sketchbook / {name} / {name}.ino"),
        };
        let window = Window {
            icon: Icon::Save,
            title: "Save sketch",
            hint: "Sketch name",
            action: after.save_label(),
            below: Some(below),
        };
        let ctx = ui.ctx().clone();
        window.show(ui, name, |name| {
            self.save(Some(name))?;
            self.after_save(&ctx, after.clone());
            Ok(())
        })
    }
}
