//! The window with the licenses of SiFlux and of the software inside it. `tools/licenses.py` writes the list.
use crate::theme::*;
use eframe::egui::*;

const OWN: &str = include_str!("../../LICENSE");
const OTHERS: &str = include_str!("../../THIRD-PARTY-LICENSES.txt");
const LIST: f32 = 264.;

/// Software and what its authors ask for.
struct Entry {
    /// With its version, if it has one.
    title: &'static str,
    name: &'static str,
    license: &'static str,
    link: &'static str,
    texts: Vec<&'static str>,
}

impl Entry {
    fn new(title: &'static str, license: &'static str, link: &'static str, text: &'static str) -> Self {
        let versioned =
            title.rsplit_once(' ').filter(|(_, version)| version.starts_with(|c: char| c.is_ascii_digit()));
        Self { title, name: versioned.map_or(title, |(name, _)| name), license, link, texts: vec![text] }
    }

    fn detail(&self) -> String {
        match self.title[self.name.len()..].trim_start() {
            "" => self.license.into(),
            version => format!("{version} · {}", self.license),
        }
    }
}

/// Each block of the file has a line for everything that one text is for.
fn entries() -> Vec<Entry> {
    let own = concat!("SiFlux ", env!("CARGO_PKG_VERSION"));
    let link = "https://www.gnu.org/licenses/";
    let mut entries = vec![Entry::new(own, "GPL-3.0-or-later", link, OWN)];
    let block = format!("\n{}\n", "=".repeat(80));
    let line = format!("\n{}\n", "-".repeat(80));
    for (titles, text) in OTHERS.split(&block).skip(1).filter_map(|block| block.split_once(&line)) {
        for line in titles.lines() {
            let mut parts = line.split(" | ");
            let [Some(title), Some(license), Some(link)] = [parts.next(), parts.next(), parts.next()] else {
                continue;
            };
            match entries.iter_mut().find(|entry| entry.title == title) {
                Some(entry) => entry.texts.push(text.trim_end()),
                None => entries.push(Entry::new(title, license, link, text.trim_end())),
            }
        }
    }
    entries[1..].sort_by_key(|entry| entry.title.to_lowercase());
    entries
}

pub struct Window {
    entries: Vec<Entry>,
    query: String,
    /// Those that the search finds.
    found: Vec<usize>,
    /// The place of the open one among them.
    row: usize,
    focus: bool,
}

impl Window {
    pub fn new() -> Self {
        let entries = entries();
        Self { found: (0..entries.len()).collect(), entries, query: String::new(), row: 0, focus: true }
    }

    /// Returns whether it stays open.
    pub fn show(&mut self, ui: &mut Ui) -> bool {
        let screen = ui.ctx().content_rect();
        let width = (screen.width() - 40.).min(880.);
        ui.set_width(width);
        ui.spacing_mut().item_spacing = vec2(8., 0.);
        let header = dialog_header(ui, width, 42.);
        text(ui.painter(), header.left_center() + vec2(18., 0.), Align2::LEFT_CENTER, "Licenses", 13., INK);
        let moved = self.search_bar(ui);
        let (_, body) = ui.allocate_space(vec2(width, (screen.height() - 190.).clamp(200., 560.)));
        let (left, right) = body.split_left_right_at_x(body.left() + LIST);
        let p = ui.painter();
        p.rect_filled(right, 0., rgb(0x18191b));
        p.hline(body.x_range(), body.top() + 0.5, SEP);
        p.vline(right.left() + 0.5, body.y_range(), SEP);
        p.hline(body.x_range(), body.bottom() - 0.5, SEP);
        self.list(&mut pane(ui, left.shrink2(vec2(8., 9.)), "software"), moved);
        self.texts(&mut pane(ui, right.shrink2(vec2(14., 12.)), "texts"));
        let closed = Frame::NONE.inner_margin(Margin::symmetric(14, 13)).show(ui, |ui| {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                dialog_button(ui, "Close", 74., true, INK).clicked()
            })
            .inner
        });
        !closed.inner && !ui.input(|i| i.key_pressed(Key::Escape))
    }

    /// Returns whether another one is open now.
    fn search_bar(&mut self, ui: &mut Ui) -> bool {
        let id = ui.make_persistent_id("license-search");
        let step = if ui.memory(|m| m.has_focus(id)) {
            ui.input_mut(|i| {
                i.consume_key(Modifiers::NONE, Key::ArrowDown) as isize
                    - i.consume_key(Modifiers::NONE, Key::ArrowUp) as isize
            })
        } else {
            0
        };
        let before = self.row;
        self.row = self.row.saturating_add_signed(step).min(self.found.len().saturating_sub(1));
        let mut moved = self.row != before;
        Frame::NONE.inner_margin(Margin::symmetric(14, 13)).show(ui, |ui| {
            let size = vec2(ui.available_width(), 36.);
            let field = search_field(ui, id, &mut self.query, "Search software and licenses…", size);
            // Request focus after creating the field so that the click that opened this cannot dismiss it.
            if self.focus {
                field.request_focus();
                self.focus = ui.is_sizing_pass();
            }
            if field.changed() {
                self.search();
                moved = true;
            }
        });
        moved
    }

    fn search(&mut self) {
        let query = self.query.to_lowercase();
        let fits = |entry: &Entry| {
            let title = format!("{} {}", entry.title, entry.license).to_lowercase();
            query.split_whitespace().all(|word| title.contains(word))
        };
        self.found = (0..self.entries.len()).filter(|&at| fits(&self.entries[at])).collect();
        self.row = 0;
    }

    fn list(&mut self, ui: &mut Ui, moved: bool) {
        if self.found.is_empty() {
            ui.add_space(6.);
            ui.add(Label::new(RichText::new("Nothing found.").size(12.).color(MUTED)));
            return;
        }
        thin_scroll(ui);
        ScrollArea::vertical().id_salt("rows").auto_shrink([false, false]).show(ui, |ui| {
            for (at, &index) in self.found.iter().enumerate() {
                let entry = &self.entries[index];
                let (r, response) = list_row(ui, entry.title, at == self.row);
                if response.clicked() {
                    self.row = at;
                } else if moved && at == self.row {
                    response.scroll_to_me(None);
                }
                if ui.is_rect_visible(r) {
                    list_labels(ui.painter(), r, entry.name, &entry.detail(), 0., at == self.row);
                }
            }
        });
    }

    fn texts(&self, ui: &mut Ui) {
        let Some(entry) = self.found.get(self.row).map(|&at| &self.entries[at]) else {
            return;
        };
        thin_scroll(ui);
        // Every entry has a place of its own, so another one starts at its top.
        ScrollArea::vertical().id_salt(entry.title).auto_shrink([false, false]).show(ui, |ui| {
            ui.set_width(ui.available_width() - 6.);
            ui.add(Label::new(RichText::new(entry.title).size(15.).color(INK)).wrap());
            ui.add_space(5.);
            ui.add(Label::new(RichText::new(entry.link).size(12.).color(MUTED)).wrap());
            for text in &entry.texts {
                ui.add_space(12.);
                ui.separator();
                ui.add_space(12.);
                ui.add(Label::new(RichText::new(*text).size(12.).color(INK)).wrap());
            }
        });
    }
}

#[cfg(test)]
mod tests;
