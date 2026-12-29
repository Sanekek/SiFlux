//! The window that adds boards from Arduino's list or from a link. SiFlux can build for them, but knows nothing
//! else about them.
//!
//! Sections: model and `Window` state (`Row`, `Question`, `Filter`, `Window`); catalog fetch,
//! search and install flow (`collect`, `search`, `fetch`, `poll`, `add`, `working`); split dialog
//! rendering (`show`, `search_header`, `subbar`, `list`, `details`, `footer`); row, card and button
//! widgets (`platform_row`, `boards_card`, `quiet_button`).
mod install;
mod list;
mod store;

use crate::{
    App, Dialog,
    device::board_picker::Picker,
    http::Address,
    libraries::catalog::net,
    setup::{self, size, stage},
    theme::*,
};
use eframe::egui::*;
use embedded_lab::desktop::{
    Family,
    added::{self, Installed, Platform},
};
use install::Choice;
use list::{List, Offer};
use std::{path::PathBuf, sync::Arc, time::Duration};
use store::{Lists, SIGNED, Store};

const WIDTH: f32 = 680.;
const LIST: f32 = 270.;
const HEADER_HEIGHT: f32 = 44.;
const SUBBAR_HEIGHT: f32 = 31.;
const ROW_HEIGHT: f32 = 46.;
const ICON_X: f32 = 24.;
const TEXT_X: f32 = 44.;
const ARDUINO_SITE: &str = "https://www.arduino.cc/";

/// One platform from a list or the tool folder.
struct Row {
    name: String,
    maker: String,
    /// The link of its list.
    source: String,
    /// In lower case, with the names of its boards.
    words: String,
    offer: Option<(Arc<List>, usize)>,
    installed: Option<Installed>,
    /// Neither Arduino nor its makers care for it anymore.
    old: bool,
}

impl Row {
    fn offer(&self) -> Option<&Offer> {
        self.offer.as_ref().map(|(list, at)| &list.offers[*at])
    }

    fn version(&self) -> Option<&str> {
        self.installed.as_ref()?.platform.map(|platform| platform.version.as_str())
    }
}

/// What the lower part of the window asks.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Question {
    #[default]
    None,
    Trust,
    Remove,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Filter {
    #[default]
    All,
    Added,
    Links,
}

/// What a loaded list is for.
enum Loaded {
    Saved(Lists),
    /// Some may have failed, with the reason.
    Fresh(Lists, Option<String>),
}

pub struct Window {
    root: PathBuf,
    /// Why boards cannot be added yet.
    blocked: Option<String>,
    lists: Lists,
    installed: Vec<Installed>,
    query: String,
    filter: Filter,
    rows: Vec<Row>,
    /// Those that the search finds.
    found: Vec<usize>,
    row: usize,
    release: usize,
    question: Question,
    loading: Option<net::Job<Loaded>>,
    job: Option<stage::Job<String>>,
    /// Whether the user tried to close SiFlux during the job.
    leaving: bool,
    feedback: String,
    focus: bool,
}

fn words(text: &str) -> String {
    text.to_lowercase()
}

/// The link that the user typed or pasted, if it is one.
fn link(query: &str) -> Option<Address> {
    let query = query.trim();
    let bare = !query.contains("://") && !query.contains(char::is_whitespace) && query.contains('/');
    let address = if bare { Address::parse(&format!("https://{query}")) } else { Address::parse(query) };
    address.filter(|address| address.url().contains('.'))
}

/// Shows the window. It looks for boards again, because another window can have changed them.
pub fn open(app: &mut App, ctx: &Context) {
    app.dialog = Some(Dialog::MoreBoards(Box::new(Window::new(ctx))));
    app.boards_changed();
}

impl Drop for Window {
    fn drop(&mut self) {
        if let Some(loading) = &self.loading {
            loading.stop();
        }
    }
}

impl Window {
    fn new(ctx: &Context) -> Self {
        let root = setup::tools();
        let blocked = match &root {
            Ok(root) if !root.join("ready").is_file() => {
                Some("Install the Arduino compiler first. It builds for these boards too.".into())
            }
            Ok(_) => None,
            Err(e) => Some(e.to_string()),
        };
        let root = root.unwrap_or_default();
        let store = Store::new(&root);
        let loading = blocked.is_none().then(|| net::Job::start(ctx, move |_| Ok(Loaded::Saved(store.open()))));
        let installed = if blocked.is_none() { added::load(&root) } else { vec![] };
        let mut window = Self {
            root,
            blocked,
            lists: Lists::default(),
            installed,
            query: String::new(),
            filter: Filter::All,
            rows: vec![],
            found: vec![],
            row: 0,
            release: 0,
            question: Question::None,
            loading,
            job: None,
            leaving: false,
            feedback: String::new(),
            focus: true,
        };
        window.collect();
        window
    }

    /// Whether a job still runs, which then says so in the window.
    pub fn stays_open(&mut self) -> bool {
        self.leaving = self.job.is_some();
        self.leaving
    }

