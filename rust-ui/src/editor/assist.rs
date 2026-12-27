//! Help while typing: a list to complete names, the parameters of a call, and what a name is.
use super::{
    page::Page,
    syntax::Kind,
    text::{is_word, word},
};
use crate::theme::*;
use eframe::egui::{
    text::{LayoutJob, TextFormat},
    *,
};
pub use embedded_lab::desktop::language::{Fix, Item, Signature, Sort};
use std::ops::Range;

const ROW: f32 = 22.;
const ROWS: usize = 10;
/// Names and whole signatures that nothing has to look up. They also help without the code helper.
const NAMES: &[(&str, &str)] = &[
    ("analogRead", "(pin) → int"),
    ("analogReference", "(type)"),
    ("analogWrite", "(pin, value)"),
    ("attachInterrupt", "(digitalPinToInterrupt(pin), function, mode)"),
    ("bitClear", "(x, n)"),
    ("bitRead", "(x, n)"),
    ("bitSet", "(x, n)"),
    ("bitWrite", "(x, n, bit)"),
    ("constrain", "(x, low, high)"),
    ("delay", "(ms)"),
    ("delayMicroseconds", "(us)"),
    ("detachInterrupt", "(interrupt)"),
    ("digitalPinToInterrupt", "(pin)"),
    ("digitalRead", "(pin) → int"),
    ("digitalWrite", "(pin, HIGH or LOW)"),
    ("highByte", "(x)"),
    ("interrupts", "()"),
    ("lowByte", "(x)"),
    ("map", "(value, fromLow, fromHigh, toLow, toHigh) → long"),
    ("max", "(a, b)"),
    ("micros", "() → unsigned long"),
    ("millis", "() → unsigned long"),
    ("min", "(a, b)"),
    ("noInterrupts", "()"),
    ("noTone", "(pin)"),
    ("pinMode", "(pin, mode)"),
    ("pulseIn", "(pin, value, timeout) → unsigned long"),
    ("random", "(min, max) → long"),
    ("randomSeed", "(seed)"),
    ("shiftIn", "(dataPin, clockPin, bitOrder) → byte"),
    ("shiftOut", "(dataPin, clockPin, bitOrder, value)"),
    ("tone", "(pin, frequency, duration)"),
    ("HIGH", ""),
    ("LOW", ""),
    ("INPUT", ""),
    ("INPUT_PULLUP", ""),
    ("OUTPUT", ""),
    ("LED_BUILTIN", ""),
    ("CHANGE", ""),
    ("RISING", ""),
    ("FALLING", ""),
    ("Serial", ""),
    ("String", ""),
    ("boolean", ""),
    ("byte", ""),
    ("int8_t", ""),
    ("int16_t", ""),
    ("int32_t", ""),
    ("uint8_t", ""),
    ("uint16_t", ""),
    ("uint32_t", ""),
    ("size_t", ""),
];
const WORDS: &[&str] = &[
    "bool",
    "break",
    "case",
    "char",
    "class",
    "const",
    "constexpr",
    "continue",
    "default",
    "double",
    "else",
    "enum",
    "false",
    "float",
    "for",
    "if",
    "include",
    "int",
    "long",
    "namespace",
    "nullptr",
    "private",
    "public",
    "return",
    "short",
    "signed",
    "sizeof",
    "static",
    "struct",
    "switch",
    "template",
    "true",
    "typedef",
    "unsigned",
    "using",
    "void",
    "volatile",
    "while",
];

/// The sign and color of an entry.
fn look(sort: Sort) -> (&'static str, Color32) {
    match sort {
        Sort::Function => ("ƒ", rgb(0xa7cde7)),
        Sort::Variable => ("x", INK),
        Sort::Type => ("T", rgb(0x8fd0c6)),
        Sort::Constant => ("#", rgb(0xe0bc91)),
        Sort::Word => ("·", rgb(0xc6afe3)),
        Sort::Other => ("·", MUTED),
    }
}

