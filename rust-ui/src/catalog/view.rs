//! The Libraries side panel: this project's libraries, then the catalog. A row opens in place.
use super::{
    Catalog, Version, date, folded,
    net::{self, Fetched, Pick, Transfer},
    signature,
};
use crate::{
    App, Dialog, TEAL,
    chrome::{LIBRARIES, item, separator},
    libraries::{self, Action, Imported, Library, Status, size},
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

/// A line of facts: text on the left, a short state or version on the right.
fn pair(ui: &mut Ui, left: &str, right: &str, color: Color32) {
    let (rect, res) = ui.allocate_exact_size(vec2(ui.available_width(), LINE), Sense::hover());
    let p = ui.painter().clone();
    let font = FontId::monospace(11.5);
    let galley = p.layout_no_wrap(right.to_owned(), font.clone(), color);
    let at = Rect::from_min_max(pos2(rect.right() - galley.size().x, rect.top()), rect.max);
    let shown = fit_label(&p, left, &font, (at.left() - rect.left() - 8.).max(16.));
    if shown != left {
        res.on_hover_text(left);
    }
    text(&p, rect.left_center(), Align2::LEFT_CENTER, &shown, 11.5, MUTED);
    p.galley(at.min + vec2(0., (LINE - galley.size().y) / 2.), galley, color);
}

/// Calm text link: muted or ink by default, shifting to teal on hover.
fn quiet_link(ui: &mut Ui, label: &str, hint: &str, external: bool) -> bool {
    let font = FontId::monospace(11.5);
    let suffix = if external { " ↗" } else { "" };
    let shown = fit_label(ui.painter(), &format!("{label}{suffix}"), &font, ui.available_width());
    let base = if external { INK } else { DIM };
    let galley = ui.painter().layout_no_wrap(shown.clone(), font.clone(), base);
    let (rect, res) = ui.allocate_exact_size(vec2(galley.size().x, LINE), Sense::click());
    res.widget_info(|| WidgetInfo::labeled(WidgetType::Link, true, label));
    let hot = res.hovered() || res.has_focus();
    let color = if hot { if external { TEAL } else { INK } } else { base };
    let galley = ui.painter().layout_no_wrap(shown, font, color);
    ui.painter().galley(rect.min + vec2(0., (LINE - galley.size().y) / 2.), galley, color);
    if external || hot {
        let line = if hot { color } else { rgb(0x4e5159) };
        ui.painter().hline(rect.x_range(), rect.bottom() - 2., Stroke::new(1_f32, line));
    }
    let res = res.on_hover_cursor(CursorIcon::PointingHand);
    if hint.is_empty() { res } else { res.on_hover_text(hint) }.clicked()
}

fn fact(ui: &mut Ui, label: &str, value: impl FnOnce(&mut Ui)) {
    ui.horizontal_top(|ui| {
        let (rect, _) = ui.allocate_exact_size(vec2(64., LINE), Sense::hover());
        text(ui.painter(), rect.left_center(), Align2::LEFT_CENTER, label, 11.5, DIM);
        ui.vertical(|ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 1.;
            value(ui);
        });
    });
}

/// Quiet outlined text button used for everyday project actions.
fn quiet_button(ui: &mut Ui, label: &str, hint: &str) -> Response {
    let font = FontId::monospace(12.);
    let w = (ui.painter().layout_no_wrap(label.to_owned(), font.clone(), INK).size().x + 18.).ceil();
    let (rect, mut res) = ui.allocate_exact_size(vec2(w, 26.), Sense::click());
    res = res.on_hover_cursor(CursorIcon::PointingHand);
    res.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, label));
    let hot = res.hovered() || res.has_focus();
    let active = res.is_pointer_button_down_on();
    let (fill, stroke, fg) = if active {
        (rgb(0x2e3036), BUTTON_BORDER, Color32::WHITE)
    } else if hot {
        (rgb(0x26282c), BUTTON_BORDER, INK)
    } else {
        (Color32::TRANSPARENT, Stroke::new(1_f32, QUIET_BORDER), MUTED)
    };
    ui.painter().rect(rect, 2., fill, stroke, StrokeKind::Inside);
    text(ui.painter(), rect.center(), Align2::CENTER_CENTER, label, 12., fg);
    if hint.is_empty() { res } else { res.on_hover_text(hint) }
}