    /// Make the rows again. What is installed comes first, and what nobody cares for last.
    fn collect(&mut self) {
        let selected = self.selected().map(|row| (row.source.clone(), row.name.clone()));
        let mut left = self.installed.clone();
        let mut rows = vec![];
        let links = self.lists.links.iter().filter_map(|link| Some((link.url.as_str(), link.list.as_ref()?)));
        for (source, list) in self.lists.arduino.iter().map(|list| (SIGNED, list)).chain(links) {
            for (at, offer) in list.offers.iter().enumerate() {
                let newest = offer.newest();
                let mut all = vec![&newest.name, &offer.maker, &offer.packager, &offer.architecture];
                all.extend(&newest.boards);
                let own = |installed: &Installed| {
                    installed.platform.is_some_and(|platform| {
                        offer.is(&platform.packager, &platform.architecture) && platform.source == source
                    })
                };
                rows.push(Row {
                    name: newest.name.clone(),
                    maker: offer.maker.clone(),
                    source: source.into(),
                    words: all.into_iter().map(|text| words(text) + "\n").collect(),
                    offer: Some((list.clone(), at)),
                    installed: left.iter().position(own).map(|at| left.remove(at)),
                    old: newest.old,
                });
            }
        }
        // Its saved list is gone or damaged.
        rows.extend(self.lists.links.iter().filter(|link| link.list.is_none()).map(|link| Row {
            name: Address::parse(&link.url).map(|address| address.host().header()).unwrap_or_default(),
            maker: "Get this list again".into(),
            source: link.url.clone(),
            words: words(&link.url),
            offer: None,
            installed: None,
            old: false,
        }));
        // Their list is gone, or they need attention.
        rows.extend(left.into_iter().map(|installed| {
            let folder = installed.folder.file_name().unwrap_or_default().to_string_lossy();
            let name =
                installed.platform.map_or_else(|| folder.replace('+', " "), |platform| platform.name.clone());
            let maker = installed.platform.map_or("Needs attention", |platform| &platform.packager).to_owned();
            let source = installed.platform.map(|platform| platform.source.clone()).unwrap_or_default();
            Row {
                words: words(&format!("{name}\n{maker}")),
                name,
                maker,
                source,
                offer: None,
                installed: Some(installed),
                old: false,
            }
        }));
        rows.sort_by_key(|row| (row.installed.is_none(), row.old));
        self.rows = rows;
        self.search();
        let place = selected.and_then(|(source, name)| {
            self.found.iter().position(|&at| self.rows[at].source == source && self.rows[at].name == name)
        });
        self.select(place.unwrap_or(0));
    }

    fn search(&mut self) {
        let from = link(&self.query).map(|address| address.url());
        let query = words(&self.query);
        let terms: Vec<_> = query.split_whitespace().collect();
        let fits = |row: &Row| match &from {
            Some(from) => row.source == *from,
            None => {
                let in_tab = match self.filter {
                    Filter::All => true,
                    Filter::Added => row.installed.is_some(),
                    Filter::Links => !row.source.is_empty() && row.source != SIGNED,
                };
                in_tab && terms.iter().all(|term| row.words.contains(term))
            }
        };
        self.found = (0..self.rows.len()).filter(|&at| fits(&self.rows[at])).collect();
        self.select(0);
    }

    fn select(&mut self, row: usize) {
        self.row = row;
        self.question = Question::None;
        let release = self.selected().and_then(|row| {
            let version = row.version()?;
            row.offer()?.releases.iter().position(|release| release.version == version)
        });
        self.release = release.unwrap_or(0);
    }

    fn selected(&self) -> Option<&Row> {
        self.rows.get(*self.found.get(self.row)?)
    }

    fn count(&self) -> String {
        match self.found.len() {
            0 if self.rows.is_empty() => String::new(),
            1 => "1 package".into(),
            n => format!("{n} packages"),
        }
    }

