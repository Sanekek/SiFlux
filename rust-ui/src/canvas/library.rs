//! The parts to place, as symbols by category or as the results of a search.
use super::*;

mod search;
#[cfg(test)]
pub(super) use search::GROUPS;
use search::{Found, Part};

const HOT: Color32 = rgb(0x303236);
const DIM: Color32 = rgb(0x85888e);

#[derive(Default)]
pub(super) struct Shelf {
    query: String,
    /// The category that is shown, or all of them.
    group: Option<usize>,
    /// What Enter takes.
    current: Option<usize>,
    /// Where the parts were in the last frame, for the arrow keys.
    places: Vec<Rect>,
    /// The last value of each kind of part. The next one starts with it.
    values: BTreeMap<String, Value>,
    /// Cached search results for `(cached_query, cached_group)`.
    cached_query: String,
    cached_group: Option<usize>,
    cached_found: Vec<Found>,
    cache_valid: bool,
}

/// A part to place.
struct Taken {
    part: &'static Part,
    value: Option<Value>,
    drag: bool,
}

/// How the parts are shown.
struct Look<'a> {
    /// The kind that follows the pointer.
    held: Option<&'a str>,
    avr: bool,
    /// The sides of the panel. Descriptions open beside it.
    sides: Rangef,
}

/// The next place from `from` in a direction, or none at the edge.
fn next(places: &[Rect], from: usize, step: Vec2) -> Option<usize> {
    let start = places.get(from)?.center();
    let distance = |place: &Rect| {
        let way = place.center() - start;
        let (along, across) = (way.dot(step), way.dot(step.rot90()).abs());
        // Left and right stay in the row.
        (along > 4. && (step.x == 0. || across < 4.)).then_some(along * 4. + across)
    };
    let near = places.iter().enumerate().filter_map(|(i, place)| Some((i, distance(place)?)));
    near.min_by(|(_, a), (_, b)| a.total_cmp(b)).map(|(i, _)| i)
}

impl Shelf {
    pub(super) fn remember(&mut self, kind: &str, value: Value) {
        self.values.insert(kind.into(), value);
    }

    fn value(&self, kind: &str) -> Option<Value> {
        self.values.get(kind).cloned().or_else(|| embedded_lab::desktop::part_value(kind))
    }

