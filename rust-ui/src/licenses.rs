//! The window with the licenses of SiFlux and of the software inside it. `tools/licenses.py` writes the list.
use crate::theme::*;
use eframe::egui::*;

const OWN: &str = include_str!("../../LICENSE");
const OTHERS: &str = include_str!("../../THIRD-PARTY-LICENSES.txt");
const LIST: f32 = 264.;
const HEADER_HEIGHT: f32 = 44.;
const ROW_HEIGHT: f32 = 44.;
const ICON_X: f32 = 24.;
const TEXT_X: f32 = 44.;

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

    fn is_copyleft(&self) -> bool {
        self.license.contains("GPL") || self.license.contains("LGPL") || self.license.contains("AGPL")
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
    copied: Option<&'static str>,
    focus: bool,
}

impl Window {
    pub fn new() -> Self {
        let entries = entries();
        Self {
            found: (0..entries.len()).collect(),
            entries,
            query: String::new(),
            row: 0,
            copied: None,
            focus: true,
        }
    }

    fn count(&self) -> String {
        let total = self.entries.len();
        if self.query.trim().is_empty() {
            format!("{total} packages")
        } else {
            format!("{} of {total}", self.found.len())
        }
    }

    /// Returns whether it stays open.
    pub fn show(&mut self, ui: &mut Ui) -> bool {
        if ui.input(|i| i.key_pressed(Key::Escape)) {
            return false;
        }
        let screen = ui.ctx().content_rect();
        let width = (screen.width() - 40.).min(880.);
        ui.set_width(width);
        ui.spacing_mut().item_spacing = Vec2::ZERO;

        let (header_bar, closed, moved) = self.search_header(ui, width);
        if closed {
            return false;
        }
        let count_galley = ui.painter().layout_no_wrap(self.count(), FontId::monospace(11.), rgb(0x7c7f86));
        let count_right = header_bar.right() - 46.;
        ui.painter().galley(
            pos2(count_right - count_galley.size().x, header_bar.center().y - count_galley.size().y / 2.),
            count_galley,
            rgb(0x7c7f86),
        );

        let body_height = (screen.height() - 160.).clamp(220., 560.);
        let (_, body) = ui.allocate_space(vec2(width, body_height));
        let (left, right) = body.split_left_right_at_x(body.left() + LIST);
        let p = ui.painter();
        p.rect_filled(left, CornerRadius { sw: 3, ..Default::default() }, PANEL);
        p.rect_filled(right, CornerRadius { se: 3, ..Default::default() }, PAPER);
        p.vline(right.left() + 0.5, body.y_range(), Stroke::new(1_f32, rgb(0x2b2d31)));

        self.list(&mut pane(ui, left, "software"), moved && !ui.is_sizing_pass());
        self.reader(&mut pane(ui, right, "texts"));
        true
    }