    /// Boards from another list that would have to go, because they have the same names.
    fn rival(&self) -> Option<&'static Platform> {
        let row = self.selected().filter(|row| row.installed.is_none())?;
        let same =
            |platform: &&Platform| row.offer().is_some_and(|o| o.is(&platform.packager, &platform.architecture));
        self.installed.iter().filter_map(|installed| installed.platform).find(same)
    }

    fn choice(&self) -> Option<Choice> {
        let row = self.selected()?;
        let (list, _) = row.offer.as_ref()?;
        let offer = row.offer()?.clone();
        Some(Choice { source: row.source.clone(), list: list.clone(), offer, release: self.release })
    }

    fn trusted(&self, source: &str) -> bool {
        source == SIGNED || self.lists.links.iter().any(|link| link.url == source && link.trusted)
    }

    /// Get the lists again, or only the one of a link.
    fn fetch(&mut self, ctx: &Context, only: Option<Address>) {
        let (store, before) = (Store::new(&self.root), self.lists.clone());
        self.feedback.clear();
        self.loading = Some(net::Job::start(ctx, move |transfer| {
            let mut failed = None;
            if let Some(address) = only {
                store.fetch_link(&address, transfer)?;
            } else {
                let links = before.links.iter().filter_map(|link| Address::parse(&link.url));
                for address in links {
                    if let Err(e) = store.fetch_link(&address, transfer) {
                        failed = Some(format!("{}: {e}", address.host().header()));
                    }
                }
                if let Err(e) = store.fetch_arduino(&before, transfer) {
                    failed = Some(e.to_string());
                }
            }
            Ok(Loaded::Fresh(store.open(), failed))
        }));
    }

    fn poll(&mut self, ui: &Ui) {
        match &self.loading {
            None => return,
            Some(job) if !job.is_finished() => {
                return ui.ctx().request_repaint_after(Duration::from_millis(100));
            }
            Some(_) => {}
        }
        match self.loading.take().map(net::Job::finish) {
            Some(Ok(Loaded::Saved(lists))) => self.lists = lists,
            Some(Ok(Loaded::Fresh(lists, failed))) => {
                self.lists = lists;
                self.feedback = failed.unwrap_or_default();
            }
            Some(Err(e)) => self.feedback = if e == "Stopped" { String::new() } else { e },
            None => {}
        }
        self.collect();
        ui.ctx().request_repaint();
    }

    fn start(&mut self, job: crate::Result<stage::Job<String>>) {
        self.leaving = false;
        self.question = Question::None;
        match job {
            Ok(job) => self.job = Some(job),
            Err(e) => self.feedback = e.to_string(),
        }
    }

    /// Add what is chosen, once the user trusts its link.
    fn add(&mut self) {
        let Some(choice) = self.choice() else { return };
        self.feedback.clear();
        if self.trusted(&choice.source) {
            self.start(install::add(&self.root, choice, self.lists.clone()));
        } else {
            self.question = Question::Trust;
        }
    }

    fn allow(&mut self) {
        let Some(source) = self.selected().map(|row| row.source.clone()) else { return };
        match Store::new(&self.root).trust(&source) {
            Ok(()) => {
                self.lists.links.iter_mut().filter(|link| link.url == source).for_each(|link| link.trusted = true);
                self.add();
            }
            Err(e) => self.feedback = format!("Cannot save this. {e}"),
        }
    }

    /// Shows the job while there is one.
    fn working(&mut self, ui: &mut Ui, app: &mut App) -> bool {
        let Some(job) = &mut self.job else { return false };
        let removed = job.removed.is_some();
        match job.poll() {
            Ok(false) => {
                titled_header(ui, false);
                Frame::NONE.inner_margin(16).show(ui, |ui| {
                    ui.set_width(WIDTH - 32.);
                    ui.spacing_mut().item_spacing.y = 10.;
                    job.show(ui);
                    if self.leaving {
                        let what = if removed { "Wait until this is done" } else { "Cancel first" };
                        ui.colored_label(AMBER, format!("{what}, then close SiFlux."));
                    }
                    ui.ctx().request_repaint_after(Duration::from_millis(100));
                    if !removed
                        && (quiet_button(ui, "Cancel", 74., true, false).clicked()
                            || ui.input(|i| i.key_pressed(Key::Escape)))
                    {
                        job.cancel();
                    }
                });
                return true;
            }
            Ok(true) => {
                self.feedback = if removed { "Removed." } else { "Added. Choose one of these boards now." }.into();
            }
            Err(e) if e.to_string() == "Setup cancelled." => self.feedback = "Cancelled.".into(),
            Err(e) => self.feedback = e.to_string(),
        }
        self.job = None;
        self.installed = added::load(&self.root);
        app.boards_changed();
        // The job may have brought the list of Arduino.
        let store = Store::new(&self.root);
        self.loading = Some(net::Job::start(ui.ctx(), move |_| Ok(Loaded::Fresh(store.open(), None))));
        self.collect();
        false
    }

    pub fn show(&mut self, ui: &mut Ui, app: &mut App) -> bool {
        ui.set_width(WIDTH);
        ui.spacing_mut().item_spacing = Vec2::ZERO;
        if self.working(ui, app) {
            return true;
        }
        let said = self.feedback.clone();
        self.poll(ui);
        // A job that just ended says so, although it loads the lists again.
        if self.feedback.is_empty() {
            self.feedback = said;
        }
        if let Some(why) = self.blocked.clone() {
            return blocked(ui, app, &why);
        }
        let escape = ui.input(|i| i.key_pressed(Key::Escape)) && !Popup::is_any_open(ui.ctx());
        if escape && self.question == Question::None {
            return false;
        } else if escape {
            self.question = Question::None;
        }

        let (header_bar, search, closed, cleared, hide_count, mut reveal) = self.search_header(ui);
        if closed {
            return false;
        }
        let filter_changed = self.subbar(ui);
        if filter_changed || cleared {
            if filter_changed && link(&self.query).is_some() {
                self.query.clear();
            }
            self.search();
            search.request_focus();
            reveal = true;
        }
        if !hide_count {
            let count_text = self.count();
            if !count_text.is_empty() {
                let count_galley = ui.painter().layout_no_wrap(count_text, FontId::monospace(11.), rgb(0x7c7f86));
                let count_right = header_bar.right() - 46.;
                ui.painter().galley(
                    pos2(count_right - count_galley.size().x, header_bar.center().y - count_galley.size().y / 2.),
                    count_galley,
                    rgb(0x7c7f86),
                );
            }
        }

        let height = (ui.ctx().content_rect().height() - 180.).clamp(220., 380.);
        let (_, body) = ui.allocate_space(vec2(WIDTH, height));
        let (left, right) = body.split_left_right_at_x(body.left() + LIST);
        let p = ui.painter();
        p.rect_filled(left, 0., PANEL);
        p.rect_filled(right, 0., rgb(0x17181a));
        p.vline(right.left() + 0.5, body.y_range(), Stroke::new(1_f32, rgb(0x2b2d31)));

        self.list(&mut pane(ui, left, "platforms"), reveal && !ui.is_sizing_pass());
        self.details(&mut pane(ui, right, "platform"));
        self.footer(ui, app)
    }

    /// Search-first top bar: search/URL input, optional `Open link` button, and clear/close ×.
    fn search_header(&mut self, ui: &mut Ui) -> (Rect, Response, bool, bool, bool, bool) {
        let id = ui.make_persistent_id("more-boards-search");
        let typed = link(&self.query);
        let (mut open, mut step) = (false, 0);
        if ui.memory(|m| m.has_focus(id)) {
            ui.input_mut(|i| {
                step = i.consume_key(Modifiers::NONE, Key::ArrowDown) as isize
                    - i.consume_key(Modifiers::NONE, Key::ArrowUp) as isize;
                open = typed.is_some() && i.consume_key(Modifiers::NONE, Key::Enter);
            });
        }

        let (bar, _) = ui.allocate_exact_size(vec2(WIDTH, HEADER_HEIGHT), Sense::hover());
        let p = ui.painter().clone();
        p.rect_filled(bar, CornerRadius { nw: 3, ne: 3, ..Default::default() }, HEADER);
        p.hline(bar.x_range(), bar.bottom() - 0.5, Stroke::new(1_f32, rgb(0x2e3034)));

        let action_rect = Rect::from_center_size(pos2(bar.right() - 24., bar.center().y), Vec2::splat(24.));
        let has_query = !self.query.is_empty();
        let show_action = has_query || self.question == Question::None;
        let mut closed = false;
        let mut cleared = false;
        if show_action {
            let hint = if has_query { "Clear search" } else { "Close (Esc)" };
            let res = ui
                .interact(action_rect, id.with(if has_query { "clear" } else { "close" }), Sense::click())
                .on_hover_cursor(CursorIcon::PointingHand)
                .on_hover_text(hint);
            res.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, hint));
            let hot = res.hovered() || res.has_focus();
            if hot {
                p.rect_filled(action_rect, 2., rgb(0x2b2d31));
            }
            text(&p, action_rect.center(), Align2::CENTER_CENTER, "×", 15., if hot { INK } else { ICON });
            if res.clicked() {
                if has_query {
                    self.query.clear();
                    self.feedback.clear();
                    cleared = true;
                } else {
                    closed = true;
                }
            }
        }

        let right_reserve = if typed.is_some() {
            let btn_w = 82.;
            let btn_rect =
                Align2::RIGHT_CENTER.anchor_size(pos2(action_rect.left() - 8., bar.center().y), vec2(btn_w, 25.));
            let idle = self.loading.is_none();
            let mut btn_ui = pane(ui, btn_rect, "open-link-btn");
            open |= quiet_button(&mut btn_ui, "Open link", btn_w, idle, true).clicked();
            btn_w + 18.
        } else {
            p.layout_no_wrap(self.count(), FontId::monospace(11.), rgb(0x7c7f86)).size().x.max(76.) + 20.
        };

        let field_rect = Rect::from_min_max(
            pos2(bar.left() + TEXT_X, bar.top() + 7.),
            pos2((action_rect.left() - right_reserve).max(bar.left() + TEXT_X + 80.), bar.bottom() - 7.),
        );
        let edit = pane(ui, field_rect, "more-boards-input").add(
            TextEdit::singleline(&mut self.query)
                .id(id)
                .char_limit(1024)
                .font(FontId::monospace(13.))
                .hint_text(RichText::new("Search boards, or paste a link from their maker…").color(rgb(0x7c7f86)))
                .frame(false)
                .desired_width(field_rect.width())
                .min_size(field_rect.size())
                .vertical_align(Align::Center),
        );
        if self.focus {
            edit.request_focus();
            self.focus = ui.is_sizing_pass();
        }
        let mut reveal = edit.changed();
        if edit.changed() {
            self.feedback.clear();
            self.search();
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

        if step != 0 && !self.found.is_empty() {
            let next = self.row.saturating_add_signed(step).min(self.found.len() - 1);
            if next != self.row {
                self.select(next);
                reveal = true;
            }
        }
        let updated_typed = link(&self.query);
        if open
            && self.loading.is_none()
            && let Some(address) = updated_typed.clone()
        {
            self.filter = Filter::All;
            self.fetch(ui.ctx(), Some(address));
        }
        let hide_count = typed.is_some() || updated_typed.is_some();
        (bar, edit, closed, cleared, hide_count, reveal)
    }

    /// Quiet underline tabs (`All`, `Added`, `Links`) and right-aligned `Update lists` / `Get Arduino’s list`.
    fn subbar(&mut self, ui: &mut Ui) -> bool {
        let old = self.filter;
        let (bar, _) = ui.allocate_exact_size(vec2(WIDTH, SUBBAR_HEIGHT), Sense::hover());
        let p = ui.painter();
        p.rect_filled(bar, 0., PANEL);
        p.hline(bar.x_range(), bar.bottom() - 0.5, Stroke::new(1_f32, rgb(0x292b2f)));

        let mut x = bar.left() + 16.;
        for (filter, label) in [(Filter::All, "All"), (Filter::Added, "Added"), (Filter::Links, "Links")] {
            let active = self.filter == filter;
            let text_w = p.layout_no_wrap(label.into(), FontId::monospace(11.5), INK).size().x;
            let rect = Rect::from_min_max(pos2(x, bar.top()), pos2(x + text_w, bar.bottom()));
            let hit = rect.expand2(vec2(4., 0.));
            let res = ui
                .interact(hit, ui.id().with(("more-boards-tab", label)), Sense::click())
                .on_hover_cursor(CursorIcon::PointingHand);
            res.widget_info(|| WidgetInfo::selected(WidgetType::RadioButton, true, active, label));
            if res.has_focus() {
                p.rect_stroke(hit.shrink2(vec2(0., 3.)), 2., BUTTON_BORDER, StrokeKind::Inside);
            }
            let color = if active {
                INK
            } else if res.hovered() || res.has_focus() {
                rgb(0xd0d2d6)
            } else {
                DETAIL
            };
            text(p, rect.center(), Align2::CENTER_CENTER, label, 11.5, color);
            if active {
                let line =
                    Rect::from_min_max(pos2(rect.left(), bar.bottom() - 2.), pos2(rect.right(), bar.bottom()));
                p.rect_filled(line, 0., SIM);
            }
            if res.clicked() {
                self.filter = filter;
            }
            x += text_w + 16.;
        }

        // With nothing to show on All, the button is in the empty list state.
        if self.lists.arduino.is_some() || !self.found.is_empty() || self.filter != Filter::All {
            let idle = self.loading.is_none();
            let label = match (idle, self.lists.arduino.is_some()) {
                (false, _) => "Updating…",
                (_, true) => "Update lists",
                (_, false) => "Get Arduino’s list",
            };
            let w = (p.layout_no_wrap(label.into(), FontId::monospace(11.), INK).size().x + 28.).ceil();
            let rect = Align2::RIGHT_CENTER.anchor_size(pos2(bar.right() - 10., bar.center().y), vec2(w, 22.));
            let sense = if idle { Sense::click() } else { Sense::hover() };
            let mut res = ui.interact(rect, ui.id().with("more-boards-update"), sense);
            res.widget_info(|| WidgetInfo::labeled(WidgetType::Button, idle, label));
            if idle {
                res = res.on_hover_cursor(CursorIcon::PointingHand);
            }
            let hot = idle && (res.hovered() || res.has_focus());
            if hot {
                p.rect(rect, 2., rgb(0x25272b), Stroke::new(1_f32, BORDER), StrokeKind::Inside);
            }
            let fg = if !idle {
                rgb(0x6c6e74)
            } else if hot {
                INK
            } else {
                DETAIL
            };
            paint_chat_icon(p, pos2(rect.left() + 11., rect.center().y), ChatIcon::Refresh, fg);
            text(p, pos2(rect.left() + 21., rect.center().y), Align2::LEFT_CENTER, label, 11., fg);
            if res.clicked() {
                self.fetch(ui.ctx(), None);
            }
        }
        old != self.filter
    }

    fn list(&mut self, ui: &mut Ui, reveal: bool) {
        if let Some(job) = &self.loading
            && self.found.is_empty()
        {
            Frame::NONE.inner_margin(Margin::symmetric(16, 14)).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.;
                    ui.spinner();
                    let received = job.received();
                    let text = if received > 0 {
                        format!("Getting the list… {} kB", received / 1000)
                    } else {
                        "Loading…".into()
                    };
                    ui.label(RichText::new(text).size(12.).color(DETAIL));
                });
            });
            return;
        }
        if self.found.is_empty() {
            let unread = link(&self.query).is_some();
            let hint = if unread {
                "Open the link to see its boards."
            } else if self.filter != Filter::All && self.query.trim().is_empty() {
                match self.filter {
                    Filter::Added => "No added board packages yet.",
                    Filter::Links => "No custom board links yet. Paste a maker link above.",
                    Filter::All => unreachable!(),
                }
            } else if self.lists.arduino.is_none() && self.query.trim().is_empty() {
                "Arduino keeps a list of its own boards and those of partners.\n\nMany other makers have a link for \
                 the Arduino IDE on their website. Paste it above."
            } else if self.lists.arduino.is_none() {
                "Nothing found. Arduino’s list may have it."
            } else {
                "Nothing found. The website of the maker may have a link for the Arduino IDE. Paste it above."
            };
            Frame::NONE.inner_margin(Margin::symmetric(16, 14)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.add(Label::new(RichText::new(hint).size(12.).color(DETAIL)).wrap());
                if !unread && self.filter == Filter::All && self.lists.arduino.is_none() {
                    ui.add_space(12.);
                    if quiet_button(ui, "Get Arduino’s list", 150., true, true).clicked() {
                        self.fetch(ui.ctx(), None);
                    }
                }
            });
            return;
        }
        let mut clicked = None;
        thin_scroll(ui);
        ScrollArea::vertical().id_salt("rows").auto_shrink([false, false]).show(ui, |ui| {
            ui.spacing_mut().item_spacing = Vec2::ZERO;
            ui.add_space(4.);
            for (at, &index) in self.found.iter().enumerate() {
                let row = &self.rows[index];
                let response = platform_row(ui, row, at == self.row);
                if reveal && at == self.row {
                    response.scroll_to_me_animation(None, style::ScrollAnimation::none());
                }
                if response.clicked() {
                    clicked = Some(at);
                }
            }
            ui.add_space(4.);
        });
        if let Some(at) = clicked {
            self.feedback.clear();
            self.select(at);
        }
    }

    fn details(&mut self, ui: &mut Ui) {
        let Some(row) = self.selected() else {
            return;
        };
        let mut release = self.release;
        thin_scroll(ui);
        ScrollArea::vertical().id_salt("details").auto_shrink([false, true]).show(ui, |ui| {
            Frame::NONE.inner_margin(Margin::symmetric(16, 15)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing = vec2(8., 10.);
                if self.question == Question::Trust {
                    let host = Address::parse(&row.source).map(|a| a.host().header()).unwrap_or_default();
                    ui.label(RichText::new("Do you trust this link?").size(13.5).color(Color32::WHITE));
                    ui.add(Label::new(RichText::new(&row.source).size(11.).color(SIM)).wrap().selectable(true));
                    amber_card(
                        ui,
                        "Boards from a link bring their own programs. These run on this computer with all your \
                         rights whenever you build a sketch for such a board or the code helper reads one.",
                    );
                    ui.add(
                        Label::new(
                            RichText::new(format!(
                                "SiFlux cannot check what they do. Only go on if you trust the people behind \
                                 {host}. SiFlux asks once for each link."
                            ))
                            .size(11.5)
                            .color(MUTED),
                        )
                        .wrap(),
                    );
                    return;
                }

                // Title + status pill + maker.
                let (pill_label, pill_bg, pill_fg) = match (&row.installed, row.old) {
                    (Some(Installed { platform: Some(_), .. }), _) => {
                        ("Added", Color32::from_rgba_unmultiplied(0x52, 0xdc, 0x99, 31), GREEN)
                    }
                    (Some(_), _) => {
                        ("Needs attention", Color32::from_rgba_unmultiplied(0xdf, 0xbf, 0x93, 28), AMBER)
                    }
                    (None, true) => ("Old", Color32::from_rgba_unmultiplied(0xdf, 0xbf, 0x93, 24), AMBER),
                    (None, false) => ("Available", rgb(0x23252a), DETAIL),
                };
                platform_heading(ui, &row.name, pill_label, pill_bg, pill_fg);
                ui.add_space(-6.);
                ui.add(Label::new(RichText::new(format!("by {}", row.maker)).size(11.5).color(DETAIL)).wrap());

                if self.question == Question::Remove {
                    amber_card(
                        ui,
                        "This removes the boards with their compilers. Your projects stay, and you can add the \
                         boards again.",
                    );
                    return;
                }
                if row.installed.as_ref().is_some_and(|installed| installed.platform.is_none()) {
                    amber_card(
                        ui,
                        "These files are damaged or from another version of SiFlux. Remove them, then add them again.",
                    );
                    return;
                }
                if row.offer.is_none() && row.installed.is_none() {
                    ui.add(Label::new(RichText::new(&row.source).size(11.).color(DETAIL)).wrap());
                    amber_card(ui, "SiFlux cannot read its copy of this list. Update the lists, or forget the link.");
                    return;
                }
                let Some(offer) = row.offer() else {
                    if let Some(version) = row.version() {
                        ui.label(RichText::new(format!("Version {version}")).size(11.5).color(DETAIL));
                    }
                    boards_card(
                        ui,
                        row.installed.iter().filter_map(|i| i.platform).flat_map(|p| p.boards()).map(|b| b.name),
                    );
                    return;
                };

                // Metadata card: Version first so Downloads/Status, warnings and boards reflect changes immediately.
                let mut size_error = None;
                Frame::NONE
                    .fill(PAPER)
                    .stroke(Stroke::new(1_f32, rgb(0x282a2f)))
                    .corner_radius(3)
                    .inner_margin(Margin::symmetric(11, 9))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.spacing_mut().item_spacing.y = 8.;

                        ui.spacing_mut().interact_size.y = 25.;
                        ui.horizontal(|ui| {
                            ui.label(RichText::new("Version").size(11.).color(rgb(0x7c7f86)));
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                let combo_w = ui.available_width().min(196.);
                                ui.allocate_ui_with_layout(
                                    vec2(combo_w, 25.),
                                    Layout::left_to_right(Align::Center),
                                    |ui| {
                                        let list = ComboBox::from_id_salt("version")
                                            .width(combo_w)
                                            .height(300.)
                                            .truncate()
                                            .selected_text(
                                                RichText::new(&offer.releases[release].version).size(11.5).color(INK),
                                            );
                                        drop_down(ui, list, |ui| {
                                            for (at, one) in offer.releases.iter().enumerate() {
                                                let installed = row.version() == Some(&one.version);
                                                let label = if installed {
                                                    format!("{} · installed", one.version)
                                                } else {
                                                    one.version.clone()
                                                };
                                                if option_row(ui, at == release, &label).clicked() {
                                                    release = at;
                                                }
                                            }
                                        });
                                    },
                                );
                            });
                        });

                        let chosen = &offer.releases[release];
                        let download_text = if row.version() != Some(&chosen.version) {
                            let choice = Choice {
                                source: row.source.clone(),
                                list: row.offer.as_ref().map(|(list, _)| list.clone()).unwrap_or_default(),
                                offer: offer.clone(),
                                release,
                            };
                            match choice.size(self.lists.arduino.as_deref()) {
                                Ok((..1_000_000, true)) => Some("less than 1 MB".into()),
                                Ok((bytes, true)) => Some(size(bytes)),
                                Ok((bytes, false)) => Some(format!("at least {}", size(bytes))),
                                Err(e) => {
                                    size_error = Some(e.to_string());
                                    None
                                }
                            }
                        } else {
                            None
                        };

                        ui.spacing_mut().interact_size.y = 18.;
                        if let Some(dl) = &download_text {
                            ui.horizontal(|ui| {
                                ui.label(RichText::new("Downloads").size(11.).color(rgb(0x7c7f86)));
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    ui.label(RichText::new(dl).size(11.5).color(rgb(0xcfd1d5)));
                                });
                            });
                        } else if let Some(installed_ver) = row.version() {
                            ui.horizontal(|ui| {
                                ui.label(RichText::new("Status").size(11.).color(rgb(0x7c7f86)));
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    ui.label(
                                        RichText::new(format!("Version {installed_ver} installed"))
                                            .size(11.5)
                                            .color(rgb(0xcfd1d5)),
                                    );
                                });
                            });
                        }

                        ui.horizontal(|ui| {
                            ui.label(RichText::new("Source").size(11.).color(rgb(0x7c7f86)));
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                let (label, url) = if row.source == SIGNED {
                                    ("Arduino’s signed list", ARDUINO_SITE)
                                } else {
                                    (row.source.as_str(), row.source.as_str())
                                };
                                let max_w = ui.available_width().max(60.);
                                if source_link(ui, label, max_w).on_hover_text(url).clicked() {
                                    ui.ctx().open_url(OpenUrl::new_tab(url));
                                }
                            });
                        });
                    });

                let chosen = &offer.releases[release];

                if let Some(err) = size_error {
                    amber_card(ui, &err);
                }
                if let Some(rival) = self.rival() {
                    let from = if rival.source == SIGNED { "Arduino’s list" } else { &rival.source };
                    amber_card(ui, &format!("This replaces version {} of the same boards from {from}.", rival.version));
                }
                if chosen.old {
                    amber_card(ui, "Its makers no longer look after this.");
                }
                if let Some(family) = built_in(offer) {
                    let sim = if family == Family::Esp8266 { "" } else { " and simulates" };
                    ui.add(
                        Label::new(
                            RichText::new(format!(
                                "SiFlux already builds{sim} common {} boards without this.",
                                family.name()
                            ))
                            .size(11.5)
                            .color(DETAIL),
                        )
                        .wrap(),
                    );
                }
                boards_card(ui, chosen.boards.iter().map(String::as_str));
            });
        });
        self.release = release;
    }

    /// What can be done with the choice, and what happened.
    fn footer(&mut self, ui: &mut Ui, app: &mut App) -> bool {
        let mut keep = true;
        let question = self.question;
        let idle = self.loading.is_none();
        let row = self.selected();
        let installed = row.and_then(|row| row.installed.clone());
        let release = row.and_then(Row::offer).and_then(|offer| offer.releases.get(self.release));
        let differs = release.is_some_and(|release| row.and_then(Row::version) != Some(&release.version));
        let offered = release.is_some();
        let works = differs && self.choice().is_some_and(|c| c.size(self.lists.arduino.as_deref()).is_ok());
        let source = row.map(|row| row.source.clone()).unwrap_or_default();
        let is_link = self.lists.links.iter().any(|link| link.url == source);
        let replaces = self.rival().is_some();

        let top = ui.cursor().top();
        let frame = Frame::NONE
            .fill(FIELD)
            .corner_radius(CornerRadius { sw: 3, se: 3, ..Default::default() })
            .inner_margin(Margin { left: 16, right: 12, top: 8, bottom: 8 })
            .show(ui, |ui| {
                ui.set_width(WIDTH - 28.);
                if !self.feedback.is_empty() {
                    ui.add(Label::new(RichText::new(&self.feedback).size(11.5).color(INK)).wrap());
                    ui.add_space(7.);
                }
                ui.allocate_ui_with_layout(vec2(WIDTH - 28., 25.), Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 8.;
                    match question {
                        Question::Trust => {
                            if quiet_button(ui, "Trust and add", 122., true, true).clicked() {
                                self.allow();
                            } else if quiet_button(ui, "Back", 62., true, false).clicked() {
                                self.question = Question::None;
                            }
                        }
                        Question::Remove => {
                            if danger_confirm_button(ui, "Remove", 74.).clicked() {
                                if let Some(installed) = &installed {
                                    self.feedback.clear();
                                    self.start(install::remove(&installed.folder));
                                }
                            } else if quiet_button(ui, "Keep", 62., true, false).clicked() {
                                self.question = Question::None;
                            }
                        }
                        Question::None => {
                            if let Some(platform) =
                                installed.as_ref().and_then(|i| i.platform).filter(|_| !differs)
                            {
                                if quiet_button(ui, "Choose a board…", 132., true, true).clicked() {
                                    app.dialog = Some(Dialog::Board(Picker::of(app, platform)));
                                    keep = false;
                                }
                            } else if offered {
                                let label = match (installed.is_some(), replaces) {
                                    (true, _) => "Change version",
                                    (_, true) => "Replace boards",
                                    _ => "Add boards",
                                };
                                let w = (ui
                                    .painter()
                                    .layout_no_wrap(label.into(), FontId::monospace(11.5), INK)
                                    .size()
                                    .x
                                    + 24.)
                                    .ceil()
                                    .max(108.);
                                if quiet_button(ui, label, w, works && idle, true).clicked() {
                                    self.add();
                                }
                            }
                            if quiet_button(ui, "Close", 62., true, false).clicked() {
                                keep = false;
                            }
                            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                                if installed.is_some() {
                                    if danger_ghost_button(ui, "Remove…", true).clicked() {
                                        self.question = Question::Remove;
                                        self.feedback.clear();
                                    }
                                } else if is_link && danger_ghost_button(ui, "Forget link", idle).clicked() {
                                    match Store::new(&self.root).forget(&source) {
                                        Ok(()) => {
                                            self.lists.links.retain(|link| link.url != source);
                                            self.query.clear();
                                            self.collect();
                                        }
                                        Err(e) => self.feedback = format!("Cannot forget this link. {e}"),
                                    }
                                }
                            });
                        }
                    }
                });
            });
        ui.painter().hline(frame.response.rect.x_range(), top + 0.5, Stroke::new(1_f32, rgb(0x2b2d31)));
        keep
    }
}

