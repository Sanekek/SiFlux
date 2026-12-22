//! The Libraries side panel: this project's libraries, then the catalog. A row opens in place.
use super::{
    Catalog, Version, date, folded,
    net::{self, Fetched, Pick, Transfer},
    signature,
};
use crate::{
    App, Dialog,
    libraries::{self, Action, Imported, Library, Status, size},
    shell::{LIBRARIES, item, separator},
    theme::*,
};
use eframe::egui::*;
use embedded_lab::library as engine;
use std::{
    collections::BTreeSet,
    sync::{Arc, atomic::Ordering},
    thread::JoinHandle,
    time::Duration,
};

mod details;
mod widgets;
use widgets::*;

const ROW: f32 = 50.;
const HEAD: f32 = 28.;
const SECTION_GAP: f32 = 8.;
const BAR: f32 = 44.;
const FOOT: f32 = 30.;
/// One line of the facts under an open library.
const LINE: f32 = 20.;
/// Space for the first download's explanation.
const WELCOME: f32 = 300.;
/// Row descriptions and drawer summaries step back so library names stand out.
const DIM: Color32 = rgb(0x7f828a);
const VERSION: Color32 = rgb(0x8b909a);
const OPEN: Color32 = rgb(0x1b1c1f);
const OPEN_ROW: Color32 = rgb(0x282a2f);
const BODY_INK: Color32 = rgb(0xc9ccd2);
const HAIR: Color32 = rgb(0x222327);
const DIVIDER: Color32 = rgb(0x25272b);
const QUIET_BORDER: Color32 = rgb(0x32343a);
const SNIPPET_BORDER: Color32 = rgb(0x282a2f);
const AMBER_BG: Color32 = rgb(0x2a241b);
const AMBER_BORDER: Color32 = rgb(0x66543d);
/// Arduino's library categories that say something about a library.
const TOPICS: [&str; 8] = [
    "Communication",
    "Sensors",
    "Device Control",
    "Display",
    "Signal Input/Output",
    "Data Processing",
    "Timing",
    "Data Storage",
];

struct Job<T> {
    handle: JoinHandle<Result<T, String>>,
    transfer: Arc<Transfer>,
}

impl<T: Send + 'static> Job<T> {
    fn start(ctx: &Context, work: impl FnOnce(&Transfer) -> crate::Result<T> + Send + 'static) -> Self {
        let transfer = Arc::new(Transfer::default());
        let (shared, ctx) = (transfer.clone(), ctx.clone());
        let handle = std::thread::spawn(move || {
            let result = work(&shared).map_err(|e| e.to_string());
            ctx.request_repaint();
            result
        });
        Self { handle, transfer }
    }
    fn finish(self) -> Result<T, String> {
        self.handle.join().unwrap_or_else(|_| Err("The download stopped unexpectedly".into()))
    }
}

impl<T> Job<T> {
    fn received(&self) -> usize {
        self.transfer.received.load(Ordering::Relaxed) as usize
    }
    fn stop(&self) {
        self.transfer.stop.store(true, Ordering::Relaxed);
    }
}

struct Download {
    /// The library that was chosen, without the ones it needs.
    name: String,
    job: Job<Fetched>,
    label: String,
    total: usize,
}

/// A catalog, and its bytes to save if it was just downloaded.
type Opened = (Catalog, Option<Vec<u8>>);

/// Results for one query, topic, board, catalog and set of project libraries.
#[derive(Default)]
struct Hits {
    key: (String, &'static str, &'static str, u64, Vec<String>),
    rows: Vec<usize>,
}

/// A row: a catalog library, a project library or both.
#[derive(Clone)]
struct Item {
    name: String,
    entry: Option<usize>,
    dir: Option<String>,
}

/// Where the open row should end up once its height is known.
#[derive(Clone, Copy)]
enum Reveal {
    /// This far below the top of the list, where it was clicked.
    Keep(f32),
    /// Anywhere in view.
    Show,
}

/// The open catalog, its search and any download in progress.
#[derive(Default)]
pub struct Pane {
    data: Option<Arc<Catalog>>,
    /// The saved catalog was looked for already.
    checked: bool,
    /// Reading the saved index, or downloading it when true.
    index: Option<(Job<Opened>, bool)>,
    download: Option<Download>,
    error: String,
    query: String,
    /// One of `TOPICS`, or empty for all.
    topic: &'static str,
    hits: Hits,
    /// Name of the open library.
    selected: Option<String>,
    release: usize,
    /// Leave out the libraries the open one needs.
    alone: bool,
    /// Parts of the open library shown in full.
    more: BTreeSet<&'static str>,
    /// Last header copied from the open library, for quiet inline feedback.
    copied: Option<String>,
    /// Height of the open library's details, or 0 until measured.
    body: f32,
    reveal: Option<Reveal>,
    /// Start new results at the best one.
    rewind: bool,
    focus: bool,
}