/// Three-dot overflow trigger painted with vectors so it never depends on host glyphs.
fn overflow_button(ui: &mut Ui, id: &str, hint: &str) -> Response {
    let (rect, mut res) = ui.allocate_exact_size(Vec2::splat(26.), Sense::click());
    res = res.on_hover_cursor(CursorIcon::PointingHand).on_hover_text(hint);
    res.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, hint));
    let hot = res.hovered() || res.has_focus() || Popup::is_id_open(ui.ctx(), ui.id().with(id));
    if hot {
        ui.painter().rect(rect, 2., rgb(0x292a2d), BUTTON_BORDER, StrokeKind::Inside);
    }
    let color = if hot { Color32::WHITE } else { MUTED };
    for dx in [-4.5_f32, 0., 4.5] {
        ui.painter().circle_filled(rect.center() + vec2(dx, 0.), 1.35, color);
    }
    res
}

/// Pinned amber warning banner so board and retirement notices never hide.
fn warn_banner(ui: &mut Ui, message: &str) {
    Frame::new()
        .fill(AMBER_BG)
        .stroke(Stroke::new(1_f32, AMBER_BORDER))
        .corner_radius(2)
        .inner_margin(Margin::symmetric(9, 6))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.add(Label::new(RichText::new(message).size(11.5).color(AMBER)).wrap());
        });
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum IncludeAction {
    None,
    Insert,
    Copy,
}

/// Recessed `#include <Header.h>` bar with an Insert action (installed) or Copy action (catalog).
fn include_snippet(ui: &mut Ui, header: &str, installed: bool, in_sketch: bool, copied: bool) -> IncludeAction {
    let (rect, row_res) = ui.allocate_exact_size(vec2(ui.available_width(), 28.), Sense::hover());
    let p = ui.painter().clone();
    p.rect(rect, 2., PAPER, Stroke::new(1_f32, SNIPPET_BORDER), StrokeKind::Inside);

    let full = format!("#include <{header}>");
    let small = FontId::monospace(11.);
    let mut out = IncludeAction::None;
    let right_limit = if installed && in_sketch {
        let label = "✓ in sketch";
        let g = p.layout_no_wrap(label.into(), small, DIM);
        let x = rect.right() - 8. - g.size().x;
        p.galley(pos2(x, rect.center().y - g.size().y * 0.5), g, DIM);
        x - 8.
    } else {
        let (label, primary, hint) = if installed {
            ("Insert", true, format!("Add {full} to sketch"))
        } else if copied {
            ("✓ Copied", false, format!("Copy {full} again"))
        } else {
            ("Copy", false, format!("Copy {full}"))
        };
        let btn_w = (p.layout_no_wrap(label.into(), small.clone(), INK).size().x + 14.).ceil();
        let btn = Rect::from_min_size(pos2(rect.right() - 5. - btn_w, rect.center().y - 10.), vec2(btn_w, 20.));
        let res = ui
            .interact(btn, ui.id().with(("inc", header, label)), Sense::click())
            .on_hover_cursor(CursorIcon::PointingHand)
            .on_hover_text(hint);
        res.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, format!("{label} {header}")));
        let hot = res.hovered() || res.has_focus();
        let active = res.is_pointer_button_down_on();
        let (fill, stroke, fg) = if primary {
            ChatBtnStyle::Primary.colors(hot, active, true)
        } else if active {
            (rgb(0x2e3036), BUTTON_BORDER, Color32::WHITE)
        } else if hot {
            (rgb(0x26282c), BUTTON_BORDER, INK)
        } else {
            (Color32::TRANSPARENT, Stroke::new(1_f32, QUIET_BORDER), if copied { TEAL } else { MUTED })
        };
        p.rect(btn, 2., fill, stroke, StrokeKind::Inside);
        text(&p, btn.center(), Align2::CENTER_CENTER, label, 11., fg);
        if res.clicked() {
            out = if installed { IncludeAction::Insert } else { IncludeAction::Copy };
        }
        btn.left() - 8.
    };

    let code_font = FontId::monospace(11.5);
    let left = rect.left() + 9.;
    let avail = (right_limit - left).max(20.);
    let kw = "#include ";
    let kw_w = p.layout_no_wrap(kw.into(), code_font.clone(), DIM).size().x;
    let angle = format!("<{header}>");
    if avail > kw_w + 24. {
        let shown = fit_label(&p, &angle, &code_font, avail - kw_w);
        if shown != angle {
            row_res.on_hover_text(&full);
        }
        text(&p, pos2(left, rect.center().y), Align2::LEFT_CENTER, kw, 11.5, DIM);
        text(&p, pos2(left + kw_w, rect.center().y), Align2::LEFT_CENTER, &shown, 11.5, INK);
    } else {
        let shown = fit_label(&p, &angle, &code_font, avail);
        row_res.on_hover_text(&full);
        text(&p, pos2(left, rect.center().y), Align2::LEFT_CENTER, &shown, 11.5, INK);
    }
    out
}