/// The boards that SiFlux has without adding anything.
fn built_in(offer: &Offer) -> Option<Family> {
    match (offer.packager.as_str(), offer.architecture.as_str()) {
        ("arduino", "avr") => Some(Family::Avr),
        ("esp32", "esp32") => Some(Family::Esp32),
        ("esp8266", "esp8266") => Some(Family::Esp8266),
        _ => None,
    }
}

fn titled_header(ui: &mut Ui, closable: bool) -> bool {
    let header = dialog_header(ui, WIDTH, 40.);
    paint_plus(ui.painter(), header.left_center() + vec2(ICON_X, 0.), 11., MUTED);
    text(ui.painter(), header.left_center() + vec2(TEXT_X, 0.), Align2::LEFT_CENTER, "More boards", 13., INK);
    closable && dialog_close(ui, header, "Close (Esc)").clicked()
}

fn blocked(ui: &mut Ui, app: &mut App, why: &str) -> bool {
    let closed = titled_header(ui, true);
    let mut keep = !closed && !ui.input(|i| i.key_pressed(Key::Escape));
    Frame::NONE.inner_margin(16).show(ui, |ui| {
        ui.set_width(WIDTH - 32.);
        ui.add(Label::new(RichText::new(why).size(12.5).color(MUTED)).wrap());
    });
    let top = ui.cursor().top();
    let frame = Frame::NONE
        .fill(FIELD)
        .corner_radius(CornerRadius { sw: 3, se: 3, ..Default::default() })
        .inner_margin(Margin { left: 16, right: 12, top: 8, bottom: 8 })
        .show(ui, |ui| {
            ui.allocate_ui_with_layout(vec2(WIDTH - 28., 25.), Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 8.;
                if quiet_button(ui, "Compiler setup", 126., true, true).clicked() {
                    app.dialog = Some(Dialog::Setup(Box::new(setup::Status::new(&app.book))));
                    keep = false;
                }
                keep &= !quiet_button(ui, "Close", 62., true, false).clicked();
            });
        });
    ui.painter().hline(frame.response.rect.x_range(), top + 0.5, Stroke::new(1_f32, rgb(0x2b2d31)));
    keep
}

