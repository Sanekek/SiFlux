//! The window that adds boards from Arduino's list or from a link. SiFlux can build for them, but knows nothing
//! else about them.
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

const WIDTH: f32 = 700.;
const LIST: f32 = 286.;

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
            None => terms.iter().all(|term| row.words.contains(term)),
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
                Frame::NONE.inner_margin(16).show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 8.;
                    job.show(ui);
                    if self.leaving {
                        let what = if removed { "Wait until this is done" } else { "Cancel first" };
                        ui.colored_label(AMBER, format!("{what}, then close SiFlux."));
                    }
                    ui.ctx().request_repaint_after(Duration::from_millis(100));
                    if !removed && (ui.button("Cancel").clicked() || ui.input(|i| i.key_pressed(Key::Escape))) {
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
        ui.spacing_mut().item_spacing = vec2(8., 0.);
        let header = dialog_header(ui, WIDTH, 42.);
        paint_plus(ui.painter(), header.left_center() + vec2(24., 0.), 12., MUTED);
        text(ui.painter(), header.left_center() + vec2(43., 0.), Align2::LEFT_CENTER, "More boards", 13., INK);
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
        self.search_bar(ui);
        let height = (ui.ctx().content_rect().height() - 190.).clamp(200., 380.);
        let (_, body) = ui.allocate_space(vec2(ui.available_width(), height));
        let (left, right) = body.split_left_right_at_x(body.left() + LIST);
        let p = ui.painter();
        p.rect_filled(right, 0., rgb(0x18191b));
        p.hline(body.x_range(), body.top() + 0.5, SEP);
        p.vline(right.left() + 0.5, body.y_range(), SEP);
        p.hline(body.x_range(), body.bottom() - 0.5, SEP);
        self.list(&mut pane(ui, left.shrink2(vec2(8., 9.)), "platforms"));
        self.details(&mut pane(ui, right.shrink2(vec2(18., 14.)), "platform"));
        self.footer(ui, app)
    }

    fn search_bar(&mut self, ui: &mut Ui) {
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
        Frame::NONE.inner_margin(Margin::symmetric(14, 13)).show(ui, |ui| {
            ui.horizontal(|ui| {
                let button = if typed.is_some() { 106. } else { 0. };
                let size = vec2(ui.available_width() - button, 36.);
                let field = search_field(
                    ui,
                    id,
                    &mut self.query,
                    "Search boards, or paste a link from their maker…",
                    size,
                );
                // Request focus after creating the field so that the click that opened this cannot dismiss it.
                if self.focus {
                    field.request_focus();
                    self.focus = ui.is_sizing_pass();
                }
                if field.changed() {
                    self.feedback.clear();
                    self.search();
                }
                if typed.is_some() {
                    let idle = self.loading.is_none();
                    open |= ui
                        .add_enabled_ui(idle, |ui| dialog_button(ui, "Open link", 98., true, INK).clicked())
                        .inner;
                }
            });
        });
        if step != 0 && !self.found.is_empty() {
            self.select(self.row.saturating_add_signed(step).min(self.found.len() - 1));
        }
        if open
            && self.loading.is_none()
            && let Some(address) = typed
        {
            self.fetch(ui.ctx(), Some(address));
        }
    }

    fn list(&mut self, ui: &mut Ui) {
        if let Some(job) = &self.loading
            && self.found.is_empty()
        {
            ui.horizontal(|ui| {
                ui.spinner();
                let received = job.received();
                let text = if received > 0 {
                    format!("Getting the list… {} kB", received / 1000)
                } else {
                    "Loading…".into()
                };
                ui.colored_label(MUTED, text);
            });
            return;
        }
        if self.found.is_empty() {
            let unread = link(&self.query).is_some();
            let hint = if unread {
                "Open the link to see its boards."
            } else if self.lists.arduino.is_none() && self.query.trim().is_empty() {
                "Arduino keeps a list of its own boards and those of partners.\n\nMany other makers have a link for \
                 the Arduino IDE on their website. Paste it above."
            } else if self.lists.arduino.is_none() {
                "Nothing found. Arduino’s list may have it."
            } else {
                "Nothing found. The website of the maker may have a link for the Arduino IDE. Paste it above."
            };
            ui.add_space(6.);
            ui.add(Label::new(RichText::new(hint).size(12.).color(MUTED)).wrap());
            if !unread && self.lists.arduino.is_none() {
                ui.add_space(12.);
                if dialog_button(ui, "Get Arduino’s list", 160., true, INK).clicked() {
                    self.fetch(ui.ctx(), None);
                }
            }
            return;
        }
        let mut clicked = None;
        ui.spacing_mut().scroll = style::ScrollStyle::solid();
        ui.spacing_mut().scroll.bar_width = 5.;
        let widgets = &mut ui.visuals_mut().widgets;
        widgets.inactive.bg_fill = rgb(0x48494c);
        widgets.hovered.bg_fill = rgb(0x696b70);
        widgets.active.bg_fill = rgb(0x85888e);
        ScrollArea::vertical().id_salt("rows").auto_shrink([false, false]).show(ui, |ui| {
            for (at, &index) in self.found.iter().enumerate() {
                let row = &self.rows[index];
                let response = platform_row(ui, row, at == self.row);
                if response.clicked() {
                    clicked = Some(at);
                }
            }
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
        let quiet = |ui: &mut Ui, text: &str| {
            ui.add(Label::new(RichText::new(text).size(12.).color(MUTED)).wrap());
        };
        let warn = |ui: &mut Ui, text: &str| {
            ui.add(Label::new(RichText::new(text).size(12.).color(AMBER)).wrap());
        };
        let mut release = self.release;
        ScrollArea::vertical().id_salt("details").auto_shrink([false, true]).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 7.;
            if self.question == Question::Trust {
                let host = Address::parse(&row.source).map(|a| a.host().header()).unwrap_or_default();
                ui.label(RichText::new("Do you trust this link?").size(15.).color(INK));
                ui.add(Label::new(RichText::new(&row.source).size(12.).color(INK)).wrap());
                warn(
                    ui,
                    "Boards from a link bring their own programs. These run on this computer with all your rights \
                     whenever you build a sketch for such a board or the code helper reads one.",
                );
                quiet(
                    ui,
                    &format!("SiFlux cannot check what they do. Only go on if you trust the people behind {host}. \
                    SiFlux asks once for each link."),
                );
                return;
            }
            ui.add(Label::new(RichText::new(&row.name).size(15.).color(INK)).wrap());
            quiet(ui, &format!("by {}", row.maker));
            if self.question == Question::Remove {
                let again = "This removes the boards with their compilers. Your projects stay, and you can add the \
                             boards again.";
                warn(ui, again);
                return;
            }
            if row.installed.as_ref().is_some_and(|installed| installed.platform.is_none()) {
                warn(ui, "These files are damaged or from another version of SiFlux. Remove them, then add them again.");
                return;
            }
            if row.offer.is_none() && row.installed.is_none() {
                quiet(ui, &row.source);
                warn(ui, "SiFlux cannot read its copy of this list. Update the lists, or forget the link.");
                return;
            }
            let Some(offer) = row.offer() else {
                if let Some(version) = row.version() {
                    quiet(ui, &format!("Version {version}"));
                }
                boards(ui, row.installed.iter().filter_map(|i| i.platform).flat_map(|p| p.boards()).map(|b| b.name));
                return;
            };
            ui.horizontal(|ui| {
                ui.spacing_mut().interact_size.y = 27.;
                quiet(ui, "Version");
                ComboBox::from_id_salt("version")
                    .width(ui.available_width())
                    .height(300.)
                    .truncate()
                    .selected_text(RichText::new(&offer.releases[release].version).size(12.).color(INK))
                    .show_ui(ui, |ui| {
                        for (at, one) in offer.releases.iter().enumerate() {
                            let installed = row.version() == Some(&one.version);
                            let label = if installed { format!("{} · installed", one.version) } else { one.version.clone() };
                            if ui.add(choice(at == release, RichText::new(label).size(12.))).clicked() {
                                release = at;
                            }
                        }
                    });
            });
            let chosen = &offer.releases[release];
            if row.version() != Some(&chosen.version) {
                let choice = Choice {
                    source: row.source.clone(),
                    list: row.offer.as_ref().map(|(list, _)| list.clone()).unwrap_or_default(),
                    offer: offer.clone(),
                    release,
                };
                match choice.size(self.lists.arduino.as_deref()) {
                    Ok((..1_000_000, true)) => quiet(ui, "Downloads less than 1 MB"),
                    Ok((bytes, true)) => quiet(ui, &format!("Downloads {}", size(bytes))),
                    Ok((bytes, false)) => quiet(ui, &format!("Downloads at least {}", size(bytes))),
                    Err(e) => warn(ui, &e.to_string()),
                }
            }
            if let Some(rival) = self.rival() {
                let from = if rival.source == SIGNED { "Arduino’s list" } else { &rival.source };
                warn(ui, &format!("This replaces version {} of the same boards from {from}.", rival.version));
            }
            if chosen.old {
                warn(ui, "Its makers no longer look after this.");
            }
            if let Some(family) = built_in(offer) {
                let sim = if family == Family::Esp8266 { "" } else { " and simulates" };
                quiet(ui, &format!("SiFlux already builds{sim} common {} boards without this.", family.name()));
            }
            let from = if row.source == SIGNED { "From Arduino’s signed list" } else { &row.source };
            quiet(ui, from);
            boards(ui, chosen.boards.iter().map(String::as_str));
        });
        self.release = release;
    }

    /// What can be done with the choice, and what happened.
    fn footer(&mut self, ui: &mut Ui, app: &mut App) -> bool {
        let mut keep = true;
        if !self.feedback.is_empty() {
            Frame::NONE.inner_margin(Margin { left: 14, right: 14, top: 10, bottom: 0 }).show(ui, |ui| {
                ui.add(Label::new(RichText::new(&self.feedback).size(12.).color(INK)).wrap());
            });
        }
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
        Frame::NONE.inner_margin(Margin::symmetric(14, 13)).show(ui, |ui| {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| match self.question {
                Question::Trust => {
                    if dialog_button(ui, "Trust and add", 130., true, INK).clicked() {
                        self.allow();
                    } else if dialog_button(ui, "Back", 74., false, MUTED).clicked() {
                        self.question = Question::None;
                    }
                }
                Question::Remove => {
                    if dialog_button(ui, "Remove", 85., true, INK).clicked() {
                        if let Some(installed) = &installed {
                            self.feedback.clear();
                            self.start(install::remove(&installed.folder));
                        }
                    } else if dialog_button(ui, "Keep", 74., false, MUTED).clicked() {
                        self.question = Question::None;
                    }
                }
                Question::None => {
                    if let Some(platform) = installed.as_ref().and_then(|i| i.platform).filter(|_| !differs) {
                        if dialog_button(ui, "Choose a board…", 140., true, INK).clicked() {
                            app.dialog = Some(Dialog::Board(Picker::of(app, platform)));
                            keep = false;
                        }
                    } else if offered {
                        let label = match (installed.is_some(), replaces) {
                            (true, _) => "Change version",
                            (_, true) => "Replace boards",
                            _ => "Add boards",
                        };
                        let button =
                            ui.add_enabled_ui(works && idle, |ui| dialog_button(ui, label, 130., true, INK));
                        if button.inner.clicked() {
                            self.add();
                        }
                    }
                    if dialog_button(ui, "Close", 74., false, MUTED).clicked() {
                        keep = false;
                    }
                    if installed.is_some() {
                        if dialog_button(ui, "Remove…", 85., false, MUTED).clicked() {
                            self.question = Question::Remove;
                            self.feedback.clear();
                        }
                    } else if is_link
                        // An update would bring it back.
                        && ui.add_enabled_ui(idle, |ui| dialog_button(ui, "Forget link", 100., false, MUTED)).inner.clicked()
                    {
                        match Store::new(&self.root).forget(&source) {
                            Ok(()) => {
                                self.lists.links.retain(|link| link.url != source);
                                self.query.clear();
                                self.collect();
                            }
                            Err(e) => self.feedback = format!("Cannot forget this link. {e}"),
                        }
                    }
                    // With nothing to show, the button is in the list.
                    if self.lists.arduino.is_some() || !self.found.is_empty() {
                        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                            let (label, width) = match (idle, self.lists.arduino.is_some()) {
                                (false, _) => ("Updating…", 108.),
                                (_, true) => ("Update lists", 108.),
                                (_, false) => ("Get Arduino’s list", 150.),
                            };
                            let button =
                                ui.add_enabled_ui(idle, |ui| dialog_button(ui, label, width, false, MUTED));
                            if button.inner.clicked() {
                                self.fetch(ui.ctx(), None);
                            }
                        });
                    }
                }
            });
        });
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

