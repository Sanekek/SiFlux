//! The window that adds boards from Arduino's list or from a link. SiFlux can build for them, but knows nothing
//! else about them.
//!
//! Submodules: `install`, `list`, `store`, `view` and `widgets`.
mod install;
mod list;
mod store;
mod view;
mod widgets;
use widgets::*;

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
}

#[cfg(test)]
mod tests;