fn platform_heading(ui: &mut Ui, name: &str, pill: &str, pill_bg: Color32, pill_fg: Color32) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.;
        let pill_w =
            (ui.painter().layout_no_wrap(pill.into(), FontId::monospace(10.), pill_fg).size().x + 12.).ceil();
        let font = FontId::monospace(13.5);
        let max_name_w = (ui.available_width() - pill_w - 8.).max(60.);
        let shown = fit_label(ui.painter(), name, &font, max_name_w);
        let elided = shown != name;
        let name_res = ui.label(RichText::new(shown).size(13.5).color(Color32::WHITE));
        if elided {
            name_res.on_hover_text(name);
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let (rect, _) = ui.allocate_exact_size(vec2(pill_w, 18.), Sense::hover());
            ui.painter().rect_filled(rect, 2., pill_bg);
            text(ui.painter(), rect.center(), Align2::CENTER_CENTER, pill, 10., pill_fg);
        });
    });
}

fn boards_card<'a>(ui: &mut Ui, names: impl Iterator<Item = &'a str>) {
    let names: Vec<_> = names.collect();
    if names.is_empty() {
        return;
    }
    Frame::NONE
        .fill(PAPER)
        .stroke(Stroke::new(1_f32, rgb(0x282a2f)))
        .corner_radius(3)
        .inner_margin(Margin::symmetric(11, 9))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 7.;
            ui.label(RichText::new(format!("Boards · {}", names.len())).size(11.).color(rgb(0x7c7f86)));
            let max_w = ui.available_width();
            let font = FontId::monospace(11.);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(5., 5.);
                for name in names {
                    let shown = fit_label(ui.painter(), name, &font, (max_w - 14.).max(20.));
                    let elided = shown != name;
                    let galley = ui.painter().layout_no_wrap(shown, font.clone(), rgb(0xcfd1d5));
                    let chip_size = vec2((galley.size().x + 14.).ceil().min(max_w), (galley.size().y + 6.).ceil());
                    let (rect, res) = ui.allocate_exact_size(chip_size, Sense::hover());
                    let p = ui.painter();
                    p.rect(rect, 2., rgb(0x1c1e22), Stroke::new(1_f32, rgb(0x2a2c32)), StrokeKind::Inside);
                    p.galley(
                        pos2(rect.left() + 7., rect.center().y - galley.size().y / 2.),
                        galley,
                        rgb(0xcfd1d5),
                    );
                    if elided {
                        res.on_hover_text(name);
                    }
                }
            });
        });
}