impl Pane {
    /// Stop adding libraries, for example because another project was opened.
    pub fn cancel(&mut self) {
        if let Some(download) = self.download.take() {
            download.job.stop();
        }
    }
    fn select(&mut self, name: &str, reveal: Reveal) {
        self.selected = Some(name.to_owned());
        self.release = self.newest(name);
        self.alone = false;
        self.more.clear();
        self.copied = None;
        self.body = 0.;
        self.reveal = Some(reveal);
    }
    fn newest(&self, name: &str) -> usize {
        self.data.as_ref().and_then(|c| Some(c.entries[c.find(name)?].newest())).unwrap_or(0)
    }
    #[cfg(test)]
    pub fn load(&mut self, catalog: Catalog) {
        (self.data, self.checked) = (Some(Arc::new(catalog)), true);
    }
}

/// What the chosen release means for this project.
#[derive(Debug, PartialEq)]
enum State {
    Absent,
    /// Already here in this version.
    Present,
    /// Here in this version, but without its original.
    Restore,
    /// Here in another version, unedited.
    Other(String),
    /// Here in another version, with edits.
    Edited(String),
}

fn architecture(board: &str) -> &'static str {
    match embedded_lab::desktop::board_profiles().find(|b| b.id == board) {
        Some(b) if b.family == "ESP32" => "esp32",
        _ => "avr",
    }
}

/// Only plain web addresses are opened.
fn website(url: &str) -> Option<&str> {
    let rest = url.strip_prefix("https://").or_else(|| url.strip_prefix("http://"))?;
    let safe =
        !rest.is_empty() && !rest.starts_with('/') && !url.chars().any(|c| c.is_control() || c.is_whitespace());
    safe.then(|| {
        rest.strip_prefix("www.").unwrap_or(rest).split(['?', '#']).next().unwrap_or(rest).trim_end_matches('/')
    })
}

impl App {
    /// Show the Libraries panel, with the project library in folder `dir` open if given.
    pub(crate) fn open_libraries(&mut self, dir: Option<&str>) {
        self.panes.layout.left = true;
        self.panes.section = LIBRARIES;
        self.catalog.focus = true;
        if let Some(name) = dir.and_then(|d| self.project.library(d)).map(|l| l.name.clone()) {
            self.catalog.query.clear();
            self.catalog.topic = "";
            self.catalog.select(&name, Reveal::Show);
        }
    }