struct List {
    /// Where the word starts.
    start: usize,
    items: Vec<Item>,
    /// Fixes with the same order as the items, if this is not a list of names.
    fixes: Vec<Fix>,
    /// The letters that the code helper was asked about, and whether it left something out.
    asked: String,
    partial: bool,
    /// Those that fit what is typed, the best first.
    shown: Vec<usize>,
    selected: usize,
    scroll: bool,
}

/// The selected entry of a list.
#[derive(Debug, PartialEq)]
pub enum Taken {
    /// A name and the bytes that it takes the place of.
    Name(Item, Range<usize>),
    Fix(Fix),
}

impl List {
    fn new(start: usize, items: Vec<Item>) -> Self {
        Self {
            start,
            items,
            fixes: Vec::new(),
            asked: String::new(),
            partial: false,
            shown: Vec::new(),
            selected: 0,
            scroll: true,
        }
    }
}

pub struct Assist {
    list: Option<List>,
    /// Where the list was drawn.
    rect: Rect,
    signature: Option<Signature>,
    /// What the pointer rests on, since when, and whether it was asked for.
    pub resting: Option<(Range<usize>, f64, bool)>,
    pub hover: Option<(Range<usize>, String)>,
    pub rename: Option<Rename>,
}

impl Default for Assist {
    fn default() -> Self {
        Self { list: None, rect: Rect::NOTHING, signature: None, resting: None, hover: None, rename: None }
    }
}

pub struct Rename {
    pub at: Range<usize>,
    pub name: String,
    pub focus: bool,
}

/// How well a name fits: the letters in order, better at the start and in one piece. None if not at all.
fn fit(name: &str, typed: &str) -> Option<i32> {
    if typed.is_empty() {
        return Some(0);
    }
    if let Some(rest) = name.strip_prefix(typed) {
        return Some(1000 - rest.len().min(99) as i32);
    }
    let lower = |c: char| c.to_ascii_lowercase();
    let mut wanted = typed.chars().map(lower).peekable();
    let (mut score, mut before, mut run) = (0, '_', false);
    for (i, c) in name.chars().enumerate() {
        if wanted.next_if(|w| *w == lower(c)).is_some() {
            let edge = i == 0 || before == '_' || before.is_lowercase() && c.is_uppercase();
            score += if i == 0 { 100 } else { 0 } + if edge { 30 } else { 0 } + if run { 20 } else { 0 };
            run = true;
        } else {
            run = false;
        }
        before = c;
    }
    (wanted.peek().is_none()).then(|| score - name.len().min(99) as i32)
}

/// Names that need no code helper: those of this file, of Arduino and of the language.
fn known(page: &Page, others: &[&str], at: usize) -> Vec<Item> {
    let mut items: Vec<Item> = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    for (name, detail) in NAMES {
        seen.insert((*name).to_owned());
        let sort = if !detail.is_empty() {
            Sort::Function
        } else if name.chars().all(|c| c.is_ascii_uppercase() || c == '_') {
            Sort::Constant
        } else {
            Sort::Type
        };
        items.push(Item {
            name: (*name).into(),
            detail: (*detail).into(),
            sort,
            insert: (*name).into(),
            ..Item::default()
        });
    }
    let mut add = |name: &str, sort| {
        if seen.insert(name.to_owned()) {
            items.push(Item { name: name.into(), sort, insert: name.into(), ..Item::default() });
        }
    };
    for word in WORDS {
        add(word, Sort::Word);
    }
    let sort = |kind| match kind {
        Kind::Name => Some(Sort::Variable),
        Kind::Call => Some(Sort::Function),
        _ => None,
    };
    for token in &page.syntax.tokens {
        // The word that is being typed is not a name yet.
        if let Some(sort) = sort(token.kind).filter(|_| !(token.range.start <= at && at <= token.range.end)) {
            add(&page.text[token.range.clone()], sort);
        }
    }
    for text in others {
        for token in super::syntax::Syntax::new(text).tokens {
            if let Some(sort) = sort(token.kind) {
                add(&text[token.range], sort);
            }
        }
    }
    items
}