    /// Search-first top bar: search icon, borderless input, and clear/close ×.
    fn search_header(&mut self, ui: &mut Ui, width: f32) -> (Rect, bool, bool) {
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
        if moved {
            self.copied = None;
        }

        let (bar, _) = ui.allocate_exact_size(vec2(width, HEADER_HEIGHT), Sense::hover());
        let p = ui.painter().clone();
        p.rect_filled(bar, CornerRadius { nw: 3, ne: 3, ..Default::default() }, HEADER);
        p.hline(bar.x_range(), bar.bottom() - 0.5, Stroke::new(1_f32, rgb(0x2e3034)));

        let action_rect = Rect::from_center_size(pos2(bar.right() - 24., bar.center().y), Vec2::splat(24.));
        let has_query = !self.query.is_empty();
        let hint = if has_query { "Clear search" } else { "Close (Esc)" };
        let action_res = ui
            .interact(action_rect, id.with(if has_query { "clear" } else { "close" }), Sense::click())
            .on_hover_cursor(CursorIcon::PointingHand)
            .on_hover_text(hint);
        action_res.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, hint));

        let count_reserve =
            p.layout_no_wrap(self.count(), FontId::monospace(11.), rgb(0x7c7f86)).size().x.max(82.);
        let field_rect = Rect::from_min_max(
            pos2(bar.left() + TEXT_X, bar.top() + 7.),
            pos2((action_rect.left() - 22. - count_reserve).max(bar.left() + TEXT_X + 60.), bar.bottom() - 7.),
        );
        let edit = pane(ui, field_rect, "license-search-input").add(
            TextEdit::singleline(&mut self.query)
                .id(id)
                .char_limit(256)
                .font(FontId::monospace(13.))
                .hint_text(RichText::new("Search software and licenses…").color(rgb(0x7c7f86)))
                .frame(false)
                .desired_width(field_rect.width())
                .min_size(field_rect.size())
                .vertical_align(Align::Center),
        );
        // Request focus after creating the field so that the click that opened this cannot dismiss it.
        if self.focus {
            edit.request_focus();
            self.focus = ui.is_sizing_pass();
        }
        if edit.changed() {
            self.search();
            moved = true;
        }

        let icon_hit = ui
            .interact(
                Rect::from_min_max(bar.min, pos2(bar.left() + TEXT_X, bar.bottom())),
                id.with("icon"),
                Sense::CLICK,
            )
            .on_hover_cursor(CursorIcon::Text);
        if icon_hit.clicked() {
            edit.request_focus();
        }
        paint_search_icon(
            &p,
            pos2(bar.left() + ICON_X, bar.center().y),
            if edit.has_focus() { SIM } else { ICON },
        );

        let hot = action_res.hovered() || action_res.has_focus();
        if hot {
            p.rect_filled(action_rect, 2., rgb(0x2b2d31));
        }
        text(&p, action_rect.center(), Align2::CENTER_CENTER, "×", 15., if hot { INK } else { ICON });

        let mut closed = false;
        if action_res.clicked() {
            if has_query {
                self.query.clear();
                self.search();
                edit.request_focus();
                moved = true;
            } else {
                closed = true;
            }
        }
        (bar, closed, moved)
    }

    fn search(&mut self) {
        let query = self.query.to_lowercase();
        let fits = |entry: &Entry| {
            let title = format!("{} {}", entry.title, entry.license).to_lowercase();
            query.split_whitespace().all(|word| title.contains(word))
        };
        self.found = (0..self.entries.len()).filter(|&at| fits(&self.entries[at])).collect();
        self.row = 0;
        self.copied = None;
    }

    fn list(&mut self, ui: &mut Ui, moved: bool) {
        if self.found.is_empty() {
            Frame::NONE.inner_margin(Margin::symmetric(16, 14)).show(ui, |ui| {
                ui.label(RichText::new("Nothing found.").size(12.).color(DETAIL));
            });
            return;
        }
        thin_scroll(ui);
        ScrollArea::vertical().id_salt("rows").auto_shrink([false, false]).show(ui, |ui| {
            ui.spacing_mut().item_spacing = Vec2::ZERO;
            ui.add_space(4.);
            for (at, &index) in self.found.iter().enumerate() {
                let entry = &self.entries[index];
                let selected = at == self.row;
                let response = entry_row(ui, entry, selected);
                if response.clicked() {
                    if self.row != at {
                        self.row = at;
                        self.copied = None;
                    }
                } else if moved && selected {
                    response.scroll_to_me_animation(None, style::ScrollAnimation::none());
                }
            }
            ui.add_space(4.);
        });
    }

    fn reader(&mut self, ui: &mut Ui) {
        let Some(&index) = self.found.get(self.row) else {
            return;
        };
        let entry = &self.entries[index];
        let copied = self.copied == Some(entry.title);
        let mut clicked_copy = false;

        // Pinned entry header: title, license badge, Copy button, and clickable upstream URL.
        let head = Frame::NONE
            .fill(rgb(0x17181a))
            .inner_margin(Margin { left: 16, right: 14, top: 12, bottom: 11 })
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing = vec2(8., 6.);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.;
                    let copy_label = if copied { "Copied" } else { "Copy" };
                    let copy_w =
                        (ui.painter().layout_no_wrap(copy_label.into(), FontId::monospace(11.), INK).size().x
                            + 30.)
                            .ceil();
                    let pill_w =
                        (ui.painter().layout_no_wrap(entry.license.into(), FontId::monospace(10.), INK).size().x
                            + 12.)
                            .ceil();
                    let font = FontId::monospace(13.5);
                    let max_title_w = (ui.available_width() - pill_w - copy_w - 20.).max(60.);
                    let shown = fit_label(ui.painter(), entry.title, &font, max_title_w);
                    let elided = shown != entry.title;
                    let title_res = ui.label(RichText::new(shown).size(13.5).color(Color32::WHITE));
                    if elided {
                        title_res.on_hover_text(entry.title);
                    }
                    let (pill_bg, pill_fg) = if entry.is_copyleft() {
                        (Color32::from_rgba_unmultiplied(0x8f, 0xa8, 0xff, 34), SIM)
                    } else {
                        (rgb(0x23252a), rgb(0x9b9fa6))
                    };
                    let (pill_rect, _) = ui.allocate_exact_size(vec2(pill_w, 18.), Sense::hover());
                    ui.painter().rect_filled(pill_rect, 2., pill_bg);
                    text(ui.painter(), pill_rect.center(), Align2::CENTER_CENTER, entry.license, 10., pill_fg);

                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        clicked_copy = copy_button(ui, copy_label, copy_w).clicked();
                    });
                });

                let max_url_w = ui.available_width().max(60.);
                if url_link(ui, entry.link, max_url_w).on_hover_text(entry.link).clicked() {
                    ui.ctx().open_url(OpenUrl::new_tab(entry.link));
                }
            });
        ui.painter().hline(
            head.response.rect.x_range(),
            head.response.rect.bottom() - 0.5,
            Stroke::new(1_f32, rgb(0x282a2f)),
        );

        if clicked_copy {
            ui.ctx().copy_text(entry.texts.join("\n\n"));
            self.copied = Some(entry.title);
        }

        // Scrollable license body below the pinned header.
        thin_scroll(ui);
        ScrollArea::vertical().id_salt(entry.title).auto_shrink([false, false]).show(ui, |ui| {
            Frame::NONE.inner_margin(Margin::symmetric(16, 14)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing.y = 12.;
                for (i, text) in entry.texts.iter().enumerate() {
                    if i > 0 {
                        let (sep, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.), Sense::hover());
                        ui.painter().hline(sep.x_range(), sep.center().y, Stroke::new(1_f32, rgb(0x282a2f)));
                    }
                    ui.add(
                        Label::new(RichText::new(*text).size(11.5).color(rgb(0xcfd1d5))).wrap().selectable(true),
                    );
                }
            });
        });
    }
}