    pub(crate) fn poll_catalog(&mut self, ctx: &Context) {
        let pane = &mut self.catalog;
        if pane.index.as_ref().is_some_and(|(job, _)| job.handle.is_finished()) {
            let (job, _) = pane.index.take().expect("finished job");
            match job.finish() {
                Ok((catalog, bytes)) => {
                    pane.data = Some(Arc::new(catalog));
                    // Releases may have moved.
                    pane.release = pane.selected.as_ref().map_or(0, |name| pane.newest(name));
                    pane.error.clear();
                    if let Some(bytes) = bytes
                        && let Err(e) = self.book.save_catalog(&bytes)
                    {
                        self.notice = format!("The catalog works now but could not be saved. {e}");
                    }
                }
                Err(e) if e == "Stopped" => {}
                Err(e) => pane.error = e,
            }
        }
        // A question waits until the user has closed whatever is open.
        if self.dialog.is_none() && self.catalog.download.as_ref().is_some_and(|d| d.job.handle.is_finished()) {
            let download = self.catalog.download.take().expect("finished job");
            match download.job.finish() {
                Ok(fetched) if fetched.questions.is_empty() => self.install_download(fetched.imported),
                Ok(fetched) => self.dialog = Some(Dialog::ConfirmDownload(fetched)),
                Err(e) if e == "Stopped" => {}
                Err(e) => self.notice = format!("Could not add the library. {e}"),
            }
        }
        if self.catalog.index.is_some() || self.catalog.download.is_some() {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
    }

    pub(crate) fn install_download(&mut self, imported: Vec<Imported>) {
        let name = imported.first().map(|i| i.library.name.clone());
        if let Err(e) = self.install_libraries(imported, true) {
            self.notice = format!("Could not add the library. {e}");
        } else if self.catalog.selected == name && self.catalog.selected.is_some() {
            // It may have moved up to the project's own.
            self.catalog.reveal = Some(Reveal::Show);
        }
    }

    fn refresh_catalog(&mut self, ctx: &Context) {
        let newer_than = self.catalog.data.as_ref().map_or(0, |c| c.signed);
        self.catalog.error.clear();
        let job = Job::start(ctx, move |t| {
            let (catalog, bytes) = net::index(net::HOST, signature::ARDUINO, newer_than, t)?;
            Ok((catalog, Some(bytes)))
        });
        self.catalog.index = Some((job, true));
    }

    /// Read the catalog saved by an earlier download. Never uses the network.
    fn load_catalog(&mut self, ctx: &Context) {
        if std::mem::replace(&mut self.catalog.checked, true) {
            return;
        }
        match self.book.catalog() {
            Ok(None) => {}
            Ok(Some(bytes)) => {
                self.catalog.index = Some((Job::start(ctx, move |_| Ok((net::saved(&bytes)?, None))), false));
            }
            Err(e) => self.catalog.error = e.to_string(),
        }
    }

    fn in_project(&self, name: &str) -> Option<&Library> {
        if self.project.libraries.is_empty() {
            return None;
        }
        let dir = engine::dir_for(name);
        self.project.libraries.iter().find(|l| l.name == name || l.dir == dir)
    }

    fn library_state(&self, name: &str, version: &str) -> State {
        let Some(library) = self.in_project(name) else { return State::Absent };
        // The index writes 2.8.0 where a library may call itself 2.8.
        let same = Version::parse(&library.version) == Version::parse(version);
        match (same, &library.original, &library.edited) {
            (true, None, _) => State::Restore,
            (true, Some(_), _) => State::Present,
            (false, _, Some(_)) => State::Edited(library.version.clone()),
            (false, _, None) => State::Other(library.version.clone()),
        }
    }

    /// Buttons beside the panel's title: add from a folder or an archive.
    pub(crate) fn library_heading(&mut self, ui: &mut Ui, heading: Rect) {
        let at = heading.right_center() - vec2(21., 0.);
        let hint = "Add a library from a folder or .zip";
        let (add, color) = icon(ui, at, "library-sources", hint, false);
        cross(ui.painter(), at, vec2(5., 0.), Stroke::new(1.4_f32, color));
        let mut action = None;
        Popup::menu(&add).frame(Frame::menu(ui.style())).width(230.).show(|ui| {
            action = libraries::add_menu(ui, !self.libraries.busy(), false);
        });
        if let Some(action) = action {
            action(self, ui.ctx());
        }
    }

    pub(crate) fn library_panel(&mut self, ui: &mut Ui, area: Rect) {
        self.load_catalog(ui.ctx());
        let catalog = self.catalog.data.clone();
        let (bar, rest) = area.split_top_bottom_at_y(area.top() + BAR);
        let (list, foot) = rest.split_top_bottom_at_y(rest.bottom() - FOOT);
        ui.painter().rect_filled(list, 0., FIELD);
        let step = self.library_search(ui, bar, catalog.as_deref());
        self.catalog_search(catalog.as_deref());
        self.library_list(ui, list, catalog.as_ref(), step);
        self.library_footer(ui, foot, catalog.as_deref());
    }

    /// The search field and topic filter. Returns how far the arrow keys move, and whether Enter was pressed.
    fn library_search(&mut self, ui: &mut Ui, bar: Rect, catalog: Option<&Catalog>) -> (isize, bool) {
        ui.painter().hline(bar.x_range(), bar.bottom() - 0.5, SEP);
        let filter = pos2(bar.right() - 21., bar.center().y);
        let field = Rect::from_min_max(bar.min + vec2(8., 8.), pos2(filter.x - 19., bar.bottom() - 8.));
        let mut query = std::mem::take(&mut self.catalog.query);
        let res = search_field(
            &mut pane(ui, field, "library-field"),
            Id::new("library-search"),
            &mut query,
            "Search libraries",
            field.size(),
            TEAL,
        );
        self.catalog.query = query;
        if std::mem::take(&mut self.catalog.focus) {
            res.request_focus();
        }
        if res.changed() {
            self.catalog.rewind = true;
            self.catalog.selected = None;
        }
        let enter = res.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
        if enter {
            res.request_focus();
        }
        let step = if res.has_focus() {
            ui.input_mut(|i| {
                i.count_and_consume_key(Modifiers::NONE, Key::ArrowDown) as isize
                    - i.count_and_consume_key(Modifiers::NONE, Key::ArrowUp) as isize
            })
        } else {
            0
        };
        let topic = self.catalog.topic;
        let hint = if topic.is_empty() { "Filter by topic" } else { topic };
        let (button, color) = icon(ui, filter, "library-topic", hint, !topic.is_empty());
        for (y, half) in [(-4., 6.5), (0., 4.), (4., 1.5)] {
            let c = filter + vec2(0., y);
            ui.painter().hline(c.x - half..=c.x + half, c.y, Stroke::new(1.5_f32, color));
        }
        let mut chosen = None;
        Popup::menu(&button).frame(Frame::menu(ui.style())).width(236.).show(|ui| {
            ui.spacing_mut().item_spacing.y = 0.;
            if chat_menu_row(ui, "All topics", None, None, topic.is_empty(), true, false).clicked() {
                chosen = Some("");
            }
            for name in TOPICS {
                let count = catalog.map_or(0, |c| c.entries.iter().filter(|e| e.category == name).count());
                let meta = count.to_string();
                if chat_menu_row(ui, name, Some((&meta, MUTED)), None, topic == name, count > 0, false).clicked() {
                    chosen = Some(name);
                }
            }
            if chosen.is_some() {
                ui.close();
            }
        });
        if let Some(chosen) = chosen {
            self.catalog.topic = chosen;
            self.catalog.rewind = true;
            self.catalog.selected = None;
        }
        (step, enter)
    }

    /// Search again when anything the results depend on changed.
    fn catalog_search(&mut self, catalog: Option<&Catalog>) {
        let Some(catalog) = catalog else { return };
        let key = (
            self.catalog.query.trim().to_owned(),
            self.catalog.topic,
            architecture(&self.board),
            catalog.signed,
            self.project.libraries.iter().map(|l| l.name.clone()).collect(),
        );
        if self.catalog.hits.key != key {
            let mut rows = catalog.search(&key.0, key.1, key.2);
            if key.0.is_empty() && key.1.is_empty() {
                // Already listed above.
                rows.retain(|&i| self.in_project(&catalog.entries[i].name).is_none());
            }
            self.catalog.hits = Hits { key, rows };
        }
    }

    /// Project libraries to list above the catalog: all while browsing, and while searching the ones the
    /// catalog does not have, since the rest are among the results.
    fn library_items(&self, catalog: Option<&Catalog>) -> Vec<Item> {
        let query = folded(&self.catalog.query);
        let browsing = query.trim().is_empty() && self.catalog.topic.is_empty();
        self.project
            .libraries
            .iter()
            .map(|l| Item {
                name: l.name.clone(),
                entry: catalog.and_then(|c| c.find(&l.name)),
                dir: Some(l.dir.clone()),
            })
            .filter(|item| {
                let name = folded(&item.name);
                browsing
                    || self.catalog.topic.is_empty()
                        && item.entry.is_none()
                        && query.split_whitespace().all(|w| name.contains(w.strip_suffix(".h").unwrap_or(w)))
            })
            .collect()
    }

    fn library_list(&mut self, ui: &mut Ui, area: Rect, catalog: Option<&Arc<Catalog>>, keys: (isize, bool)) {
        let mine = self.library_items(catalog.map(AsRef::as_ref));
        let rows = std::mem::take(&mut self.catalog.hits.rows);
        let count = mine.len() + rows.len();
        let item = |app: &Self, i: usize| match (mine.get(i), catalog) {
            (None, Some(catalog)) => {
                let entry = rows[i - mine.len()];
                let name = catalog.entries[entry].name.clone();
                Item { dir: app.in_project(&name).map(|l| l.dir.clone()), name, entry: Some(entry) }
            }
            (own, _) => own.cloned().expect("only project rows without a catalog"),
        };
        let find = |name: &str| {
            let entry = catalog.and_then(|c| c.find(name));
            mine.iter()
                .position(|m| m.name == name)
                .or_else(|| rows.iter().position(|&r| Some(r) == entry).map(|at| at + mine.len()))
        };
        let mut open = self.catalog.selected.as_deref().and_then(find);
        // Arrow keys open the next row. Enter opens the first one, then adds the open one.
        let (step, enter) = keys;
        if count > 0 && (step != 0 || enter && open.is_none()) {
            let next = open.map_or(0, |at| at.saturating_add_signed(step).min(count - 1));
            if open != Some(next) {
                self.catalog.select(&item(self, next).name, Reveal::Show);
                open = Some(next);
            }
        } else if enter
            && let (Some(at), Some(catalog)) = (open, catalog)
            && let Some(entry) = item(self, at).entry
        {
            let (release, alone) = (self.catalog.release, self.catalog.alone);
            self.start_download(ui.ctx(), catalog, entry, release, alone);
        }

        let body = if open.is_some() { self.catalog.body } else { 0. };
        let first = if mine.is_empty() { 0. } else { HEAD };
        let gap = if mine.is_empty() || catalog.is_none() { 0. } else { SECTION_GAP };
        let hits = first + mine.len() as f32 * ROW + gap + HEAD;
        let after = |i: usize| if open.is_some_and(|at| at < i) { body } else { 0. };
        let top = |i: usize| {
            let start = if i < mine.len() { first } else { hits - mine.len() as f32 * ROW };
            start + i as f32 * ROW + after(i)
        };
        let end = match catalog {
            Some(_) => hits + rows.len().max(1) as f32 * ROW + body,
            None => hits - HEAD - gap + body + WELCOME,
        };
        let mut inner = pane(ui, area, "library-list");
        let mut scroll = ScrollArea::vertical().id_salt("library-panel-rows").auto_shrink([false, false]);
        if let Some(at) = open
            && body > 0.
            && let Some(reveal) = self.catalog.reveal.take()
        {
            let id = inner.make_persistent_id(Id::new("library-panel-rows"));
            let now = scroll_area::State::load(inner.ctx(), id).map_or(0., |s| s.offset.y);
            let row = top(at);
            let from = if let Reveal::Keep(y) = reveal { row - y } else { now };
            // Show as much of the open library as fits, but never lose its name.
            let offset = from.max(row + ROW + body - area.height()).min(row).max(0.);
            scroll = scroll.vertical_scroll_offset(offset);
        }
        if std::mem::take(&mut self.catalog.rewind) {
            scroll = scroll.vertical_scroll_offset(0.);
        }
        let mut action: Option<Action> = None;
        scroll.show_viewport(&mut inner, |ui, view| {
            ui.set_width(ui.available_width());
            ui.set_height(end);
            let origin = ui.max_rect().min;
            let width = ui.max_rect().width();
            let place = |y: f32, h: f32| Rect::from_min_size(origin + vec2(0., y), vec2(width, h));
            let heading = |ui: &Ui, y: f32, label: &str, note: &str| {
                let r = place(y, HEAD);
                text(ui.painter(), r.left_center() + vec2(14., 0.), Align2::LEFT_CENTER, label, 11., DIM);
                text(ui.painter(), r.right_center() - vec2(12., 0.), Align2::RIGHT_CENTER, note, 11., TEAL);
            };
            if !mine.is_empty() {
                let updates = mine.iter().filter(|m| self.library_update(m, catalog.map(AsRef::as_ref)).is_some());
                let note = match updates.count() {
                    0 => String::new(),
                    1 => "1 update".into(),
                    n => format!("{n} updates"),
                };
                heading(ui, 0., &format!("In this project · {}", mine.len()), &note);
            }
            if catalog.is_some() {
                let topic = self.catalog.topic;
                let (label, note) = match (self.catalog.query.trim().is_empty(), rows.len()) {
                    (true, _) if topic.is_empty() => ("Most used".to_owned(), ""),
                    (true, n) => (format!("{topic} · {n}"), ""),
                    (false, 1) => ("1 result".into(), topic),
                    (false, n) => (format!("{n} results"), topic),
                };
                let y = hits - HEAD + after(mine.len());
                if gap > 0. {
                    ui.painter().hline(origin.x..=origin.x + width, origin.y + y - 2.5, Stroke::new(1_f32, HAIR));
                }
                heading(ui, y, &label, note);
                if rows.is_empty() {
                    let at = place(y + HEAD, ROW).left_center() + vec2(14., 0.);
                    let note = match topic {
                        "" => "No library matches. Try fewer words.".to_owned(),
                        topic => format!("No match in {topic}. Try all topics."),
                    };
                    text(ui.painter(), at, Align2::LEFT_CENTER, &note, 12., MUTED);
                }
            }
            // Only rows in view. The open row's height shifts the ones after it, so allow for it both ways.
            let near = |y: f32| ((y - hits).max(0.) / ROW) as usize + mine.len();
            let shown = near(view.min.y - body)..(near(view.max.y) + 1).min(count);
            for i in (0..mine.len()).chain(shown) {
                let rect = place(top(i), ROW);
                if !ui.is_rect_visible(rect) {
                    continue;
                }
                let item = item(self, i);
                if self.library_row(ui, rect, &item, catalog, (open == Some(i), i < mine.len())) {
                    if open == Some(i) {
                        self.catalog.selected = None;
                    } else {
                        self.catalog.select(&item.name, Reveal::Keep(rect.top() - area.top()));
                    }
                    ui.ctx().request_repaint();
                }
            }
            if let Some(at) = open
                && self.catalog.selected.is_some()
            {
                let rect = place(top(at) + ROW, body);
                if body == 0. || ui.is_rect_visible(rect) {
                    let back = ui.painter().add(Shape::Noop);
                    let inside = Rect::from_min_size(rect.min + vec2(14., 10.), vec2(width - 26., 10_000.));
                    let mut details = ui.new_child(UiBuilder::new().id_salt("details").max_rect(inside));
                    let item = item(self, at);
                    action = self.library_details(&mut details, catalog, &item);
                    let height = details.min_rect().height().ceil() + 24.;
                    let full = place(top(at) + ROW, height);
                    ui.painter().set(back, Shape::rect_filled(full, 0., OPEN));
                    ui.painter().hline(full.x_range(), full.bottom() - 0.5, SEP);
                    if height != self.catalog.body && self.catalog.selected.as_ref() == Some(&item.name) {
                        // Lay out again with the real height before anything is shown.
                        self.catalog.body = height;
                        ui.ctx().request_discard("library details resized");
                        ui.ctx().request_repaint();
                    }
                }
            }
            if catalog.is_none() {
                let rect = place(end - WELCOME, WELCOME).shrink2(vec2(14., 16.));
                self.library_welcome(&mut ui.new_child(UiBuilder::new().id_salt("welcome").max_rect(rect)));
            }
        });
        self.catalog.hits.rows = rows;
        if let Some(action) = action {
            action(self, ui.ctx());
        }
    }

    /// The version an unedited or edited project library could move up to.
    fn library_update<'a>(&self, item: &Item, catalog: Option<&'a Catalog>) -> Option<&'a str> {
        let library = self.project.library(item.dir.as_deref()?)?;
        let entry = &catalog?.entries[item.entry?];
        let newest = &entry.releases[entry.newest()].version;
        (Version::parse(&library.version) < Version::parse(newest)).then_some(newest)
    }

    /// Draw one row, `listed` under the project heading or not. True when it was clicked.
    fn library_row(
        &mut self,
        ui: &mut Ui,
        rect: Rect,
        item: &Item,
        catalog: Option<&Arc<Catalog>>,
        (open, listed): (bool, bool),
    ) -> bool {
        let res = ui.interact(rect, ui.id().with(("library", &item.name)), Sense::click());
        res.widget_info(|| WidgetInfo::selected(WidgetType::SelectableLabel, true, open, &item.name));
        let hot = ui.rect_contains_pointer(rect) || res.has_focus();
        let p = ui.painter().clone();
        if open || hot {
            p.rect_filled(rect, 0., if open { OPEN_ROW } else { rgb(0x242629) });
        }
        if !open {
            p.hline(rect.x_range(), rect.bottom() - 0.5, Stroke::new(1_f32, HAIR));
        }
        if open {
            p.rect_filled(Rect::from_min_size(rect.min, vec2(2., rect.height())), 0., TEAL);
        }
        let entry = catalog.zip(item.entry).map(|(c, e)| &c.entries[e]);
        let library = item.dir.as_deref().and_then(|dir| self.project.library(dir));
        let update = self.library_update(item, catalog.map(AsRef::as_ref));
        let architecture = architecture(&self.board);
        let dim = if open { rgb(0x9a9da5) } else { DIM };
        let (tag, tag_color) = match (library, update, entry) {
            (Some(l), Some(new), _) => (format!("{} → {new}", l.version), TEAL),
            (Some(l), None, _) => (l.version.clone(), VERSION),
            (None, _, Some(e)) if e.retired => ("retired".into(), AMBER),
            (None, _, Some(e)) if !e.supports(architecture) => (format!("not for {architecture}"), AMBER),
            (None, _, Some(e)) => (e.releases[e.newest()].version.clone(), VERSION),
            _ => (String::new(), VERSION),
        };
        let own_prop = |key: &str| {
            let props = engine::properties(library?.files()?.get("library.properties")?);
            props.get(key).map(|s| super::prose(s))
        };
        let open_byline = || -> Option<String> {
            let (author, category) = match entry {
                Some(e) => (e.author.clone(), e.category.clone()),
                None => {
                    let a = own_prop("author")
                        .unwrap_or_default()
                        .split('<')
                        .next()
                        .unwrap_or_default()
                        .trim()
                        .to_owned();
                    (a, own_prop("category").unwrap_or_default())
                }
            };
            let edited = matches!(library.map(Library::status), Some(Status::Edited(_) | Status::EditedUnknown));
            let mut parts = Vec::new();
            if !author.is_empty() {
                parts.push(author);
            }
            if !category.is_empty() {
                parts.push(category);
            }
            if edited {
                parts.push("Editable copy".into());
            }
            (!parts.is_empty()).then(|| parts.join(" · "))
        };
        let (about, about_color) = if open && let Some(byline) = open_byline() {
            (byline, dim)
        } else {
            match (library.map(Library::status), entry) {
                (Some(Status::Edited(0)), _) => ("Editable".to_owned(), TEAL),
                (Some(Status::Edited(1)), _) => ("Edited · 1 file".into(), AMBER),
                (Some(Status::Edited(n)), _) => (format!("Edited · {n} files"), AMBER),
                (Some(Status::EditedUnknown), _) => ("Edited".into(), AMBER),
                (Some(Status::Missing), _) => ("Original missing".into(), AMBER),
                (Some(Status::Original), _) if update.is_some() => ("Update available".into(), dim),
                // The heading above already says so.
                (Some(Status::Original), _) if listed => {
                    (entry.map(|e| e.sentence.clone()).or_else(|| own_prop("sentence")).unwrap_or_default(), dim)
                }
                (Some(Status::Original), _) => ("In this project".into(), dim),
                (None, Some(e)) if e.sentence.is_empty() => (e.author.clone(), dim),
                (None, Some(e)) => (e.sentence.clone(), dim),
                (None, None) => (String::new(), dim),
            }
        };
        let addable = library.is_none() && entry.is_some() && !open && self.catalog.download.is_none();
        let plus = Rect::from_center_size(rect.right_center() - vec2(23., 0.), Vec2::splat(26.));
        let quick = (addable && hot).then(|| ui.interact(plus, res.id.with("add"), Sense::click()));
        let small = FontId::monospace(11.);
        let room = if quick.is_some() { 38. } else { 0. };
        let used = if quick.is_some() {
            room - 12.
        } else {
            let tag = fit_label(&p, &tag, &small, rect.width() * 0.45);
            let at = pos2(rect.right() - 12., rect.top() + 17.);
            p.text(at, Align2::RIGHT_CENTER, tag, small, tag_color).width()
        };
        let name_x = if listed {
            let dot_color = match library.map(Library::status) {
                Some(Status::Edited(_) | Status::EditedUnknown | Status::Missing) => AMBER,
                _ => TEAL,
            };
            p.circle_filled(rect.min + vec2(17., 17.), 3., dot_color);
            26.
        } else {
            14.
        };
        let name_font = FontId::monospace(14.5);
        let name = fit_label(&p, &item.name, &name_font, (rect.width() - used - name_x - 22.).max(24.));
        text(
            &p,
            rect.min + vec2(name_x, 17.),
            Align2::LEFT_CENTER,
            &name,
            14.5,
            if open { Color32::WHITE } else { INK },
        );
        let about = fit_label(&p, &about, &FontId::monospace(11.5), (rect.width() - 26. - room).max(20.));
        text(&p, rect.min + vec2(14., 36.), Align2::LEFT_CENTER, &about, 11.5, about_color);
        if let (Some(quick), Some(catalog), Some(entry)) = (quick, catalog, item.entry) {
            let release = catalog.entries[entry].newest();
            quick.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, format!("Add {}", item.name)));
            let (fill, stroke, color) = ChatBtnStyle::Primary.colors(quick.hovered(), false, true);
            p.rect(plus, 2., fill, stroke, StrokeKind::Inside);
            cross(&p, plus.center(), vec2(5., 0.), Stroke::new(1.5_f32, color));
            let quick = quick.on_hover_cursor(CursorIcon::PointingHand).on_hover_ui(|ui| {
                let picks = self.library_picks(catalog, entry, release, false);
                let more = match picks.len() - 1 {
                    0 => String::new(),
                    n => format!(" and {n} it needs"),
                };
                let label = net::Pick::new(&catalog.entries[entry], release).label;
                ui.label(format!("Add {label}{more} · {}", size(total(catalog, &picks))));
            });
            if quick.clicked() {
                self.start_download(ui.ctx(), catalog, entry, release, false);
                return false;
            }
        }
        res.clicked()
    }

    /// Releases to download for one choice, the chosen one first.
    fn library_picks(&self, catalog: &Catalog, entry: usize, release: usize, alone: bool) -> Vec<(usize, usize)> {
        let present: Vec<_> = self.project.libraries.iter().map(|l| (l.name.clone(), l.version.clone())).collect();
        let mut picks = catalog.plan(entry, release, &present).picks;
        let e = &catalog.entries[entry];
        // Restoring brings back exactly what was there, without anything new.
        if alone || self.library_state(&e.name, &e.releases[release].version) == State::Restore {
            picks.truncate(1);
        }
        picks
    }

    fn start_download(&mut self, ctx: &Context, catalog: &Catalog, entry: usize, release: usize, alone: bool) {
        let e = &catalog.entries[entry];
        let state = self.library_state(&e.name, &e.releases[release].version);
        if self.catalog.download.is_some() || matches!(state, State::Present | State::Edited(_)) {
            return;
        }
        let picks = self.library_picks(catalog, entry, release, alone);
        let total = total(catalog, &picks);
        let picks: Vec<_> = picks.iter().map(|&(e, r)| Pick::new(&catalog.entries[e], r)).collect();
        let label = match picks.len() - 1 {
            0 => picks[0].label.clone(),
            n => format!("{} and {n} more", picks[0].label),
        };
        let job = Job::start(ctx, move |t| net::libraries(net::HOST, &picks, t));
        self.catalog.download = Some(Download { name: e.name.clone(), job, label, total });
    }

    /// Shown until the first download: what it is, where it comes from and one button.
    fn library_welcome(&mut self, ui: &mut Ui) {
        ui.set_width(ui.available_width());
        if let Some((job, downloading)) = &self.catalog.index {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(if *downloading {
                    format!("Downloading… {}", size(job.received()))
                } else {
                    "Opening the catalog…".into()
                });
            });
            return;
        }
        ui.label("Arduino library catalog");
        let about = "Search more than 10,000 libraries and add them to this project only. SiFlux downloads Arduino’s signed list, about 6 MB, from downloads.arduino.cc. It goes online only when you download or refresh the list, or add a library.";
        ui.add(Label::new(RichText::new(about).size(12.).color(MUTED)).wrap());
        if !self.catalog.error.is_empty() {
            ui.add(Label::new(RichText::new(&self.catalog.error).size(12.).color(AMBER)).wrap());
        }
        ui.add_space(4.);
        if chat_button(ui, "Download catalog", ChatBtnStyle::Primary, true, 29., None, false, None).clicked() {
            self.refresh_catalog(&ui.ctx().clone());
        }
    }

    /// Progress of a download, a failed refresh, or how current the catalog is.
    fn library_footer(&mut self, ui: &mut Ui, foot: Rect, catalog: Option<&Catalog>) {
        let p = ui.painter().clone();
        p.hline(foot.x_range(), foot.top() + 0.5, SEP);
        let at = pos2(foot.right() - 19., foot.center().y);
        let room = foot.width() - 52.;
        let show = |notes: &[String], color: Color32| {
            let font = FontId::monospace(11.);
            let fits = |n: &&String| p.layout_no_wrap((*n).clone(), font.clone(), color).size().x <= room;
            let note = notes.iter().find(fits).cloned();
            let note = note.unwrap_or_else(|| fit_label(&p, notes.last().map_or("", |n| n), &font, room));
            p.text(foot.left_center() + vec2(14., 0.), Align2::LEFT_CENTER, note, font, color)
        };
        if let Some(download) = &self.catalog.download {
            let received = download.job.received();
            let share = (received as f32 / download.total.max(1) as f32).min(1.);
            let bar = Rect::from_min_size(foot.min, vec2(foot.width() * share, 2.));
            p.rect_filled(bar, 0., TEAL);
            show(&[format!("{:.0}% · {}", share * 100., download.label)], INK);
        } else if let Some((job, true)) = &self.catalog.index {
            show(&[format!("Downloading the list… {}", size(job.received()))], INK);
        } else if !self.catalog.error.is_empty() && catalog.is_some() {
            let r = show(&[self.catalog.error.clone(), "Refresh failed".into()], AMBER);
            ui.interact(r, ui.id().with("library-error"), Sense::hover()).on_hover_text(&self.catalog.error);
        } else if let Some(catalog) = catalog {
            let date = date(catalog.signed);
            show(&[format!("{} libraries · {date}", catalog.entries.len()), date], MUTED);
        }
        if self.catalog.download.is_some() || matches!(self.catalog.index, Some((_, true))) {
            let (res, color) = icon(ui, at, "library-cancel", "Cancel", false);
            cross(ui.painter(), at, vec2(4., 4.), Stroke::new(1.4_f32, color));
            if res.clicked() {
                self.catalog.cancel();
                if let Some((job, _)) = &self.catalog.index {
                    job.stop();
                }
            }
        } else if catalog.is_some() {
            let (res, color) = icon(ui, at, "library-refresh", "Download Arduino’s current list", false);
            paint_chat_icon(ui.painter(), at, ChatIcon::Refresh, color);
            if res.clicked() {
                self.refresh_catalog(&ui.ctx().clone());
            }
        }
    }
}

fn total(catalog: &Catalog, picks: &[(usize, usize)]) -> usize {
    picks.iter().map(|&(e, r)| catalog.entries[e].releases[r].size as usize).sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_web_addresses_open() {
        assert_eq!(website("https://www.arduino.cc/a/?x=1"), Some("arduino.cc/a"));
        for bad in ["", "file:///etc/passwd", "javascript:alert(1)", "https://", "https:///x", "https://a b"] {
            assert_eq!(website(bad), None, "{bad}");
        }
    }

    #[test]
    fn boards_map_to_library_architectures() {
        assert_eq!(
            (architecture("uno"), architecture("mega2560"), architecture("esp32c3")),
            ("avr", "avr", "esp32")
        );
    }
}