impl Assist {
    pub fn is_open(&self) -> bool {
        self.list.is_some() || self.signature.is_some()
    }
    pub fn has_list(&self) -> bool {
        self.list.as_ref().is_some_and(|list| !list.shown.is_empty())
    }
    /// A press on the list takes the keyboard from the code, but does not leave it.
    pub fn has_pointer(&self, ui: &Ui) -> bool {
        self.has_list() && ui.input(|i| i.pointer.interact_pos().is_some_and(|pos| self.rect.contains(pos)))
    }
    pub fn close(&mut self) {
        self.list = None;
        self.signature = None;
    }

    /// Start a list for the word at a place.
    pub fn open(&mut self, page: &Page, others: &[&str], at: usize) {
        let start = page.text[..at]
            .rfind(|c| !is_word(c))
            .map_or(0, |i| i + page.text[i..].chars().next().map_or(1, char::len_utf8));
        let before = page.text[..start].trim_end();
        // Behind these only the code helper knows what fits.
        let member = before.ends_with('.') || before.ends_with("->") || before.ends_with("::");
        let items = if member { Vec::new() } else { known(page, others, at) };
        let asked = page.text[start..at].to_owned();
        self.list = Some(List { asked, ..List::new(start, items) });
        self.filter(page);
    }
    /// Let the user choose a fix.
    pub fn offer(&mut self, at: usize, fixes: Vec<Fix>) {
        let items = fixes.iter().map(|fix| Item { name: fix.title.clone(), ..Item::default() });
        let shown = (0..fixes.len()).collect();
        self.list = Some(List { shown, ..List::new(at, items.collect()) });
        if let Some(list) = &mut self.list {
            list.fixes = fixes;
        }
    }
    pub fn is_for(&self, start: usize) -> bool {
        self.list.as_ref().is_some_and(|list| list.start == start)
    }

    /// Whether the code helper has to be asked again for the letters that are there now. Says so once.
    pub fn wants_more(&mut self, page: &Page) -> Option<usize> {
        let list = self.list.as_mut().filter(|list| list.fixes.is_empty())?;
        let typed = page.text.get(list.start..page.carets.main().head)?;
        let more = typed != list.asked && (list.partial || !typed.starts_with(&list.asked));
        more.then(|| {
            list.asked = typed.into();
            list.start
        })
    }

    /// Names from the code helper go before those that are only known.
    pub fn found(&mut self, page: &Page, start: usize, mut items: Vec<Item>, complete: bool) {
        let fits = |list: &&mut List| list.start == start && list.fixes.is_empty();
        let Some(list) = self.list.as_mut().filter(fits) else { return };
        list.partial = !complete;
        let chosen = list.shown.get(list.selected).map(|i| list.items[*i].name.clone());
        let names: std::collections::BTreeSet<_> = items.iter().map(|item| item.name.clone()).collect();
        items.extend(std::mem::take(&mut list.items).into_iter().filter(|item| !names.contains(&item.name)));
        list.items = items;
        let moved = list.selected > 0;
        self.filter(page);
        if let Some(list) = &mut self.list
            && moved
            && let Some(at) = list.shown.iter().position(|i| Some(&list.items[*i].name) == chosen.as_ref())
        {
            list.selected = at;
        }
    }

    /// Keep what fits the word up to the caret, or close if the caret left it.
    pub fn filter(&mut self, page: &Page) {
        // Fixes are only for the text and the place that they were asked for.
        self.list.take_if(|list| !list.fixes.is_empty());
        let Some(list) = &mut self.list else { return };
        let at = page.carets.main().head;
        let typed = page.text.get(list.start..at).filter(|t| t.chars().all(is_word));
        let Some(typed) = typed.filter(|_| page.carets.main().is_empty()) else {
            self.list = None;
            return;
        };
        let mut fits: Vec<_> =
            list.items.iter().enumerate().filter_map(|(i, item)| Some((fit(&item.name, typed)?, i))).collect();
        fits.sort_by_key(|(score, i)| (std::cmp::Reverse(*score), *i));
        // Something that is already typed in full needs no list.
        if fits.len() == 1 && list.items[fits[0].1].name == typed {
            fits.clear();
        }
        list.shown = fits.into_iter().map(|(_, i)| i).take(400).collect();
        (list.selected, list.scroll) = (0, true);
    }

