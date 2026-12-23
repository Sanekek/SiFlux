//! One field to get to a file or a command by a few letters of its name.
use super::{
    menus::{MENUS, MenuItem},
    *,
};
use std::cell::RefCell;

const ROW: f32 = 28.;
const ROWS: usize = 12;

/// The open field. Files start with the tabs, commands in the order of the menus.
pub struct Palette {
    text: String,
    commands: bool,
    chosen: usize,
    scroll: bool,
    /// Asks for the keyboard once.
    fresh: bool,
}

impl Palette {
    pub fn new(commands: bool) -> Self {
        Self { text: String::new(), commands, chosen: 0, scroll: true, fresh: true }
    }
}

struct Entry {
    label: String,
    /// Where it belongs: a menu or a library.
    place: String,
    keys: String,
    /// Finds it again.
    index: usize,
}

/// How well a name fits: the letters in one piece, or the starts of its words. None if not at all.
fn fit(name: &str, typed: &str) -> Option<usize> {
    if let Some(at) = name.find(typed) {
        let word = !name[..at].ends_with(char::is_alphanumeric);
        return Some(at.min(99) + if word { 0 } else { 100 });
    }
    /// Whether the letters can be taken from the start of words, each going on for some letters.
    fn by_words(name: &[char], from: usize, typed: &[char]) -> bool {
        let starts = |i: usize| i == 0 || !name[i - 1].is_alphanumeric();
        typed.is_empty()
            || (from..name.len()).filter(|i| starts(*i)).any(|i| {
                let same = name[i..].iter().zip(typed).take_while(|(a, b)| a == b).count();
                (1..=same).rev().any(|len| by_words(name, i + len, &typed[len..]))
            })
    }
    let (name, typed): (Vec<_>, Vec<_>) = (name.chars().collect(), typed.chars().filter(|c| *c != ' ').collect());
    by_words(&name, 0, &typed).then_some(200)
}

impl App {
    /// Goes through the entries of all menus and runs the one with this index.
    fn commands(&mut self, ui: &mut Ui, run: Option<usize>) -> Vec<Entry> {
        let mut unseen = ui.new_child(UiBuilder::new().invisible());
        let (found, count) = (RefCell::new(Vec::new()), std::cell::Cell::new(0));
        for menu in MENUS {
            let item = |_: &mut Ui, label: &str, keys: &str, enabled: bool| {
                let index = count.replace(count.get() + 1);
                if enabled {
                    found.borrow_mut().push(Entry {
                        label: label.into(),
                        place: menu.name.into(),
                        keys: keys.into(),
                        index,
                    });
                }
                enabled && run == Some(index)
            };
            (menu.rows)(self, &mut unseen, &item as MenuItem);
        }
        found.into_inner()
    }

    /// Every file that can be open, those with a tab first and the one on screen last.
    fn openable(&self) -> Vec<String> {
        let mut names: Vec<_> = self.project.listed_files().map(|(name, _)| name.clone()).collect();
        for library in &self.project.libraries {
            let files = library.files().into_iter().flat_map(|files| files.keys());
            names.extend(files.map(|path| crate::libraries::key(&library.dir, path)));
        }
        names.extend(self.project.graph.as_ref().map(|_| "circuit.json".to_owned()));
        let shown = if self.wiring { "circuit.json" } else { self.active.as_str() };
        names.sort_by_key(|name| {
            let tab = self.panes.tabs.iter().rev().position(|tab| tab == name);
            (name == shown, tab.unwrap_or(usize::MAX))
        });
        names
    }

    fn go_to_file(&mut self, name: String) {
        if name == "circuit.json" {
            self.wiring = true;
            return;
        }
        self.trail.leave(&self.active, self.editor.selection(&self.active).start);
        self.wiring = false;
        self.active = name;
        self.editor.focus();
    }