fn blocked(ui: &mut Ui, app: &mut App, why: &str) -> bool {
    let mut keep = !ui.input(|i| i.key_pressed(Key::Escape));
    Frame::NONE.inner_margin(16).show(ui, |ui| {
        ui.add(Label::new(why).wrap());
        ui.add_space(14.);
        ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
            if dialog_button(ui, "Compiler setup", 130., true, INK).clicked() {
                app.dialog = Some(Dialog::Setup(Box::new(setup::Status::new(&app.book))));
                keep = false;
            }
            keep &= !dialog_button(ui, "Close", 74., false, MUTED).clicked();
        });
    });
    keep
}

fn boards<'a>(ui: &mut Ui, names: impl Iterator<Item = &'a str>) {
    let names: Vec<_> = names.collect();
    ui.add_space(3.);
    if names.is_empty() {
        return;
    }
    ui.label(RichText::new(format!("Boards · {}", names.len())).size(12.).color(MUTED));
    for name in names {
        ui.add(Label::new(RichText::new(name).size(12.).color(INK)).wrap());
    }
}

fn platform_row(ui: &mut Ui, row: &Row, selected: bool) -> Response {
    let (r, response) = ui.allocate_exact_size(vec2(ui.available_width(), 44.), Sense::click());
    response.widget_info(|| WidgetInfo::selected(WidgetType::SelectableLabel, true, selected, &row.name));
    if !ui.is_rect_visible(r) {
        return response;
    }
    let p = ui.painter();
    if selected || response.hovered() || response.has_focus() {
        p.rect_filled(r, 2., if selected { rgb(0x313337) } else { rgb(0x292a2d) });
    }
    if selected {
        let mark = Rect::from_center_size(r.left_center() + vec2(1., 0.), vec2(2., r.height()));
        p.rect_filled(mark, 1., rgb(0xc9cbd0));
    }
    let state = match (&row.installed, row.old) {
        (Some(Installed { platform: Some(_), .. }), _) => ("Added", GREEN),
        (Some(_), _) => ("Needs attention", AMBER),
        (None, true) => ("Old", MUTED),
        _ => ("", MUTED),
    };
    let width = r.width() - 20.;
    let at = r.left_top() + vec2(10., 14.);
    let name = fit_label(p, &row.name, &FontId::monospace(13.), width);
    text(p, at, Align2::LEFT_CENTER, &name, 13., if selected { Color32::WHITE } else { INK });
    let state_width = state.0.chars().count() as f32 * 7.;
    let maker = fit_label(p, &row.maker, &FontId::monospace(11.), width - state_width - 8.);
    text(p, at + vec2(0., 17.), Align2::LEFT_CENTER, &maker, 11., MUTED);
    text(p, r.right_top() + vec2(-10., 31.), Align2::RIGHT_CENTER, state.0, 11., state.1);
    response
}

#[cfg(test)]
mod tests;