    /// Keys that move in the list. True if the key was for it.
    pub fn step(&mut self, by: isize) -> bool {
        let Some(list) = self.list.as_mut().filter(|list| !list.shown.is_empty()) else { return false };
        let count = list.shown.len() as isize;
        let next = list.selected as isize + by;
        let next = if by.abs() == 1 { next.rem_euclid(count) } else { next.clamp(0, count - 1) };
        (list.selected, list.scroll) = (next as usize, true);
        true
    }
    /// The selected entry. The list closes.
    pub fn take(&mut self, page: &Page) -> Option<Taken> {
        let mut list = self.list.take_if(|list| !list.shown.is_empty())?;
        let index = list.shown[list.selected];
        if !list.fixes.is_empty() {
            return Some(Taken::Fix(list.fixes.swap_remove(index)));
        }
        let item = list.items.swap_remove(index);
        let at = page.carets.main().head;
        // The answer may be older than the last letters.
        let start = item.range.as_ref().map_or(list.start, |range| range.start.min(list.start));
        Some(Taken::Name(item, start..at))
    }

    pub fn set_signature(&mut self, signature: Option<Signature>) {
        self.signature = signature;
    }
    pub fn has_signature(&self) -> bool {
        self.signature.is_some()
    }

    /// Draw the open list and hints at the caret. Returns true if an entry was clicked.
    pub fn show(&mut self, ui: &Ui, caret: Rect, id: Id) -> bool {
        let screen = ui.ctx().content_rect();
        let mut clicked = false;
        let popup = |name: &str, at: Pos2, pivot: Align2| {
            Area::new(id.with(name))
                .order(Order::Foreground)
                .fixed_pos(at)
                .pivot(pivot)
                .constrain_to(screen)
                .fade_in(false)
        };
        let frame = Frame::NONE.fill(rgb(0x202124)).stroke(BUTTON_BORDER).corner_radius(2);
        if let Some(signature) = &self.signature {
            let at = caret.left_top() - vec2(8., 4.);
            popup("signature", at, Align2::LEFT_BOTTOM).interactable(false).show(ui.ctx(), |ui| {
                frame.inner_margin(Margin::symmetric(8, 5)).show(ui, |ui| {
                    let mut job = LayoutJob::default();
                    job.wrap.max_width = 560_f32.min(screen.width() - 40.);
                    let plain = TextFormat::simple(FontId::monospace(12.5), MUTED);
                    if signature.place.1 > 1 {
                        let place = format!("{} of {}  ", signature.place.0 + 1, signature.place.1);
                        job.append(&place, 0., TextFormat { color: rgb(0x85898e), ..plain.clone() });
                    }
                    let active = signature.active.clone().unwrap_or(0..0);
                    let label = &signature.label;
                    job.append(&label[..active.start], 0., plain.clone());
                    job.append(
                        &label[active.clone()],
                        0.,
                        TextFormat { color: Color32::WHITE, underline: Stroke::new(1_f32, TEAL), ..plain.clone() },
                    );
                    job.append(&label[active.end..], 0., plain);
                    ui.label(job);
                });
            });
        }
        let Some(list) = self.list.as_mut().filter(|list| !list.shown.is_empty()) else { return false };
        let rows = list.shown.len().min(ROWS);
        let height = rows as f32 * ROW;
        let below = caret.bottom() + height + 16. < screen.bottom();
        let (at, pivot) = if below {
            (caret.left_bottom() + vec2(-26., 3.), Align2::LEFT_TOP)
        } else {
            (caret.left_top() - vec2(26., 3.), Align2::LEFT_BOTTOM)
        };
        let width = 470_f32.min(screen.width() - 40.);
        let shown = popup("completions", at, pivot).show(ui.ctx(), |ui| {
            frame.corner_radius(4).show(ui, |ui| {
                edge_rows(ui, |ui| {
                    ui.set_width(width);
                    scroll_style(ui);
                    let mut area = ScrollArea::vertical().max_height(height).min_scrolled_height(height);
                    if std::mem::take(&mut list.scroll) {
                        let middle = (list.selected as f32 + 0.5) * ROW - height / 2.;
                        area = area.vertical_scroll_offset(middle.max(0.));
                    }
                    area.show_rows(ui, ROW, list.shown.len(), |ui, visible| {
                        for index in visible {
                            let item = &list.items[list.shown[index]];
                            let (rect, res) =
                                ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::click());
                            let chosen = index == list.selected;
                            res.widget_info(|| {
                                WidgetInfo::selected(WidgetType::SelectableLabel, true, chosen, &item.name)
                            });
                            let p = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
                            if chosen || res.hovered() {
                                fill_row(ui, rect, if chosen { rgb(0x303a57) } else { rgb(0x292a2d) });
                            }
                            let (sign, color) = look(item.sort);
                            text(&p, rect.left_center() + vec2(12., 0.), Align2::CENTER_CENTER, sign, 12., color);
                            let mut job = LayoutJob::default();
                            let font = FontId::monospace(13.);
                            job.append(&item.name, 0., TextFormat::simple(font.clone(), INK));
                            job.append(&item.detail, 0., TextFormat::simple(font, rgb(0x8b8f95)));
                            let line = p.layout_job(job);
                            let end = rect.left() + 24. + line.size().x + 16.;
                            p.galley(rect.left_center() + vec2(24., -line.size().y / 2.), line, INK);
                            let note = p.layout_no_wrap(item.note.clone(), FontId::monospace(11.5), MUTED);
                            if end + note.size().x < rect.right() - 6. {
                                let at = rect.right_center() - vec2(note.size().x + 6., note.size().y / 2.);
                                p.galley(at, note, MUTED);
                            }
                            if res.clicked() {
                                list.selected = index;
                                clicked = true;
                            }
                        }
                    });
                })
            });
        });
        self.rect = shown.response.rect;
        clicked
    }

    /// Ask for a new name beside the old one. Returns it once the user is done.
    pub fn ask_name(&mut self, ui: &Ui, place: Rect, id: Id) -> Option<(usize, String)> {
        let rename = self.rename.as_mut()?;
        let mut done = None;
        let mut keep = true;
        let area =
            Area::new(id.with("rename")).order(Order::Foreground).fixed_pos(place.left_bottom() + vec2(-8., 3.));
        let shown = area.show(ui.ctx(), |ui| {
            Frame::NONE.fill(rgb(0x202124)).stroke(BUTTON_BORDER).inner_margin(6).show(ui, |ui| {
                let edit = TextEdit::singleline(&mut rename.name).char_limit(128).desired_width(220.);
                let field = ui.add(edit.id(id.with("new-name")).font(FontId::monospace(13.)));
                field_hover(ui.painter(), field.rect, &field);
                if std::mem::take(&mut rename.focus) {
                    field.request_focus();
                    let all = text::CCursorRange::two(
                        text::CCursor::new(0),
                        text::CCursor::new(rename.name.chars().count()),
                    );
                    let mut state = text_edit::TextEditState::load(ui.ctx(), field.id).unwrap_or_default();
                    state.cursor.set_char_range(Some(all));
                    state.store(ui.ctx(), field.id);
                } else if field.lost_focus() {
                    keep = false;
                    let name = rename.name.trim();
                    let fits = !name.is_empty()
                        && name.chars().all(is_word)
                        && !name.starts_with(|c: char| c.is_ascii_digit());
                    if fits && ui.input(|i| i.key_pressed(Key::Enter)) {
                        done = Some((rename.at.start, name.to_owned()));
                    }
                }
                ui.label(RichText::new("Enter renames it everywhere in the sketch").size(11.).color(MUTED));
            });
        });
        let outside = ui.input(|i| {
            i.pointer.any_pressed() && i.pointer.interact_pos().is_some_and(|p| !shown.response.rect.contains(p))
        });
        if !keep || outside {
            self.rename = None;
        }
        done
    }
}