fn platform_row(ui: &mut Ui, row: &Row, selected: bool) -> Response {
    let (r, response) = ui.allocate_exact_size(vec2(ui.available_width(), ROW_HEIGHT), Sense::click());
    response.widget_info(|| WidgetInfo::selected(WidgetType::SelectableLabel, true, selected, &row.name));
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

    let dot_at = pos2(r.left() + 19., r.top() + 15.5);
    match (&row.installed, row.old) {
        (Some(Installed { platform: Some(_), .. }), _) => {
            p.circle_filled(dot_at, 3., GREEN);
        }
        (Some(_), _) => {
            p.circle_filled(dot_at, 3., AMBER);
        }
        (None, true) => {
            p.circle_filled(dot_at, 3., rgb(0x5b5e66));
        }
        (None, false) => {
            p.circle_stroke(dot_at, 2.8, Stroke::new(1.2_f32, rgb(0x5f636b)));
        }
    }

    let name_font = FontId::monospace(12.5);
    let shown_name = fit_label(p, &row.name, &name_font, (r.width() - 44.).max(20.));
    p.text(
        pos2(r.left() + 30., r.top() + 15.5),
        Align2::LEFT_CENTER,
        shown_name,
        name_font,
        if selected { Color32::WHITE } else { INK },
    );

    let (state_label, state_color) = match (&row.installed, row.old) {
        (Some(Installed { platform: Some(_), .. }), _) => ("Added", GREEN),
        (Some(_), _) => ("Needs attention", AMBER),
        (None, true) => ("Old", if selected { rgb(0xa9bee0) } else { rgb(0x7c7f86) }),
        _ => ("", DETAIL),
    };
    let state_w = if state_label.is_empty() {
        0.
    } else {
        p.layout_no_wrap(state_label.into(), FontId::monospace(10.5), state_color).size().x + 10.
    };
    let maker_font = FontId::monospace(10.5);
    let maker_color = if selected { rgb(0xa9bee0) } else { rgb(0x7c7f86) };
    let shown_maker = fit_label(p, &row.maker, &maker_font, (r.width() - 44. - state_w).max(20.));
    p.text(pos2(r.left() + 30., r.top() + 32.), Align2::LEFT_CENTER, shown_maker, maker_font, maker_color);
    if !state_label.is_empty() {
        text(p, pos2(r.right() - 14., r.top() + 32.), Align2::RIGHT_CENTER, state_label, 10.5, state_color);
    }
    response.on_hover_cursor(CursorIcon::PointingHand)
}