    fn show(&mut self, ui: &mut Ui, focus: bool, look: &Look) -> Option<Taken> {
        let r = ui.max_rect();
        let id = Id::new("part-search");
        let mut step = Vec2::ZERO;
        let mut enter = false;
        if ui.memory(|m| m.has_focus(id)) {
            ui.input_mut(|i| {
                let mut pressed = |key| f32::from(u8::from(i.consume_key(Modifiers::NONE, key)));
                step.y = pressed(Key::ArrowDown) - pressed(Key::ArrowUp);
                if self.query.is_empty() && step.y == 0. {
                    step.x = pressed(Key::ArrowRight) - pressed(Key::ArrowLeft);
                }
                enter = pressed(Key::Enter) > 0.;
            });
        }
        let line = Rect::from_min_size(r.min + vec2(10., 8.), vec2(r.width() - 20., 30.));
        let hint = if line.width() < 215. { "Find part…" } else { "Find part or value…" };
        let search = search_field(&mut pane(ui, line, "find"), id, &mut self.query, hint, line.size());
        let mut changed = search.changed();
        if focus {
            search.request_focus();
            let mut state = text_edit::TextEditState::load(ui.ctx(), id).unwrap_or_default();
            let all =
                text::CCursorRange::two(text::CCursor::new(0), text::CCursor::new(self.query.chars().count()));
            state.cursor.set_char_range(Some(all));
            state.store(ui.ctx(), id);
        } else if search.lost_focus() && ui.input(|i| i.key_pressed(Key::Escape)) && !self.query.is_empty() {
            self.query.clear();
            search.request_focus();
            changed = true;
        }
        if self.query.is_empty() && !search.has_focus() && line.width() >= 215. {
            let key = Rect::from_center_size(line.right_center() - vec2(12., 0.), Vec2::splat(18.));
            ui.painter().rect(key, 2., rgb(0x25262a), BUTTON_BORDER, StrokeKind::Inside);
            text(ui.painter(), key.center(), Align2::CENTER_CENTER, "A", 11., MUTED);
        }

        let top = line.bottom() + 7.;
        let mut names = pane(ui, Rect::from_min_max(pos2(line.left(), top), r.max), "categories");
        names.spacing_mut().button_padding = vec2(7., 2.);
        names.spacing_mut().item_spacing = vec2(3., 2.);
        names.spacing_mut().interact_size.y = 24.;
        names.horizontal_wrapped(|ui| {
            let groups = search::GROUPS.iter().enumerate().map(|(i, (name, _))| (Some(i), *name));
            for (group, name) in std::iter::once((None, "All")).chain(groups) {
                let on = self.group == group;
                if ui.add(choice(on, RichText::new(name).size(12.))).clicked() {
                    // A second click shows all of them again.
                    self.group = group.filter(|_| !on);
                    changed = true;
                }
            }
        });
        let top = names.min_rect().bottom() + 7.;
        ui.painter().hline(r.x_range(), top, SEP);

        let query = self.query.trim().to_owned();
        if !self.cache_valid || self.cached_query != query || self.cached_group != self.group {
            self.cached_found = search::search(&query, self.group);
            self.cached_query.clone_from(&query);
            self.cached_group = self.group;
            self.cache_valid = true;
        }
        let found = &self.cached_found;
        if changed {
            self.current = (!query.is_empty() && !found.is_empty()).then_some(0);
        } else if step != Vec2::ZERO && !found.is_empty() {
            self.current = Some(self.current.map_or(0, |i| next(&self.places, i, step).unwrap_or(i)));
        }
        let mut taken = self.current.filter(|_| enter).and_then(|i| found.get(i)).map(|found| Taken {
            part: found.part,
            value: found.value.clone(),
            drag: false,
        });

        let mut list = pane(ui, Rect::from_min_max(pos2(r.left(), top + 1.), r.max), "parts");
        let mut area = ScrollArea::vertical().auto_shrink(false);
        if changed {
            area = area.vertical_scroll_offset(0.);
        }
        let mut next_group = self.group;
        let mut next_current = self.current;
        let mut places = Vec::with_capacity(found.len());
        area.show(&mut list, |ui| {
            ui.spacing_mut().item_spacing = Vec2::ZERO;
            if found.is_empty() {
                if self.nothing_panel(ui, &query) {
                    next_group = None;
                    next_current = Some(0);
                }
                return;
            }
            let marked = self.current.filter(|_| search.has_focus());
            let mut add = |ui: &mut Ui, found: &Found, size: Vec2| {
                let mark = marked == Some(places.len());
                let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
                places.push(rect);
                if mark && step != Vec2::ZERO {
                    ui.scroll_to_rect(rect, None);
                }
                if let Some(drag) = self.part(ui, rect, found, !query.is_empty(), mark, look) {
                    taken = Some(Taken { part: found.part, value: found.value.clone(), drag });
                }
            };
            if !query.is_empty() {
                ui.add_space(6.);
                for found in found {
                    add(ui, found, vec2(ui.available_width(), 30.));
                }
                return;
            }
            let columns = ((ui.available_width() - 16.) / 66.).floor().max(2.);
            let size = vec2((ui.available_width() - 16.) / columns, 55.);
            let mut offset = 0usize;
            for (gi, (name, parts)) in search::GROUPS.iter().enumerate() {
                if self.group.is_some_and(|group| group != gi) {
                    continue;
                }
                let shown = &found[offset..offset + parts.len()];
                offset += parts.len();
                let (title, _) = ui.allocate_exact_size(vec2(ui.available_width(), 23.), Sense::hover());
                if ui.is_rect_visible(title) {
                    let at = title.left_bottom() + vec2(14., -8.);
                    text(ui.painter(), at, Align2::LEFT_CENTER, &name.to_uppercase(), 11., DIM);
                }
                for row in shown.chunks(columns as usize) {
                    ui.horizontal(|ui| {
                        ui.add_space(8.);
                        for found in row {
                            add(ui, found, size);
                        }
                    });
                }
            }
            ui.add_space(8.);
        });
        self.group = next_group;
        self.current = next_current;
        self.places = places;
        taken
    }