/// The word at a place if it is one that can be looked up.
pub fn name_at(page: &Page, at: usize) -> Option<Range<usize>> {
    let range = word(&page.text, at);
    let known = page.syntax.within(&range).first().filter(|t| t.range.start <= range.start)?;
    let named = matches!(known.kind, Kind::Name | Kind::Call | Kind::Type | Kind::Constant);
    (named && !range.is_empty()).then_some(range)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::text::{Caret, Carets};

    fn at(text: &str) -> (Page, usize) {
        let at = text.find('|').unwrap();
        let mut page = Page::new("a.ino", &text.replace('|', ""));
        page.select(Carets::one(Caret::at(at)));
        (page, at)
    }

    fn names(assist: &Assist) -> Vec<&str> {
        let list = assist.list.as_ref().unwrap();
        list.shown.iter().map(|i| list.items[*i].name.as_str()).collect()
    }

    #[test]
    fn letters_in_order_fit_and_the_start_counts_most() {
        assert!(fit("digitalWrite", "digi") > fit("digitalWrite", "dw"));
        assert!(fit("digitalWrite", "dW") > fit("handwritten", "dw"));
        assert!(fit("ledPin", "led") > fit("toggled", "led"));
        assert_eq!(fit("delay", "yd"), None);
        assert_eq!(fit("delay", ""), Some(0));
    }

    #[test]
    fn known_names_come_from_the_sketch_and_arduino() {
        let (page, place) = at("int digits = 1;\nvoid loop() { dig| }");
        let mut assist = Assist::default();
        assist.open(&page, &["void digest();"], place);
        assert_eq!(names(&assist)[..3], ["digits", "digest", "digitalRead"]);
        assert!(assist.step(-1) && assist.step(1) && assist.step(1));
        // An answer from the code helper comes later and does not move the choice.
        let item = Item { name: "digitalWrite".into(), note: "void".into(), ..Item::default() };
        assist.found(&page, place - 3, vec![item], true);
        let Some(Taken::Name(item, range)) = assist.take(&page) else { panic!() };
        assert_eq!((item.name.as_str(), range), ("digest", place - 3..place));
        assert!(!assist.is_open());
    }

    #[test]
    fn the_code_helper_is_asked_again_when_its_answer_may_miss_something() {
        let (page, place) = at("Serial.pr|");
        let start = place - 2;
        let mut assist = Assist::default();
        assist.open(&page, &[], place);
        let item = |name: &str| Item { name: name.into(), ..Item::default() };
        assert_eq!(assist.wants_more(&page), None);
        assist.found(&page, start, vec![item("print")], true);
        let (more, _) = at("Serial.pri|");
        assert_eq!(assist.wants_more(&more), None, "all of them are here");
        let (less, _) = at("Serial.p|");
        assert_eq!((assist.wants_more(&less), assist.wants_more(&less)), (Some(start), None));
        assist.found(&less, start, vec![item("print")], false);
        assert_eq!(assist.wants_more(&page), Some(start), "some were left out");
    }

    #[test]
    fn fixes_are_offered_until_something_changes() {
        let (page, place) = at("int a|");
        let fix = |title: &str| Fix { title: title.into(), edits: Default::default() };
        let mut assist = Assist::default();
        assist.offer(place, vec![fix("one"), fix("two")]);
        assert!(assist.has_list() && assist.step(1));
        assert_eq!((assist.wants_more(&page), assist.take(&page)), (None, Some(Taken::Fix(fix("two")))));
        assist.offer(place, vec![fix("one")]);
        assist.filter(&page);
        assert!(!assist.is_open());
    }

    #[test]
    fn members_wait_for_the_code_helper_and_a_full_name_closes_the_list() {
        let (page, place) = at("Serial.|");
        let mut assist = Assist::default();
        assist.open(&page, &[], place);
        assert!(!assist.has_list() && !assist.step(1));
        assist.found(&page, place, vec![Item { name: "begin".into(), ..Item::default() }], true);
        assert_eq!(names(&assist), ["begin"]);
        let (page, _) = at("Serial.begin|");
        assist.filter(&page);
        assert!(!assist.has_list());
        let (page, _) = at("Serial.begin(|");
        assist.filter(&page);
        assert!(!assist.is_open());
        let (page, at) = at("int count|er = 1; // word");
        assert_eq!(name_at(&page, at), Some(4..11));
        assert_eq!(name_at(&page, 1), None);
        assert_eq!(name_at(&page, page.text.len()), None);
    }
}