fn amber_card(ui: &mut Ui, message: &str) {
    Frame::NONE
        .fill(Color32::from_rgba_unmultiplied(0xdf, 0xbf, 0x93, 20))
        .stroke(Stroke::new(1_f32, Color32::from_rgba_unmultiplied(0xdf, 0xbf, 0x93, 56)))
        .corner_radius(3)
        .inner_margin(Margin::symmetric(10, 8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.add(Label::new(RichText::new(message).size(11.5).color(AMBER)).wrap());
        });
}

fn source_link(ui: &mut Ui, label: &str, max_width: f32) -> Response {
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

fn quiet_button(ui: &mut Ui, label: &str, width: f32, enabled: bool, primary: bool) -> Response {
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, mut res) = ui.allocate_exact_size(vec2(width, 25.), sense);
    res.widget_info(|| WidgetInfo::labeled(WidgetType::Button, enabled, label));
    if enabled {
        res = res.on_hover_cursor(CursorIcon::PointingHand);
    }
    let hot = enabled && (res.hovered() || res.has_focus());
    let active = enabled && res.is_pointer_button_down_on();
    let (fill, stroke, fg) = if !enabled {
        (rgb(0x1b1d20), Stroke::new(1_f32, rgb(0x2b2d32)), rgb(0x5d6068))
    } else if primary {
        if active {
            (rgb(0x2d3036), Stroke::new(1_f32, rgb(0x5a5d64)), Color32::WHITE)
        } else if hot {
            (rgb(0x33363c), Stroke::new(1_f32, rgb(0x5a5d64)), Color32::WHITE)
        } else {
            (rgb(0x282a2f), Stroke::new(1_f32, rgb(0x45474c)), INK)
        }
    } else if active {
        (rgb(0x26282d), Stroke::new(1_f32, rgb(0x4a4c52)), INK)
    } else if hot {
        (rgb(0x27292e), Stroke::new(1_f32, rgb(0x45474d)), INK)
    } else {
        (rgb(0x1d1f23), Stroke::new(1_f32, rgb(0x2e3035)), rgb(0x9b9fa6))
    };
    let p = ui.painter();
    p.rect(rect, 2., fill, stroke, StrokeKind::Inside);
    text(p, rect.center(), Align2::CENTER_CENTER, label, 11.5, fg);
    res
}