    fn nothing_panel(&self, ui: &mut Ui, query: &str) -> bool {
        let mut reset = false;
        Frame::NONE.inner_margin(14.).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 8.;
            let place = self.group.map_or(String::new(), |i| format!(" in {}", search::GROUPS[i].0));
            ui.add(Label::new(RichText::new(format!("No part matches “{query}”{place}.")).color(MUTED)).wrap());
            let others = if self.group.is_some() { search::search(query, None).len() } else { 0 };
            if others > 0 && ui.button(format!("Show {others} in all parts")).clicked() {
                reset = true;
            }
        });
        reset
    }

    /// Draws one part and tells whether it is taken, and whether by dragging it.
    fn part(&self, ui: &Ui, r: Rect, found: &Found, row: bool, mark: bool, look: &Look) -> Option<bool> {
        let part = found.part;
        let res = ui.interact(r, Id::new(("library-part", part.kind)), Sense::click_and_drag());
        res.widget_info(|| WidgetInfo::labeled(WidgetType::Button, ui.is_enabled(), part.kind));
        if !ui.is_rect_visible(r) {
            if res.has_focus() {
                ui.scroll_to_rect(r, None);
            }
            return res.clicked().then_some(false);
        }
        let value =
            (row || part.kind == "LED").then(|| found.value.clone().or_else(|| self.value(part.kind))).flatten();
        let held = look.held == Some(part.kind);
        let hot = ui.is_enabled() && (res.hovered() || res.has_focus());
        let fill = if held {
            TEAL.gamma_multiply(0.1)
        } else if hot {
            HOT
        } else if mark {
            rgb(0x26282b)
        } else {
            Color32::TRANSPARENT
        };
        let p = ui.painter();
        p.rect_filled(r, if row { 0. } else { 2. }, fill);
        let ink = if held {
            TEAL
        } else if hot {
            Color32::WHITE
        } else if row {
            INK
        } else {
            MUTED
        };
        if row {
            symbol::icon(p, r.left_center() + vec2(35., 0.), part.kind, value.as_ref());
            // The word that matched explains a result whose name does not.
            let shown = property(part.kind).zip(value.as_ref()).map(|(q, v)| q.display(&json!({"value":v})));
            let (note, color) = match (found.word.filter(|_| found.value.is_none()), shown) {
                (Some(word), _) => (word.to_owned(), DIM),
                (None, shown) => (shown.unwrap_or_default(), if found.value.is_some() { INK } else { DIM }),
            };
            let note = p.layout_no_wrap(note, FontId::monospace(12.), color);
            let end = r.right() - 14. - note.size().x;
            p.galley(pos2(end, r.center().y - note.size().y / 2.), note, color);
            let mut name = text::LayoutJob::default();
            let (before, rest) = part.kind.split_at(found.mark.start);
            let (match_, after) = rest.split_at(found.mark.len());
            for (piece, color) in [(before, ink), (match_, if held { ink } else { SIM }), (after, ink)] {
                name.append(piece, 0., TextFormat::simple(FontId::monospace(13.), color));
            }
            let name = p.layout_job(name);
            let at = pos2(r.left() + 69., r.center().y - name.size().y / 2.);
            p.with_clip_rect(p.clip_rect().intersect(r.with_max_x(end - 6.))).galley(at, name, ink);
        } else {
            symbol::icon(p, r.center_top() + vec2(0., 20.), part.kind, value.as_ref());
            text(p, r.center_bottom() - vec2(0., 10.), Align2::CENTER_CENTER, part.short, 10.5, ink);
        }
        let res = res.on_hover_cursor(CursorIcon::PointingHand);
        if look.held.is_none() {
            describe(
                &res,
                part,
                || value.clone().or_else(|| found.value.clone()).or_else(|| self.value(part.kind)),
                look,
            );
        }
        if res.drag_started_by(PointerButton::Primary) { Some(true) } else { res.clicked().then_some(false) }
    }
}

/// Says beside the panel what a part does.
fn describe(res: &Response, part: &Part, value: impl FnOnce() -> Option<Value>, look: &Look) {
    let mut tip = Tooltip::for_enabled(res);
    let beside = Rect::from_x_y_ranges(look.sides, res.rect.y_range());
    tip.popup = tip.popup.anchor(beside).align(RectAlign::RIGHT).align_alternatives(&[RectAlign::LEFT]).gap(6.);
    tip.show(|ui| {
        let value = value();
        ui.set_width(214.);
        ui.spacing_mut().item_spacing.y = 5.;
        let (picture, _) = ui.allocate_exact_size(vec2(214., 92.), Sense::hover());
        ui.painter().rect_filled(picture, 2., PAPER);
        symbol::labeled(ui.painter(), picture.center(), part.kind, value.as_ref());
        ui.label(RichText::new(part.kind).color(Color32::WHITE));
        ui.add(Label::new(RichText::new(part.about).size(12.).color(MUTED)).wrap());
        if search::avr_only(part.kind) {
            let color = if look.avr { DIM } else { AMBER };
            ui.label(RichText::new("AVR boards only").size(11.).color(color));
        }
    });
}

impl Canvas {
    /// The sidebar for editing the wiring: parts to place, and below them what the selected ones can be set to.
    pub fn tools(&mut self, ui: &mut Ui, g: &mut Value) {
        let r = ui.max_rect();
        let (parts, properties) = r.split_top_bottom_at_y(r.bottom() - self.properties_height(r.width()));
        let held = self.placement.as_ref().map(|placement| placement.kind.as_str());
        let look = Look { held, avr: family(&self.info) == Some(Family::Avr), sides: r.x_range() };
        self.library_shown = true;
        let focus = std::mem::take(&mut self.find_part);
        let taken = self.shelf.show(&mut pane(ui, parts, "shelf"), focus, &look);
        if let Some(taken) = taken {
            // The Enter that takes a part must not place it too, and R turns it instead of being typed.
            ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter));
            ui.memory_mut(|m| {
                if let Some(id) = m.focused() {
                    m.surrender_focus(id)
                }
            });
            self.pending = None;
            self.error.clear();
            let value = taken.value.or_else(|| self.shelf.value(taken.part.kind));
            let slot = (!taken.drag).then(|| self.slot(taken.part.kind, value.as_ref()));
            self.placement = Some(Placement {
                kind: taken.part.kind.into(),
                value,
                angle: 0,
                drag: taken.drag,
                slot,
                last: None,
                part: None,
                aim: None,
            });
            ui.ctx().request_repaint();
        }
        if properties.is_positive() {
            self.properties(&mut pane(ui, properties, "properties"), g);
        }
    }
}

#[cfg(test)]
mod tests;