    pub(super) fn palette(&mut self, ctx: &Context) {
        let Some(mut palette) = self.palette.take() else { return };
        if self.dialog.is_some() || self.agent.pending.is_some() {
            return;
        }
        let screen = ctx.content_rect();
        let width = (screen.width() - 40.).min(560.);
        let mut chosen = None;
        let area = Area::new(Id::new("palette"))
            .order(Order::Foreground)
            .fixed_pos(pos2(screen.center().x - width / 2., screen.top() + 52.));
        let shown = area.show(ctx, |ui| {
            Frame::NONE.fill(rgb(0x292a2d)).stroke((1., rgb(0x55575c))).corner_radius(3).show(ui, |ui| {
                ui.set_width(width);
                ui.spacing_mut().item_spacing = Vec2::ZERO;
                chosen = self.palette_rows(ui, &mut palette);
            });
        });
        let away = ctx.input(|i| {
            i.pointer.any_pressed() && i.pointer.interact_pos().is_some_and(|at| !shown.response.rect.contains(at))
        });
        let back = ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape));
        if let Some(entry) = chosen {
            if !self.wiring {
                self.editor.focus();
            }
            if palette.commands {
                Area::new(Id::new("palette-run")).show(ctx, |ui| self.commands(ui, Some(entry.index)));
            } else if let Some(name) = self.openable().into_iter().nth(entry.index) {
                self.go_to_file(name);
            }
            ctx.request_repaint();
        } else if back || away {
            if back && !self.wiring {
                self.editor.focus();
            }
            ctx.request_repaint();
        } else {
            self.palette = Some(palette);
        }
    }

    /// The field and what fits. Returns the entry that was chosen.
    fn palette_rows(&mut self, ui: &mut Ui, palette: &mut Palette) -> Option<Entry> {
        let step = ui.input_mut(|i| {
            let mut pressed = |key| i.count_and_consume_key(Modifiers::NONE, key) as isize;
            let rows = pressed(Key::ArrowDown) - pressed(Key::ArrowUp);
            rows + (pressed(Key::PageDown) - pressed(Key::PageUp)) * (ROWS as isize - 1)
        });
        let enter = ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter));
        let (line, _) = ui.allocate_exact_size(vec2(ui.available_width(), 40.), Sense::hover());
        let field = line.shrink(6.);
        ui.painter().rect(field, 2., FIELD, BUTTON_BORDER, StrokeKind::Inside);
        let id = Id::new("palette-field");
        let hint = if palette.commands { "Find a command…" } else { "Go to a file…  > for commands" };
        let edit = TextEdit::singleline(&mut palette.text)
            .id(id)
            .char_limit(200)
            .frame(false)
            .hint_text(RichText::new(hint).color(MUTED))
            .desired_width(field.width() - 18.)
            .vertical_align(Align::Center);
        let edit = pane(ui, field.shrink2(vec2(9., 4.)), "palette-line").add(edit);
        field_hover(ui.painter(), field, &edit);
        if std::mem::take(&mut palette.fresh) {
            edit.request_focus();
        }
        if let Some(rest) = palette.text.strip_prefix('>').filter(|_| !palette.commands) {
            palette.text = rest.to_owned();
            palette.commands = true;
        }
        if edit.changed() {
            (palette.chosen, palette.scroll) = (0, true);
        }

        let entries = if palette.commands {
            self.commands(ui, None)
        } else {
            let entry = |(index, name): (usize, String)| {
                let (place, label) = match crate::libraries::split_key(&name) {
                    Some((dir, path)) => (dir.to_owned(), path.to_owned()),
                    None => (String::new(), name),
                };
                Entry { label, place, keys: String::new(), index }
            };
            self.openable().into_iter().enumerate().map(entry).collect()
        };
        let typed = palette.text.trim().to_lowercase();
        let score = |entry: &Entry| fit(&format!("{} {}", entry.label, entry.place).to_lowercase(), &typed);
        let mut fitting: Vec<_> = entries.into_iter().filter_map(|entry| Some((score(&entry)?, entry))).collect();
        if !typed.is_empty() {
            // Equal ones keep their order.
            fitting.sort_by_key(|(score, _)| *score);
        }
        if fitting.is_empty() {
            let (line, _) = ui.allocate_exact_size(vec2(ui.available_width(), ROW + 6.), Sense::hover());
            let none = if palette.commands { "No such command" } else { "No such file" };
            text(ui.painter(), line.left_center() + vec2(16., -3.), Align2::LEFT_CENTER, none, 13., MUTED);
            return None;
        }
        let last = fitting.len() as isize - 1;
        palette.chosen = palette.chosen.min(last as usize);
        if step != 0 {
            // One step goes around, a page stops at the end.
            let to = palette.chosen as isize + step;
            palette.chosen = if step.abs() == 1 { to.rem_euclid(last + 1) } else { to.clamp(0, last) } as usize;
            palette.scroll = true;
        }
        let mut clicked = None;
        let moved = ui.input(|i| i.pointer.delta() != Vec2::ZERO);
        let height = fitting.len().min(ROWS) as f32 * ROW;
        ScrollArea::vertical().max_height(height).min_scrolled_height(height).auto_shrink([false, true]).show(
            ui,
            |ui| {
                for (at, (_, entry)) in fitting.iter().enumerate() {
                    let (row, res) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::click());
                    let chosen = at == palette.chosen;
                    res.widget_info(|| {
                        WidgetInfo::selected(WidgetType::SelectableLabel, true, chosen, &entry.label)
                    });
                    if res.hovered() && moved {
                        palette.chosen = at;
                    }
                    if chosen && palette.scroll {
                        ui.scroll_to_rect(row, None);
                    }
                    if !ui.is_rect_visible(row) {
                        continue;
                    }
                    if chosen {
                        ui.painter().rect_filled(row, 0., rgb(0x484a4e));
                    }
                    let font = FontId::monospace(13.);
                    let size = |text: &str| ui.painter().layout_no_wrap(text.into(), font.clone(), INK).size().x;
                    let end = row.right_center() - vec2(16., 0.);
                    text(ui.painter(), end, Align2::RIGHT_CENTER, &entry.keys, 13., MUTED);
                    let room = row.width() - 32. - size(&entry.keys) - size(&entry.place) - 24.;
                    let label = fit_label(ui.painter(), &entry.label, &font, room);
                    let start = row.left_center() + vec2(16., 0.);
                    text(ui.painter(), start, Align2::LEFT_CENTER, &label, 13., INK);
                    let place = start + vec2(size(&label) + 12., 0.);
                    text(ui.painter(), place, Align2::LEFT_CENTER, &entry.place, 13., MUTED);
                    if res.clicked() {
                        clicked = Some(at);
                    }
                }
            },
        );
        ui.add_space(5.);
        palette.scroll = false;
        let taken = clicked.or(enter.then_some(palette.chosen))?;
        Some(fitting.swap_remove(taken).1)
    }
}

#[cfg(test)]
mod tests {
    use super::fit;

    #[test]
    fn letters_fit_in_one_piece_or_by_words() {
        for (name, typed, score) in [
            ("next error view", "err", Some(5)),
            ("keyboard shortcuts help", "err", None),
            ("motor_driver.cpp", "mdr", Some(200)),
            ("motor_driver.cpp", "driver.c", Some(6)),
            ("motor_driver.cpp", "otor", Some(101)),
            ("go to definition", "gtd", Some(200)),
            ("go to definition", "go def", Some(200)),
            ("select next occurrence", "seoc", Some(200)),
            ("sensor µ.h", "µ", Some(7)),
            ("a", "", Some(0)),
            ("", "a", None),
        ] {
            assert_eq!(fit(name, typed), score, "{name} {typed}");
        }
    }
}