fn entry_row(ui: &mut Ui, entry: &Entry, selected: bool) -> Response {
    let (r, response) = ui.allocate_exact_size(vec2(ui.available_width(), ROW_HEIGHT), Sense::click());
    response.widget_info(|| WidgetInfo::selected(WidgetType::SelectableLabel, true, selected, entry.title));
    if !ui.is_rect_visible(r) {
        return response;
    }
    let p = ui.painter();
    if selected || response.hovered() || response.has_focus() {
        p.rect_filled(r, 0., if selected { HOT } else { rgb(0x222429) });
    }
    if response.has_focus() {
        p.rect_stroke(r, 0., BUTTON_BORDER, StrokeKind::Inside);
    }
    let avail = (r.width() - 30.).max(20.);
    let name_font = FontId::monospace(12.5);
    let shown_name = fit_label(p, entry.name, &name_font, avail);
    p.text(
        pos2(r.left() + 16., r.top() + 14.5),
        Align2::LEFT_CENTER,
        shown_name,
        name_font,
        if selected { Color32::WHITE } else { INK },
    );
    let sub_font = FontId::monospace(10.5);
    let shown_sub = fit_label(p, &entry.detail(), &sub_font, avail);
    p.text(
        pos2(r.left() + 16., r.top() + 30.5),
        Align2::LEFT_CENTER,
        shown_sub,
        sub_font,
        if selected { rgb(0xa9bee0) } else { rgb(0x7c7f86) },
    );
    response.on_hover_cursor(CursorIcon::PointingHand)
}

fn copy_button(ui: &mut Ui, label: &str, width: f32) -> Response {
    let (rect, res) = ui.allocate_exact_size(vec2(width, 24.), Sense::click());
    res.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, label));
    let hot = res.hovered() || res.has_focus();
    let (fill, stroke, fg) = if hot {
        (rgb(0x27292e), Stroke::new(1_f32, rgb(0x45474d)), INK)
    } else {
        (rgb(0x1d1f23), Stroke::new(1_f32, rgb(0x2e3035)), rgb(0x9b9fa6))
    };
    let p = ui.painter();
    p.rect(rect, 2., fill, stroke, StrokeKind::Inside);
    paint_chat_icon(p, pos2(rect.left() + 13., rect.center().y), ChatIcon::Copy, fg);
    text(p, pos2(rect.left() + 24., rect.center().y), Align2::LEFT_CENTER, label, 11., fg);
    res.on_hover_cursor(CursorIcon::PointingHand).on_hover_text("Copy license text")
}

fn url_link(ui: &mut Ui, label: &str, max_width: f32) -> Response {
    let font = FontId::monospace(11.);
    let shown = fit_label(ui.painter(), label, &font, max_width);
    let galley = ui.painter().layout_no_wrap(shown, font, Color32::PLACEHOLDER);
    let size = galley.size();
    let (rect, res) = ui.allocate_exact_size(vec2(size.x, 18.), Sense::click());
    res.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, label));
    let hot = res.hovered() || res.has_focus();
    let fg = if hot { Color32::WHITE } else { SIM };
    let p = ui.painter();
    p.galley(pos2(rect.left(), rect.center().y - size.y / 2.), galley, fg);
    if hot {
        let y = rect.center().y + size.y / 2. + 1.;
        p.hline(rect.x_range(), y, Stroke::new(1_f32, fg));
    }
    res.on_hover_cursor(CursorIcon::PointingHand)
}

#[cfg(test)]
mod tests;