fn danger_ghost_button(ui: &mut Ui, label: &str, enabled: bool) -> Response {
    let w = (ui.painter().layout_no_wrap(label.into(), FontId::monospace(11.5), MUTED).size().x + 20.).ceil();
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, mut res) = ui.allocate_exact_size(vec2(w, 25.), sense);
    res.widget_info(|| WidgetInfo::labeled(WidgetType::Button, enabled, label));
    if enabled {
        res = res.on_hover_cursor(CursorIcon::PointingHand);
    }
    let hot = enabled && (res.hovered() || res.has_focus());
    let p = ui.painter();
    if hot {
        p.rect(rect, 2., rgb(0x321f23), Stroke::new(1_f32, rgb(0x62353c)), StrokeKind::Inside);
    }
    let fg = if !enabled {
        rgb(0x5d6068)
    } else if hot {
        rgb(0xf0b4b6)
    } else {
        rgb(0x9b9fa6)
    };
    text(p, rect.center(), Align2::CENTER_CENTER, label, 11.5, fg);
    res
}

fn danger_confirm_button(ui: &mut Ui, label: &str, width: f32) -> Response {
    let (rect, res) = ui.allocate_exact_size(vec2(width, 25.), Sense::click());
    res.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, label));
    let hot = res.hovered() || res.has_focus();
    let (fill, stroke, fg) = if hot {
        (rgb(0x4a272d), Stroke::new(1_f32, rgb(0xc9525a)), Color32::WHITE)
    } else {
        (rgb(0x3a2024), Stroke::new(1_f32, rgb(0x6c353d)), rgb(0xf0b4b6))
    };
    let p = ui.painter();
    p.rect(rect, 2., fill, stroke, StrokeKind::Inside);
    text(p, rect.center(), Align2::CENTER_CENTER, label, 11.5, fg);
    res.on_hover_cursor(CursorIcon::PointingHand)
}

#[cfg(test)]
mod tests;