/// Collapsible section row inside an open library (e.g. Examples, Details).
fn drawer_header(ui: &mut Ui, label: &str, summary: &str, open: bool) -> bool {
    let (rect, mut res) = ui.allocate_exact_size(vec2(ui.available_width(), 28.), Sense::click());
    res = res.on_hover_cursor(CursorIcon::PointingHand);
    res.widget_info(|| WidgetInfo::selected(WidgetType::Button, true, open, label));
    let p = ui.painter();
    p.hline(rect.x_range(), rect.top() + 0.5, Stroke::new(1_f32, DIVIDER));
    let hot = res.hovered() || res.has_focus();
    let tri = rect.left_center() + vec2(4., 1.);
    let d = if open { vec2(0., 3.5) } else { vec2(3.5, 0.) };
    p.add(Shape::convex_polygon(
        vec![tri + d * 0.5, tri - d * 0.5 + d.rot90(), tri - d * 0.5 - d.rot90()],
        if hot { INK } else { DIM },
        Stroke::NONE,
    ));
    let label_color = if hot { INK } else { MUTED };
    let label_w = p
        .text(rect.left_center() + vec2(15., 1.), Align2::LEFT_CENTER, label, FontId::monospace(11.5), label_color)
        .width();
    if !summary.is_empty() {
        let sum_font = FontId::monospace(11.);
        let room = (rect.width() - 15. - label_w - 14.).max(0.);
        if room > 24. {
            let shown = fit_label(p, summary, &sum_font, room);
            text(p, rect.right_center() + vec2(0., 1.), Align2::RIGHT_CENTER, &shown, 11., DIM);
        }
    }
    res.clicked()
}

/// Calm example row: sketch name on the left, board folder tag on the right.
fn example_row(ui: &mut Ui, name: &str) -> bool {
    let (rect, mut res) = ui.allocate_exact_size(vec2(ui.available_width(), 24.), Sense::click());
    res = res.on_hover_cursor(CursorIcon::PointingHand).on_hover_text(format!("Open {name} in the editor"));
    res.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, name));
    let p = ui.painter();
    let hot = res.hovered() || res.has_focus();
    if hot {
        p.rect_filled(rect, 2., rgb(0x25272c));
    }
    let (board, sketch) = match name.rsplit_once('/') {
        Some((prefix, tail)) => (prefix.split('/').next_back().unwrap_or(prefix), tail),
        None => ("", name),
    };
    let tag = match (board.is_empty(), hot) {
        (false, true) => format!("{board} →"),
        (false, false) => board.to_owned(),
        (true, true) => "→".into(),
        (true, false) => String::new(),
    };
    let tag_font = FontId::monospace(10.5);
    let tag_w = if tag.is_empty() {
        0.
    } else {
        let color = if hot { TEAL } else { DIM };
        p.text(rect.right_center() - vec2(6., 0.), Align2::RIGHT_CENTER, &tag, tag_font, color).width() + 10.
    };
    let name_font = FontId::monospace(11.5);
    let shown = fit_label(p, sketch, &name_font, (rect.width() - 12. - tag_w).max(20.));
    text(
        p,
        rect.left_center() + vec2(6., 0.),
        Align2::LEFT_CENTER,
        &shown,
        11.5,
        if hot { Color32::WHITE } else { INK },
    );
    res.clicked()
}

