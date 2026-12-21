//! The Library catalog tab: search on the left, one library's details on the right.
use super::{
    Catalog, TAB, Version, date,
    net::{self, Fetched, Pick, Transfer},
    signature,
};
use crate::{
    App, Dialog, TEAL,
    libraries::{Imported, size},
    theme::*,
};
use eframe::egui::*;
use embedded_lab::library as engine;
use std::{
    sync::{Arc, atomic::Ordering},
    thread::JoinHandle,
    time::Duration,
};

const ROW: f32 = 46.;
const BAR: f32 = 42.;
/// Below this width the list and the details take turns.
const SPLIT: f32 = 620.;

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
    job: Job<Fetched>,
    label: String,
    total: usize,
}

/// A catalog, and its bytes to save if it was just downloaded.
type Opened = (Catalog, Option<Vec<u8>>);

/// Results for one query, board and catalog.
#[derive(Default)]
struct Hits {
    key: (String, &'static str, u64),
    rows: Vec<usize>,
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
    hits: Hits,
    selected: Option<usize>,
    release: usize,
    /// In a narrow window, the details are shown instead of the list.
    details: bool,
    scroll: bool,
    focus: bool,
}

impl Pane {
    /// Stop adding libraries, for example because another project was opened.
    pub fn cancel(&mut self) {
        if let Some(download) = self.download.take() {
            download.job.stop();
        }
    }
    fn select(&mut self, entry: usize) {
        if self.selected != Some(entry) {
            self.selected = Some(entry);
            self.release = self.data.as_ref().map_or(0, |c| c.entries[entry].newest());
        }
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

impl App {
    /// Open the catalog, showing the project library in folder `dir` if given.
    pub(crate) fn open_catalog(&mut self, dir: Option<&str>) {
        self.panes.clear_selection();
        self.wiring = false;
        self.active = TAB.into();
        self.catalog.focus = true;
        self.catalog.details = false;
        if let Some(library) = dir.and_then(|d| self.project.library(d)) {
            self.catalog.query = library.name.clone();
            // The first result, which an exact name always is.
            self.catalog.selected = None;
        }
    }

    pub(crate) fn poll_catalog(&mut self, ctx: &Context) {
        let pane = &mut self.catalog;
        if pane.index.as_ref().is_some_and(|(job, _)| job.handle.is_finished()) {
            let (job, _) = pane.index.take().expect("finished job");
            match job.finish() {
                Ok((catalog, bytes)) => {
                    let chosen = pane.data.as_ref().zip(pane.selected).map(|(c, i)| c.entries[i].name.clone());
                    pane.selected = None;
                    let entry = chosen.and_then(|name| catalog.find(&name));
                    pane.data = Some(Arc::new(catalog));
                    if let Some(entry) = entry {
                        pane.select(entry);
                    }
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
        if let Err(e) = self.install_libraries(imported, true) {
            self.notice = format!("Could not add the library. {e}");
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

    fn library_state(&self, name: &str, version: &str) -> State {
        let dir = engine::dir_for(name);
        let Some(library) = self.project.libraries.iter().find(|l| l.name == name || l.dir == dir) else {
            return State::Absent;
        };
        // The index writes 2.8.0 where a library may call itself 2.8.
        let same = Version::parse(&library.version) == Version::parse(version);
        match (same, &library.original, &library.edited) {
            (true, None, _) => State::Restore,
            (true, Some(_), _) => State::Present,
            (false, _, Some(_)) => State::Edited(library.version.clone()),
            (false, _, None) => State::Other(library.version.clone()),
        }
    }

    /// Draw the catalog tab below the tab bar.
    pub(crate) fn catalog_view(&mut self, ui: &mut Ui, area: Rect) {
        self.load_catalog(ui.ctx());
        ui.painter().rect_filled(area, 0., PAPER);
        let Some(catalog) = self.catalog.data.clone() else {
            self.catalog_empty(ui, area);
            return;
        };
        let bar = Rect::from_min_size(area.min, vec2(area.width(), BAR));
        self.catalog_bar(ui, bar, &catalog);
        self.catalog_search(&catalog);
        let body = Rect::from_min_max(bar.left_bottom(), area.max);
        if body.width() < SPLIT {
            if self.catalog.details && self.catalog.selected.is_some() {
                self.catalog_details(ui, body, &catalog, true);
            } else {
                self.catalog_list(ui, body, &catalog);
            }
            return;
        }
        let (left, right) = body.split_left_right_at_x(body.left() + (body.width() * 0.42).clamp(270., 420.));
        self.catalog_list(ui, left, &catalog);
        ui.painter().vline(left.right(), body.y_range(), SEP);
        self.catalog_details(ui, right, &catalog, false);
    }

    /// Shown until the first download: what it is, where it comes from and one button.
    fn catalog_empty(&mut self, ui: &mut Ui, area: Rect) {
        let width = (area.width() - 32.).min(440.);
        let card = Rect::from_min_size(
            pos2(area.center().x - width / 2., area.top() + (area.height() * 0.22).min(140.)),
            vec2(width, area.height()),
        );
        let mut inner = pane(ui, card, "catalog-empty");
        let ui = &mut inner;
        let mut start = false;
        if let Some((job, downloading)) = &self.catalog.index {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(if *downloading {
                    format!("Downloading the catalog… {}", size(job.received()))
                } else {
                    "Opening the catalog…".into()
                });
            });
            if *downloading && ui.button("Cancel").clicked() {
                job.stop();
            }
            return;
        }
        ui.label(RichText::new("Arduino library catalog").size(16.).strong());
        ui.add_space(2.);
        ui.add(
            Label::new(
                RichText::new(
                    "Search more than 10,000 libraries and add them to this project only. SiFlux downloads Arduino’s signed list, about 6 MB, from downloads.arduino.cc and checks the signature. It goes online only when you download or refresh the list, or add a library.",
                )
                .color(MUTED),
            )
            .wrap(),
        );
        if !self.catalog.error.is_empty() {
            ui.add_space(4.);
            ui.add(Label::new(RichText::new(&self.catalog.error).color(AMBER)).wrap());
        }
        ui.add_space(8.);
        if ui.button(RichText::new("Download catalog").color(Color32::WHITE)).clicked() {
            start = true;
        }
        if start {
            self.refresh_catalog(&ui.ctx().clone());
        }
    }

    fn catalog_bar(&mut self, ui: &mut Ui, bar: Rect, catalog: &Catalog) {
        let p = ui.painter().clone();
        p.rect_filled(bar, 0., rgb(0x1c1d20));
        p.hline(bar.x_range(), bar.bottom() - 0.5, SEP);
        let button = Rect::from_min_size(pos2(bar.right() - 86., bar.top() + 8.), vec2(78., 26.));
        let busy = self.catalog.index.is_some();
        let label = if busy { "Cancel" } else { "Refresh" };
        if flat(ui, button, label, false).on_hover_text("Download Arduino’s current library list").clicked() {
            match &self.catalog.index {
                Some((job, _)) => job.stop(),
                None => self.refresh_catalog(ui.ctx()),
            }
        }
        let field = Rect::from_min_size(
            bar.min + vec2(8., 7.),
            vec2((button.left() - bar.left() - 16.).clamp(80., 380.), 28.),
        );
        let id = Id::new("catalog-search");
        let mut query = std::mem::take(&mut self.catalog.query);
        let res = search_field(
            &mut pane(ui, field, "catalog-field"),
            id,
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
            self.catalog.selected = None;
            self.catalog.details = false;
        }
        if res.has_focus() {
            let step = ui.input_mut(|i| {
                i.count_and_consume_key(Modifiers::NONE, Key::ArrowDown) as isize
                    - i.count_and_consume_key(Modifiers::NONE, Key::ArrowUp) as isize
            });
            let rows = &self.catalog.hits.rows;
            if step != 0 && !rows.is_empty() {
                let at = rows.iter().position(|r| Some(*r) == self.catalog.selected).unwrap_or(0);
                let next = rows[at.saturating_add_signed(step).min(rows.len() - 1)];
                self.catalog.select(next);
                self.catalog.scroll = true;
            }
        }
        // Status: progress, a failed refresh, or how current the list is. Shorter text when space is tight.
        let room = button.left() - field.right() - 20.;
        let (notes, color) = match &self.catalog.index {
            Some((job, _)) => (vec![format!("Refreshing… {}", size(job.received()))], INK),
            None if !self.catalog.error.is_empty() => {
                (vec![self.catalog.error.clone(), "Refresh failed".into()], AMBER)
            }
            None => {
                let date = date(catalog.signed);
                (vec![format!("{} libraries · {date}", catalog.entries.len()), date], MUTED)
            }
        };
        let font = FontId::monospace(12.);
        if let Some(note) =
            notes.into_iter().find(|n| p.layout_no_wrap(n.clone(), font.clone(), color).size().x <= room)
        {
            let at = pos2(button.left() - 10., bar.center().y);
            let r = p.text(at, Align2::RIGHT_CENTER, note, font, color);
            if !self.catalog.error.is_empty() {
                ui.interact(r, ui.id().with("catalog-error"), Sense::hover()).on_hover_text(&self.catalog.error);
            }
        }
    }

    /// Search again when the query, board or catalog changed, and keep something selected.
    fn catalog_search(&mut self, catalog: &Catalog) {
        let key = (self.catalog.query.trim().to_owned(), architecture(&self.board), catalog.signed);
        let pane = &mut self.catalog;
        if pane.hits.key != key {
            pane.hits.rows = catalog.search(&key.0, key.1);
            pane.hits.key = key;
        }
        if pane.selected.is_none()
            && let Some(&first) = pane.hits.rows.first()
        {
            pane.select(first);
            pane.scroll = true;
        }
    }

    fn catalog_list(&mut self, ui: &mut Ui, area: Rect, catalog: &Catalog) {
        let mut inner = pane(ui, area, "catalog-list");
        inner.spacing_mut().item_spacing = Vec2::ZERO;
        let rows = std::mem::take(&mut self.catalog.hits.rows);
        if rows.is_empty() {
            inner.add_space(14.);
            inner.horizontal(|ui| {
                ui.add_space(14.);
                ui.add(Label::new(RichText::new("No library matches. Try fewer words.").color(MUTED)).wrap());
            });
        }
        let mut scroll = ScrollArea::vertical().id_salt("catalog-rows").auto_shrink([false, false]);
        if std::mem::take(&mut self.catalog.scroll) {
            // Bring the selected row into view without moving it when it already is.
            let at = rows.iter().position(|r| Some(*r) == self.catalog.selected).unwrap_or(0) as f32 * ROW;
            let id = inner.make_persistent_id(Id::new("catalog-rows"));
            let now = scroll_area::State::load(inner.ctx(), id).map_or(0., |s| s.offset.y);
            scroll = scroll.vertical_scroll_offset(now.clamp((at + ROW - area.height()).max(0.), at));
        }
        let architecture = architecture(&self.board);
        scroll.show_rows(&mut inner, ROW, rows.len(), |ui, range| {
            for &index in &rows[range] {
                let entry = &catalog.entries[index];
                let (rect, res) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::click());
                res.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, &entry.name));
                let selected = self.catalog.selected == Some(index);
                let p = ui.painter();
                if selected || res.hovered() || res.has_focus() {
                    p.rect_filled(rect, 0., if selected { rgb(0x303236) } else { rgb(0x242629) });
                }
                p.hline(rect.x_range(), rect.bottom() - 0.5, Stroke::new(1_f32, rgb(0x242629)));
                let version = &entry.releases[entry.newest()].version;
                let (tag, color) = match self.library_state(&entry.name, version) {
                    State::Absent if entry.retired => ("retired".into(), AMBER),
                    State::Absent if !entry.supports(architecture) => (format!("not for {architecture}"), AMBER),
                    State::Absent => (version.clone(), MUTED),
                    State::Restore => ("original missing".into(), AMBER),
                    State::Other(old) if Version::parse(&old) < Version::parse(version) => {
                        (format!("{old} → {version}"), TEAL)
                    }
                    _ => ("in project".into(), TEAL),
                };
                let small = FontId::monospace(11.);
                let tag = fit_label(p, &tag, &small, rect.width() * 0.4);
                let top = rect.min.y + 15.;
                let used = p.text(pos2(rect.right() - 12., top), Align2::RIGHT_CENTER, tag, small, color).width();
                let name = fit_label(p, &entry.name, &FontId::monospace(13.), rect.width() - used - 36.);
                text(p, pos2(rect.left() + 14., top), Align2::LEFT_CENTER, &name, 13., INK);
                let about = if entry.sentence.is_empty() { &entry.author } else { &entry.sentence };
                let about = fit_label(p, about, &FontId::monospace(11.5), rect.width() - 28.);
                text(p, pos2(rect.left() + 14., top + 17.), Align2::LEFT_CENTER, &about, 11.5, MUTED);
                if res.clicked() {
                    self.catalog.select(index);
                    self.catalog.details = true;
                }
            }
        });
        self.catalog.hits.rows = rows;
    }

    fn catalog_details(&mut self, ui: &mut Ui, area: Rect, catalog: &Catalog, back: bool) {
        let Some(index) = self.catalog.selected else { return };
        let entry = &catalog.entries[index];
        let mut inner = pane(ui, area.shrink2(vec2(16., 12.)), "catalog-details");
        ScrollArea::vertical().id_salt(("catalog-about", index)).auto_shrink([false, false]).show(
            &mut inner,
            |ui| {
                ui.set_width(ui.available_width().min(640.));
                let quiet = |ui: &mut Ui, s: &str| {
                    ui.add(Label::new(RichText::new(s).size(12.).color(MUTED)).wrap());
                };
                let warn = |ui: &mut Ui, s: &str| {
                    ui.add(Label::new(RichText::new(s).size(12.).color(AMBER)).wrap());
                };
                if back && ui.button("‹ Results").clicked() {
                    self.catalog.details = false;
                }
                ui.add(Label::new(RichText::new(&entry.name).size(16.).strong()).wrap());
                let mut by = vec![entry.author.as_str(), entry.category.as_str(), entry.license.as_str()];
                by.retain(|s| !s.is_empty());
                quiet(ui, &by.join(" · "));
                ui.add_space(8.);
                self.catalog_add(ui, catalog, index);
                let architecture = architecture(&self.board);
                if entry.retired {
                    warn(ui, "Arduino has retired this library.");
                }
                if !entry.supports(architecture) {
                    let made_for = entry.architectures.join(", ");
                    warn(ui, &format!("Made for {made_for}. It may not build for your board ({architecture})."));
                }
                ui.add_space(8.);
                // Many paragraphs repeat the sentence before going on.
                if !entry.paragraph.starts_with(&entry.sentence) {
                    ui.add(Label::new(entry.sentence.as_str()).wrap());
                }
                if !entry.paragraph.is_empty() {
                    ui.add(Label::new(entry.paragraph.as_str()).wrap());
                }
                ui.add_space(8.);
                if !entry.includes.is_empty() {
                    let lines: Vec<_> = entry.includes.iter().map(|i| format!("#include <{i}>")).collect();
                    ui.add(Label::new(RichText::new(lines.join("\n")).size(12.)).wrap());
                    if ui.button("Copy include").clicked() {
                        ui.ctx().copy_text(lines.join("\n"));
                        self.notice = "Include copied".into();
                    }
                }
                if entry.website.starts_with("https://") || entry.website.starts_with("http://") {
                    ui.add_space(4.);
                    quiet(ui, &entry.website);
                    if ui.button("Copy website link").clicked() {
                        ui.ctx().copy_text(entry.website.clone());
                        self.notice = "Link copied".into();
                    }
                }
            },
        );
    }

    /// Version choice, what comes along, and the one button that adds it.
    fn catalog_add(&mut self, ui: &mut Ui, catalog: &Catalog, index: usize) {
        let entry = &catalog.entries[index];
        if let Some(download) = &self.catalog.download {
            let received = download.job.received();
            let share = received as f32 / download.total.max(1) as f32;
            ui.label(format!("Downloading {}…", download.label));
            ui.add(
                ProgressBar::new(share)
                    .desired_width(280.)
                    .desired_height(6.)
                    .corner_radius(2)
                    .fill(rgb(0x4d8f87)),
            );
            ui.horizontal(|ui| {
                if ui.button("Cancel").clicked() {
                    self.catalog.cancel();
                }
                ui.label(RichText::new(size(received)).size(12.).color(MUTED));
            });
            return;
        }
        let release = &entry.releases[self.catalog.release];
        let state = self.library_state(&entry.name, &release.version);
        let present: Vec<_> = self.project.libraries.iter().map(|l| (l.name.clone(), l.version.clone())).collect();
        let plan = catalog.plan(index, self.catalog.release, &present);
        let pick = |&(e, r): &(usize, usize)| Pick::new(&catalog.entries[e], r);
        let bytes = |picks: &[(usize, usize)]| {
            picks.iter().map(|&(e, r)| catalog.entries[e].releases[r].size as usize).sum::<usize>()
        };
        let extra = &plan.picks[1..];
        let mut chosen = None;
        ui.horizontal_wrapped(|ui| {
            ComboBox::from_id_salt(("catalog-version", index))
                .width(130.)
                .height(300.)
                .selected_text(&release.version)
                .show_ui(ui, |ui| {
                    for (i, r) in entry.releases.iter().enumerate() {
                        ui.selectable_value(&mut self.catalog.release, i, &r.version);
                    }
                });
            let verb = match &state {
                State::Absent => "Add to project".to_owned(),
                State::Present => "In this project".into(),
                State::Restore => "Restore original".into(),
                State::Other(old) if Version::parse(old) < Version::parse(&release.version) => {
                    format!("Update from {old}")
                }
                State::Other(old) => format!("Change from {old}"),
                State::Edited(_) => "Edited in this project".into(),
            };
            let enabled = !matches!(state, State::Present | State::Edited(_));
            // Restoring brings back exactly what was there, without anything new.
            let all = if state == State::Restore { &plan.picks[..1] } else { &plan.picks[..] };
            let label = match all.len() - 1 {
                _ if !enabled => verb,
                0 => format!("{verb} · {}", size(bytes(all))),
                n => format!("{verb} with {n} more · {}", size(bytes(all))),
            };
            if ui.add_enabled(enabled, Button::new(RichText::new(label).color(Color32::WHITE))).clicked() {
                chosen = Some(all);
            }
            if enabled && all.len() > 1 && ui.button("Only this one").clicked() {
                chosen = Some(&all[..1]);
            }
        });
        let note = |ui: &mut Ui, s: String, color: Color32| {
            ui.add(Label::new(RichText::new(s).size(12.).color(color)).wrap());
        };
        if let State::Edited(old) = &state {
            note(
                ui,
                format!(
                    "Your edited copy is {old}. Revert or remove it before changing versions, so no edits are lost."
                ),
                AMBER,
            );
        }
        if matches!(state, State::Absent | State::Other(_)) {
            if !extra.is_empty() {
                let names: Vec<_> = extra.iter().map(|p| pick(p).label).collect();
                note(ui, format!("Also needs {}", names.join(", ")), MUTED);
            }
            for s in &plan.notes {
                note(ui, format!("{s}."), MUTED);
            }
        }
        if let Some(picks) = chosen {
            let label = match picks.len() - 1 {
                0 => pick(&picks[0]).label,
                n => format!("{} and {n} more", pick(&picks[0]).label),
            };
            let total = bytes(picks);
            let picks: Vec<_> = picks.iter().map(pick).collect();
            let job = Job::start(ui.ctx(), move |t| net::libraries(net::HOST, &picks, t));
            self.catalog.download = Some(Download { job, label, total });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn boards_map_to_library_architectures() {
        assert_eq!(
            (architecture("uno"), architecture("mega2560"), architecture("esp32c3")),
            ("avr", "avr", "esp32")
        );
    }
}