/// A small square button with a painted icon.
fn icon(ui: &mut Ui, center: Pos2, id: &str, hint: &str, on: bool) -> (Response, Color32) {
    let rect = Rect::from_center_size(center, Vec2::splat(26.));
    let res = ui.interact(rect, ui.id().with(id), Sense::click());
    res.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, hint));
    let hot = on || res.hovered() || res.has_focus();
    if hot {
        ui.painter().rect(rect, 2., rgb(0x292a2d), BUTTON_BORDER, StrokeKind::Inside);
    }
    let color = if on {
        TEAL
    } else if hot {
        Color32::WHITE
    } else {
        MUTED
    };
    (res.on_hover_cursor(CursorIcon::PointingHand).on_hover_text(hint), color)
}

fn cross(p: &Painter, center: Pos2, arm: Vec2, stroke: Stroke) {
    for d in [arm, arm.rot90()] {
        p.line_segment([center - d, center + d], stroke);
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

    /// Everything about the open library. Returns what the user chose to do.
    fn library_details(&mut self, ui: &mut Ui, catalog: Option<&Arc<Catalog>>, item: &Item) -> Option<Action> {
        let mut action: Option<Action> = None;
        let known = catalog.zip(item.entry).map(|(c, e)| (c, e, &c.entries[e]));
        let library = item.dir.as_deref().and_then(|dir| self.project.library(dir)).cloned();
        // A library added by hand describes itself.
        let props = match (&library, known) {
            (Some(l), None) => l
                .files()
                .and_then(|f| f.get("library.properties"))
                .map(|t| engine::properties(t))
                .unwrap_or_default(),
            _ => Default::default(),
        };
        let own = |key: &str| super::prose(props.get(key).map_or("", |s| s.as_str()));
        let (sentence, paragraph, url) = match known {
            Some((.., e)) => (e.sentence.clone(), e.paragraph.clone(), e.website.clone()),
            None => (own("sentence"), own("paragraph"), own("url")),
        };
        let width = ui.available_width();
        ui.set_width(width);
        ui.spacing_mut().item_spacing = vec2(6., 8.);

        // Many paragraphs repeat the sentence before going on.
        let about = if paragraph.starts_with(&sentence) { paragraph } else { format!("{sentence} {paragraph}") };
        if !about.trim().is_empty() {
            let all = self.catalog.more.contains("about");
            let mut job =
                text::LayoutJob::simple(about.trim().to_owned(), FontId::monospace(12.), BODY_INK, width);
            job.wrap.max_rows = if all { usize::MAX } else { 4 };
            let galley = ui.fonts_mut(|f| f.layout_job(job));
            let cut = galley.elided;
            ui.label(galley);
            if (cut || all) && quiet_link(ui, if all { "Less" } else { "More" }, "", false) {
                self.show_more("about", !all);
            }
        }

        // Board compatibility and retirement warnings stay pinned above controls.
        let board = architecture(&self.board);
        if let Some((.., entry)) = known {
            if entry.retired {
                warn_banner(ui, "Arduino has retired this library.");
            }
            if !entry.supports(board) {
                let made = entry.architectures.join(", ");
                warn_banner(ui, &format!("Made for {made}. It may not build for {board}."));
            }
        }

        let inline_project_actions = match known {
            Some((catalog, index, entry)) => {
                self.library_versions(ui, catalog, index, entry, library.as_ref(), &mut action)
            }
            None => false,
        };
        if let Some(l) = &library
            && !inline_project_actions
        {
            ui.horizontal(|ui| {
                self.project_actions(ui, l, &mut action);
            });
        }

        self.library_headers(ui, known, library.as_ref(), &mut action);
        self.library_drawers(ui, known, library.as_ref(), &url, &mut action);
        action
    }

    fn project_actions(&mut self, ui: &mut Ui, l: &Library, action: &mut Option<Action>) {
        let status = l.status();
        let dir = l.dir.clone();
        if quiet_button(ui, "Files", "Show its files in the Files tree").clicked() {
            *action = Some(Box::new(move |app, _| app.show_library_files(&dir)));
        }
        let dir = l.dir.clone();
        if status == Status::Original
            && quiet_button(ui, "Edit", "Keep an editable copy in this project. Other projects are unaffected.")
                .clicked()
        {
            *action = Some(Box::new(move |app, _| app.make_editable(&dir)));
        } else if matches!(status, Status::Edited(n) if n > 0)
            && quiet_button(ui, "Compare", "Compare your copy with the original").clicked()
        {
            *action = Some(Box::new(move |app, _| app.open_compare(&dir, None)));
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let more = overflow_button(ui, "library-more", "More library actions");
            Popup::menu(&more).frame(Frame::menu(ui.style())).width(205.).show(|ui| {
                let dir = l.dir.clone();
                if matches!(status, Status::Edited(n) if n > 0) && item(ui, "Compare with original", "", true, 0.)
                {
                    *action = Some(Box::new(move |app, _| app.open_compare(&dir, None)));
                }
                let dir = l.dir.clone();
                if matches!(status, Status::Edited(_)) && item(ui, "Revert all to original…", "", true, 0.) {
                    *action = Some(Box::new(move |app, _| app.dialog = Some(Dialog::RevertLibrary(dir))));
                }
                if item(ui, "Copy name and version", "", true, 0.) {
                    let label = l.label();
                    ui.ctx().copy_text(label.clone());
                    *action = Some(Box::new(move |app, _| app.notice = format!("Copied {label}")));
                }
                separator(ui);
                let dir = l.dir.clone();
                if item(ui, "Remove from project…", "", true, 0.) {
                    *action = Some(Box::new(move |app, _| app.dialog = Some(Dialog::RemoveLibrary(dir))));
                }
            });
        });
    }

    fn show_more(&mut self, part: &'static str, more: bool) {
        if more {
            self.catalog.more.insert(part);
        } else {
            self.catalog.more.remove(part);
        }
    }

    /// Version selector, action bar and dependency plan. Returns true when project actions
    /// were already placed inline beside the version picker.
    fn library_versions(
        &mut self,
        ui: &mut Ui,
        catalog: &Arc<Catalog>,
        index: usize,
        entry: &super::Entry,
        library: Option<&Library>,
        action: &mut Option<Action>,
    ) -> bool {
        let release = self.catalog.release.min(entry.releases.len() - 1);
        self.catalog.release = release;
        let version = &entry.releases[release].version;
        let state = self.library_state(&entry.name, version);
        let picks = self.library_picks(catalog, index, release, self.catalog.alone);
        let busy_any = self.catalog.download.is_some();
        let busy_this = self.catalog.download.as_ref().is_some_and(|d| d.name == entry.name);
        let bytes = size(total(catalog, &picks));
        let inline_present = state == State::Present && !busy_any && library.is_some();

        ui.horizontal(|ui| {
            ComboBox::from_id_salt(("library-version", &entry.name))
                .width(86.)
                .height(300.)
                .selected_text(
                    RichText::new(fit_label(ui.painter(), version, &FontId::monospace(12.), 58.)).color(INK),
                )
                .show_ui(ui, |ui| {
                    for (i, r) in entry.releases.iter().enumerate() {
                        ui.selectable_value(&mut self.catalog.release, i, &r.version);
                    }
                });
            if inline_present && let Some(l) = library {
                self.project_actions(ui, l, action);
            } else {
                let label = match &state {
                    _ if busy_this => "Adding…".into(),
                    State::Absent if picks.len() > 1 => format!("Add {} libraries · {bytes}", picks.len()),
                    State::Absent => format!("Add to project · {bytes}"),
                    State::Present => "In this project".into(),
                    State::Restore => format!("Restore original · {bytes}"),
                    State::Other(old) if Version::parse(old) < Version::parse(version) => {
                        format!("Update · {bytes}")
                    }
                    State::Other(_) => format!("Change version · {bytes}"),
                    State::Edited(_) => "Edited in this project".into(),
                };
                let enabled = !busy_any && !matches!(state, State::Present | State::Edited(_));
                let sense = if enabled { Sense::click() } else { Sense::hover() };
                let (rect, res) = ui.allocate_exact_size(vec2(ui.available_width(), 26.), sense);
                res.widget_info(|| WidgetInfo::labeled(WidgetType::Button, enabled, &label));
                let hot = res.hovered() || res.has_focus();
                let (fill, stroke, color) =
                    ChatBtnStyle::Primary.colors(hot, res.is_pointer_button_down_on(), enabled);
                let color = if enabled { color } else { MUTED };
                ui.painter().rect(rect, 2., fill, stroke, StrokeKind::Inside);
                let shown = fit_label(ui.painter(), &label, &FontId::monospace(12.), rect.width() - 12.);
                text(ui.painter(), rect.center(), Align2::CENTER_CENTER, &shown, 12., color);
                let cursor = if enabled { CursorIcon::PointingHand } else { CursorIcon::Default };
                if res.on_hover_cursor(cursor).clicked() && enabled {
                    self.start_download(ui.ctx(), catalog, index, release, self.catalog.alone);
                }
            }
        });
        if let State::Edited(old) = &state {
            warn_banner(
                ui,
                &format!(
                    "Your edited copy is {old}. Revert or remove it before changing versions, so no edits are lost."
                ),
            );
        }
        let present: Vec<_> = self.project.libraries.iter().map(|l| (l.name.clone(), l.version.clone())).collect();
        let plan = catalog.plan(index, release, &present);
        let here: Vec<_> = entry.releases[release]
            .dependencies
            .iter()
            .filter(|d| self.in_project(&d.name).is_some())
            .map(|d| d.name.as_str())
            .collect();
        if matches!(state, State::Absent | State::Other(_)) {
            let needed = self.library_picks(catalog, index, release, false).len() - 1;
            if needed > 0 {
                let label = match needed {
                    1 => "Also add the library it needs".to_owned(),
                    n => format!("Also add the {n} libraries it needs"),
                };
                let mut with = !self.catalog.alone;
                ui.checkbox(&mut with, RichText::new(label).size(11.5).color(MUTED));
                self.catalog.alone = !with;
            }
        }
        if plan.picks.len() > 1 || !here.is_empty() || !plan.notes.is_empty() {
            ui.scope(|ui| {
                ui.spacing_mut().item_spacing.y = 2.;
                fact(ui, "Needs", |ui| {
                    for name in here {
                        pair(ui, name, "✓ added", DIM);
                    }
                    for &(e, r) in &plan.picks[1..] {
                        let e = &catalog.entries[e];
                        pair(ui, &e.name, &e.releases[r].version, VERSION);
                    }
                    for note in &plan.notes {
                        ui.add(Label::new(RichText::new(format!("{note}.")).size(11.5).color(DIM)).wrap());
                    }
                });
            });
        }
        inline_present
    }

    /// All headers shown as calm `#include` snippet bars with Insert (installed) or Copy (catalog).
    fn library_headers(
        &mut self,
        ui: &mut Ui,
        known: Option<(&Arc<Catalog>, usize, &super::Entry)>,
        library: Option<&Library>,
        action: &mut Option<Action>,
    ) {
        let headers = library.map(Library::headers).or(known.map(|k| k.2.includes.clone())).unwrap_or_default();
        if headers.is_empty() {
            return;
        }
        let main = self.project.main();
        let sketch = self.project.files.get(&main).map_or("", String::as_str);
        ui.scope(|ui| {
            ui.spacing_mut().item_spacing.y = 4.;
            for header in &headers {
                let in_sketch = library.is_some() && libraries::includes(sketch, header);
                let copied = self.catalog.copied.as_deref() == Some(header.as_str());
                match include_snippet(ui, header, library.is_some(), in_sketch, copied) {
                    IncludeAction::Insert => {
                        let header = header.clone();
                        *action = Some(Box::new(move |app, _| app.insert_include(&header)));
                    }
                    IncludeAction::Copy => {
                        let snippet = format!("#include <{header}>");
                        ui.ctx().copy_text(snippet.clone());
                        self.catalog.copied = Some(header.clone());
                        self.notice = format!("Copied {snippet}");
                    }
                    IncludeAction::None => {}
                }
            }
        });
    }

    /// Collapsible Examples and Details drawers so secondary metadata stays calm until needed.
    fn library_drawers(
        &mut self,
        ui: &mut Ui,
        known: Option<(&Arc<Catalog>, usize, &super::Entry)>,
        library: Option<&Library>,
        url: &str,
        action: &mut Option<Action>,
    ) {
        ui.scope(|ui| {
            ui.spacing_mut().item_spacing.y = 2.;
            if let Some(l) = library {
                let examples = l.examples();
                if !examples.is_empty() {
                    let open = self.catalog.more.contains("examples");
                    let summary = if examples.len() == 1 {
                        "1 sketch".into()
                    } else {
                        format!("{} sketches", examples.len())
                    };
                    if drawer_header(ui, "Examples", &summary, open) {
                        self.show_more("examples", !open);
                    }
                    if open {
                        const SHOW: usize = 12;
                        let all = self.catalog.more.contains("examples-all");
                        let mut toggle = false;
                        ui.indent("examples-list", |ui| {
                            ui.spacing_mut().item_spacing.y = 1.;
                            for (name, path) in examples.iter().take(if all { usize::MAX } else { SHOW }) {
                                if example_row(ui, name) {
                                    let (dir, path) = (l.dir.clone(), path.clone());
                                    *action = Some(Box::new(move |app, _| app.open_library_file(&dir, &path)));
                                }
                            }
                            if examples.len() > SHOW {
                                let label = if all {
                                    "Show fewer".into()
                                } else {
                                    format!("Show all {} examples", examples.len())
                                };
                                toggle = quiet_link(ui, &label, "", false);
                            }
                        });
                        if toggle {
                            self.show_more("examples-all", !all);
                        }
                    }
                }
            }

            let board = architecture(&self.board);
            let short_url = website(url);
            let details_summary = if let Some((.., entry)) = known {
                let mut parts = Vec::new();
                if !entry.supports(board) {
                    parts.push(format!("{} only", entry.architectures.join(", ")));
                } else if entry.architectures.is_empty() || entry.architectures.iter().any(|a| a == "*") {
                    parts.push("All boards".into());
                } else {
                    parts.push(board.to_owned());
                }
                if entry.dependents > 0 {
                    parts.push(if entry.dependents == 1 {
                        "1 lib".into()
                    } else {
                        format!("{} libs", entry.dependents)
                    });
                }
                if !entry.license.is_empty() {
                    parts.push(entry.license.clone());
                }
                parts.join(" · ")
            } else if self.catalog.data.is_some() {
                "Not in Arduino’s catalog".into()
            } else {
                String::new()
            };

            let has_details = known.is_some() || short_url.is_some() || self.catalog.data.is_some();
            if has_details {
                let open = self.catalog.more.contains("details");
                if drawer_header(ui, "Details", &details_summary, open) {
                    self.show_more("details", !open);
                }
                if open {
                    ui.indent("details-list", |ui| {
                        ui.spacing_mut().item_spacing.y = 2.;
                        if let Some((.., entry)) = known {
                            fact(ui, "Board", |ui| {
                                let text = if !entry.supports(board) {
                                    format!("Made for {}", entry.architectures.join(", "))
                                } else if entry.architectures.is_empty()
                                    || entry.architectures.iter().any(|a| a == "*")
                                {
                                    "✓ All boards".into()
                                } else {
                                    format!("✓ {board}")
                                };
                                pair(ui, &text, "", DIM);
                            });
                            match entry.dependents {
                                0 => {}
                                1 => fact(ui, "Used by", |ui| pair(ui, "1 library", "", DIM)),
                                n => fact(ui, "Used by", |ui| pair(ui, &format!("{n} libraries"), "", DIM)),
                            }
                            if !entry.license.is_empty() {
                                fact(ui, "License", |ui| pair(ui, &entry.license, "", DIM));
                            }
                        } else if self.catalog.data.is_some() {
                            fact(ui, "Source", |ui| pair(ui, "Not in Arduino’s catalog", "", DIM));
                        }
                        if let Some(short) = short_url {
                            fact(ui, "Website", |ui| {
                                if quiet_link(ui, short, &format!("Open {url} in your browser"), true) {
                                    ui.ctx().open_url(OpenUrl::new_tab(url));
                                }
                            });
                        }
                    });
                }
            }
        });
    }

    /// Add an include line to the main sketch.
    fn insert_include(&mut self, header: &str) {
        let main = self.project.main();
        let Some(code) = self.project.files.get_mut(&main) else { return };
        *code = libraries::with_include(code, header);
        self.notice = format!("Added #include <{header}> to {main}");
        self.edited();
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
