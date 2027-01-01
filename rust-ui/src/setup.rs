//! The window that shows, installs and removes the compilers and the code helper.
mod installer;
pub(crate) mod stage;
pub(crate) mod unpack;
use installer::Part;
use stage::Job;

use crate::{
    Book, Result,
    theme::{
        AMBER, BUTTON_BORDER, DETAIL, FIELD, GREEN, HEADER, HOT, ICON, INK, MUTED, PANEL, PAPER, SIM,
        dialog_button, dialog_close, dialog_header, field_hover, paint_fold, rgb, text, thin_scroll,
    },
};
use eframe::egui::*;
use embedded_lab::desktop::{
    ESP32_SIM_FOLDER, Family, added, check_host, esp32_sim_installed, language,
    packages::{self, Installed},
};
use std::{
    env,
    path::{Path, PathBuf},
};

const WIDTH: f32 = 620.;
const NAV_WIDTH: f32 = 224.;
const HEADER_HEIGHT: f32 = 40.;
const NAV_ROW_HEIGHT: f32 = 48.;
const MIN_BODY_HEIGHT: f32 = 244.;

/// Where programs keep data that is not a document, on each system.
fn data_dir(var: impl Fn(&str) -> Option<PathBuf>, home: Option<PathBuf>) -> Option<PathBuf> {
    if cfg!(windows) {
        var("LOCALAPPDATA")
    } else if cfg!(target_os = "macos") {
        home.map(|p| p.join("Library/Application Support"))
    } else {
        var("XDG_DATA_HOME").or_else(|| home.map(|p| p.join(".local/share")))
    }
}

/// Windows compilers hit the 259-char path limit once the tool folder exceeds 50 chars
/// (which happens in `%LOCALAPPDATA%\SiFlux\Uno` for usernames of 17+ chars). Fall back to
/// a shorter per-user folder under `home` when no installation exists at `default`.
fn shorten_windows_path(default: PathBuf, home: Option<PathBuf>, exists: impl Fn(&Path) -> bool) -> PathBuf {
    if !exists(&default)
        && !embedded_lab::platform::has_room(&default, packages::LONGEST_PATH)
        && let Some(short) = home.map(|p| p.join(".siflux").join("Uno"))
        && embedded_lab::platform::has_room(&short, packages::LONGEST_PATH)
    {
        return short;
    }
    default
}

fn resolve(var: impl Fn(&str) -> Option<PathBuf>, home: Option<PathBuf>) -> Result<PathBuf> {
    let path = var("SIFLUX_TOOLS")
        .or_else(|| {
            let default = data_dir(&var, home.clone()).map(|p| p.join("SiFlux").join("Uno"))?;
            Some(if cfg!(windows) {
                shorten_windows_path(default, home, |path| path.symlink_metadata().is_ok())
            } else {
                default
            })
        })
        .ok_or("SiFlux found no folder for its data. Set SIFLUX_TOOLS to a new folder.")?;
    if !path.is_absolute() || path.components().any(|c| c == std::path::Component::ParentDir) {
        return Err("Use a full path without .. for the tool folder. Check SIFLUX_TOOLS.".into());
    }
    if let Ok(resolved) = std::fs::canonicalize(&path)
        && let Ok(dir) = embedded_lab::platform::Dir::open(&resolved)
        && let Ok(location) = dir.location()
    {
        return Ok(location);
    }
    Ok(path)
}

/// The folder with compilers and simulators. Everything that builds or simulates asks for it first.
pub fn tools() -> Result<PathBuf> {
    #[cfg(test)]
    if let Some(root) = crate::tests::tools() {
        return Ok(root);
    }
    resolve(|name| env::var_os(name).filter(|p| !p.is_empty()).map(Into::into), env::home_dir())
}

/// Look for boards that the user added.
pub fn load_added_boards() {
    // Tests without a tool folder of their own must not find what this computer has.
    #[cfg(test)]
    if crate::tests::tools().is_none() {
        return;
    }
    if let Ok(root) = tools() {
        added::load(&root);
    }
}

/// Say what is missing for a build. The engine checks the tools themselves.
pub(crate) fn inspect(path: &Path) -> Result<()> {
    if !path.try_exists()? {
        return Err("SiFlux needs the Arduino compiler to build sketches and run them in the simulator.".into());
    }
    let program = Path::new("arduino-cli").with_extension(env::consts::EXE_EXTENSION);
    for name in [Path::new("ready"), &program, Path::new("data/package_index.json")] {
        if !path.join(name).is_file() {
            let name = name.display();
            return Err(format!(
                "The compiler installation is incomplete: {name} is missing. Move {} away, then install again.",
                path.display()
            )
            .into());
        }
    }
    Ok(())
}

/// What there is of a part.
enum State {
    Ready,
    Missing,
    /// What is wrong with it, and what to do.
    Broken(String),
    /// Why it cannot work here.
    Unusable(String),
}

fn is_absent(path: &Path) -> bool {
    path.symlink_metadata().is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
}

impl State {
    fn of(part: Part, root: &Path) -> Self {
        const OTHER: &str = "These files are not from this version of SiFlux. Remove them, then install again.";
        let Some(family) = part.family() else {
            return match part {
                Part::Esp32Sim => {
                    if esp32_sim_installed(root) {
                        Self::Ready
                    } else if is_absent(&root.join(ESP32_SIM_FOLDER)) {
                        Self::Missing
                    } else {
                        Self::Broken(OTHER.into())
                    }
                }
                _ => {
                    if language::is_installed(root) {
                        Self::Ready
                    } else if is_absent(&root.join(language::FOLDER)) {
                        Self::Missing
                    } else {
                        Self::Broken(OTHER.into())
                    }
                }
            };
        };
        let usable = check_host(family);
        if part == Part::BASE {
            return match (usable, inspect(root)) {
                (Err(e), _) => Self::Unusable(e.to_string()),
                (_, Ok(())) => Self::Ready,
                _ if is_absent(root) => Self::Missing,
                (_, Err(e)) => Self::Broken(e.to_string()),
            };
        }
        match (packages::installed(root, family), usable.and_then(|()| packages::check_folder(root, family))) {
            (Installed::Other, _) => Self::Broken(OTHER.into()),
            (Installed::Yes, Ok(())) => Self::Ready,
            (Installed::No, Ok(())) => Self::Missing,
            // The user can still remove it.
            (Installed::Yes, Err(e)) => Self::Broken(e.to_string()),
            (Installed::No, Err(e)) => Self::Unusable(e.to_string()),
        }
    }

    /// All parts in the order of [`Part::ALL`].
    fn all(root: std::result::Result<&Path, String>) -> [Self; Part::ALL.len()] {
        let root = match root {
            Ok(root) => root,
            Err(e) => return Part::ALL.map(|_| Self::Unusable(e.clone())),
        };
        let mut states = Part::ALL.map(|part| Self::of(part, root));
        if !matches!(states[0], Self::Ready | Self::Missing) {
            // Without a complete compiler these could be the folders of someone else.
            states[1..].fill_with(|| Self::Unusable("The Arduino compiler needs attention first.".into()));
        } else if matches!(states[1], Self::Broken(_) | Self::Unusable(_)) && matches!(states[2], Self::Missing) {
            states[2] = Self::Unusable("ESP32 boards need attention first.".into());
        }
        states
    }
}

/// A size for people to read.
pub(crate) fn size(bytes: u64) -> String {
    let megabytes = bytes / 1_000_000;
    if megabytes < 1000 { format!("{megabytes} MB") } else { format!("{:.1} GB", megabytes as f32 / 1000.) }
}

pub struct Status {
    book: String,
    root: Option<PathBuf>,
    /// In the order of [`Part::ALL`].
    states: [State; Part::ALL.len()],
    /// The part that the window is about now.
    chosen: Part,
    /// Whether the user still has to confirm that the part goes away.
    removing: bool,
    job: Option<Job<Part>>,
    /// Whether the user tried to close SiFlux during the job.
    leaving: bool,
    feedback: String,
    details_open: bool,
    copied: bool,
    offline: bool,
    folder: String,
    pending: Option<crate::project::folder::Request>,
}

impl Status {
    pub fn new(book: &Book) -> Self {
        let mut status = Self::inspect(tools());
        status.book = book.location().map(|p| p.display().to_string()).unwrap_or_else(|e| e.to_string());
        status
    }

    /// Shows what a build for this family needs.
    pub fn for_family(book: &Book, family: Family) -> Self {
        let mut status = Self::new(book);
        let base = matches!(status.states[0], State::Ready | State::Missing);
        status.chosen = if base { Part::of(family) } else { Part::BASE };
        status
    }

    pub(super) fn inspect(root: Result<PathBuf>) -> Self {
        let states = State::all(root.as_deref().map_err(|e| e.to_string()));
        let open = states.iter().position(|state| matches!(state, State::Missing | State::Broken(_)));
        Self {
            book: String::new(),
            root: root.ok(),
            chosen: Part::ALL[open.unwrap_or(0)],
            states,
            removing: false,
            job: None,
            leaving: false,
            feedback: String::new(),
            details_open: false,
            copied: false,
            offline: false,
            folder: String::new(),
            pending: None,
        }
    }

    fn state(&self, part: Part) -> &State {
        let at = Part::ALL.iter().position(|p| *p == part).unwrap_or(0);
        &self.states[at]
    }

    fn has(&self, part: Part) -> bool {
        matches!(self.state(part), State::Ready)
    }

    /// Whether the compiler for the boards of a family is there.
    pub fn ready(&self, family: Family) -> bool {
        self.has(Part::BASE) && self.has(Part::of(family))
    }

    /// The tool folder, if it has the code helper.
    pub fn helper(&self) -> Option<&Path> {
        let stays = !self.job.as_ref().is_some_and(|job| job.removed == Some(Part::Helper));
        self.root.as_deref().filter(|_| stays && self.has(Part::BASE) && self.has(Part::Helper))
    }

    /// What installing the chosen part takes, which is nothing if it is there or cannot work.
    fn missing(&self) -> Vec<Part> {
        let mut parts = vec![];
        if matches!(self.state(self.chosen), State::Missing) {
            if self.chosen != Part::BASE && !self.has(Part::BASE) {
                parts.push(Part::BASE);
            }
            if self.chosen == Part::Esp32Sim && matches!(self.state(Part::Esp32), State::Missing) {
                parts.push(Part::Esp32);
            }
            parts.push(self.chosen);
        }
        parts
    }

    fn can_remove(&self) -> bool {
        self.chosen.folder().is_some() && matches!(self.state(self.chosen), State::Ready | State::Broken(_))
    }

    /// Whether a job still runs, which then says so in the window.
    pub fn stays_open(&mut self) -> bool {
        self.leaving = self.job.is_some();
        self.leaving
    }

    fn refresh(&mut self, result: Result<()>, removed: bool) {
        let mut next = Self::inspect(tools());
        next.book = std::mem::take(&mut self.book);
        next.chosen = self.chosen;
        next.offline = self.offline;
        next.details_open = self.details_open;
        next.folder = std::mem::take(&mut self.folder);
        next.feedback = match (result, next.state(next.chosen)) {
            (Err(e), _) => e.to_string(),
            (Ok(()), _) if removed => "Removed. You can install it again at any time.".into(),
            (Ok(()), State::Ready) => next.chosen.installed().into(),
            (Ok(()), _) => "Setup finished, but the tools are incomplete.".into(),
        };
        *self = next;
    }

    pub fn show(&mut self, ui: &mut Ui) -> bool {
        ui.set_width(WIDTH);
        ui.spacing_mut().item_spacing = Vec2::ZERO;
        let header = dialog_header(ui, WIDTH, HEADER_HEIGHT);
        let p = ui.painter();
        let stroke = Stroke::new(1.35_f32, MUTED);
        for (x, y) in [(6., -4.), (12., 4.)] {
            let c = header.left_center() + vec2(16., y);
            p.line_segment([c + vec2(1., 0.), c + vec2(17., 0.)], stroke);
            p.circle(c + vec2(x, 0.), 2.2, HEADER, stroke);
        }
        text(p, header.left_center() + vec2(44., 0.), Align2::LEFT_CENTER, "Compiler setup", 13., INK);

        if let Some(busy) = self.busy_view(ui) {
            return busy;
        }
        let closed_from_header = !self.removing && dialog_close(ui, header, "Close (Esc)").clicked();

        let max_body_height = (ui.ctx().content_rect().height() - 140.).max(160.);
        let bg_slot = ui.painter().add(Shape::Noop);
        let mut started_folder = false;
        let body = ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing = Vec2::ZERO;
            ui.allocate_ui_with_layout(vec2(NAV_WIDTH, max_body_height), Layout::top_down(Align::Min), |ui| {
                ui.set_width(NAV_WIDTH);
                ui.set_min_height(MIN_BODY_HEIGHT.min(max_body_height));
                self.nav(ui);
            });
            ui.allocate_ui_with_layout(
                vec2(WIDTH - NAV_WIDTH, max_body_height),
                Layout::top_down(Align::Min),
                |ui| {
                    ui.set_width(WIDTH - NAV_WIDTH);
                    thin_scroll(ui);
                    ScrollArea::vertical()
                        .id_salt("setup-detail-scroll")
                        .max_height(max_body_height)
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                            Frame::NONE.inner_margin(Margin::symmetric(16, 15)).show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.spacing_mut().item_spacing = vec2(8., 10.);
                                started_folder = self.detail(ui);
                            });
                        });
                },
            );
        });
        let whole = body.response.rect;
        let split_x = whole.left() + NAV_WIDTH;
        let left_rect = Rect::from_min_max(whole.min, pos2(split_x, whole.bottom()));
        let right_rect = Rect::from_min_max(pos2(split_x, whole.top()), whole.max);
        ui.painter().set(
            bg_slot,
            Shape::Vec(vec![
                Shape::rect_filled(left_rect, 0., PANEL),
                Shape::rect_filled(right_rect, 0., rgb(0x17181a)),
                Shape::line_segment(
                    [pos2(split_x + 0.5, whole.top()), pos2(split_x + 0.5, whole.bottom())],
                    Stroke::new(1_f32, rgb(0x2b2d31)),
                ),
            ]),
        );
        if started_folder {
            return true;
        }
        self.footer_bar(ui) && !closed_from_header
    }

    fn selected_folder(&mut self, selection: crate::project::folder::Selection) {
        self.pending = None;
        match selection {
            Ok(Some(path)) => match path.into_os_string().into_string() {
                Ok(path) => {
                    self.folder = path;
                    self.feedback.clear();
                }
                Err(_) => self.feedback = "Choose a folder with a UTF-8 path.".into(),
            },
            Ok(None) => {}
            Err(message) => self.feedback = message.into(),
        }
    }

    /// While the folder portal or installer is active, only its cancel control is available.
    fn busy_view(&mut self, ui: &mut Ui) -> Option<bool> {
        if let Some(request) = &self.pending {
            match request.result.try_recv() {
                Ok(selection) => self.selected_folder(selection),
                Err(std::sync::mpsc::TryRecvError::Empty) => {
                    Frame::NONE.inner_margin(16).show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 10.;
                        ui.label("Choose the folder containing your downloaded archives.");
                        if dialog_button(ui, "Cancel", 74., false, MUTED).clicked()
                            || ui.input(|i| i.key_pressed(Key::Escape))
                        {
                            self.selected_folder(Ok(None));
                            ui.ctx().request_repaint();
                        }
                    });
                    return Some(true);
                }
                Err(_) => self.selected_folder(Err("Folder chooser stopped unexpectedly.")),
            }
        }
        if let Some(job) = &mut self.job {
            let removed = job.removed.is_some();
            match job.poll() {
                Ok(false) => {
                    Frame::NONE.inner_margin(16).show(ui, |ui| {
                        ui.set_width(WIDTH - 32.);
                        ui.spacing_mut().item_spacing.y = 10.;
                        job.show(ui);
                        if self.leaving {
                            let what = if removed { "Wait until this is done" } else { "Cancel the setup first" };
                            ui.colored_label(AMBER, format!("{what}, then close SiFlux."));
                        }
                        ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));
                        if !removed
                            && (dialog_button(ui, "Cancel setup", 124., false, MUTED).clicked()
                                || ui.input(|i| i.key_pressed(Key::Escape)))
                        {
                            job.cancel();
                        }
                    });
                    return Some(true);
                }
                result => self.refresh(result.map(|_| ()), removed),
            }
        }
        None
    }

    /// Left navigation column listing the 4 parts with status dots and sizes.
    fn nav(&mut self, ui: &mut Ui) {
        ui.add_space(4.);
        for part in Part::ALL {
            let chosen = self.chosen == part;
            let (rect, row) = ui.allocate_exact_size(vec2(NAV_WIDTH, NAV_ROW_HEIGHT), Sense::click());
            row.widget_info(|| WidgetInfo::selected(WidgetType::RadioButton, true, chosen, part.name()));
            let p = ui.painter();
            if chosen || row.hovered() || row.has_focus() {
                p.rect_filled(rect, 0., if chosen { HOT } else { rgb(0x222429) });
            }
            if row.has_focus() {
                p.rect_stroke(rect, 0., BUTTON_BORDER, StrokeKind::Inside);
            }
            let state = self.state(part);
            let dot_at = pos2(rect.left() + 19., rect.top() + 16.);
            paint_status_dot(p, dot_at, state);

            let unusable = matches!(state, State::Unusable(_));
            let name_color = if chosen {
                Color32::WHITE
            } else if unusable {
                DETAIL
            } else {
                INK
            };
            text(p, pos2(rect.left() + 30., rect.top() + 16.), Align2::LEFT_CENTER, part.name(), 12.5, name_color);

            let (status_text, status_color) = match state {
                State::Ready => ("Installed", GREEN),
                State::Missing => ("Not installed", if chosen { rgb(0xa9bee0) } else { rgb(0x7c7f86) }),
                State::Broken(_) => ("Needs attention", AMBER),
                State::Unusable(_) => ("Not available", if chosen { rgb(0xa9bee0) } else { rgb(0x7c7f86) }),
            };
            text(
                p,
                pos2(rect.left() + 30., rect.top() + 33.),
                Align2::LEFT_CENTER,
                status_text,
                10.5,
                status_color,
            );
            if matches!(state, State::Missing) {
                let dl = size(part.download_size());
                let size_color = if chosen { rgb(0xa9bee0) } else { rgb(0x7c7f86) };
                text(p, pos2(rect.right() - 14., rect.top() + 33.), Align2::RIGHT_CENTER, &dl, 10.5, size_color);
            }
            if row.on_hover_cursor(CursorIcon::PointingHand).clicked() && !chosen {
                self.chosen = part;
                self.removing = false;
                self.copied = false;
                self.feedback.clear();
            }
        }
        ui.add_space(4.);
    }

    /// Right detail pane for the selected part. Returns true when a folder chooser just opened.
    fn detail(&mut self, ui: &mut Ui) -> bool {
        // Heading + status pill.
        let (head, _) = ui.allocate_exact_size(vec2(ui.available_width(), 20.), Sense::hover());
        let p = ui.painter();
        text(p, head.left_center(), Align2::LEFT_CENTER, self.chosen.name(), 13.5, Color32::WHITE);
        let (pill_label, pill_bg, pill_fg) = match self.state(self.chosen) {
            State::Ready => ("Installed", Color32::from_rgba_unmultiplied(0x52, 0xdc, 0x99, 31), GREEN),
            State::Missing => ("Not installed", rgb(0x24262b), rgb(0x9b9fa6)),
            State::Broken(_) => ("Needs attention", Color32::from_rgba_unmultiplied(0xdf, 0xbf, 0x93, 28), AMBER),
            State::Unusable(_) => ("Not available", rgb(0x222327), rgb(0x7c7f86)),
        };
        let pill_galley = p.layout_no_wrap(pill_label.into(), FontId::monospace(10.5), pill_fg);
        let pill_rect =
            Align2::RIGHT_CENTER.anchor_size(head.right_center(), vec2(pill_galley.size().x + 14., 19.));
        p.rect_filled(pill_rect, 2., pill_bg);
        p.galley(
            pos2(pill_rect.left() + 7., pill_rect.center().y - pill_galley.size().y / 2.),
            pill_galley,
            pill_fg,
        );

        ui.add(Label::new(RichText::new(self.chosen.about()).size(12.).color(MUTED)).wrap());

        if let State::Broken(why) | State::Unusable(why) = self.state(self.chosen) {
            amber_card(ui, why);
        }

        let missing = self.missing();
        if !missing.is_empty() {
            self.source_row(ui);
            if self.offline {
                if self.folder_row(ui) {
                    return true;
                }
                ui.horizontal(|ui| {
                    ui.label(RichText::new("No downloads · SHA-256 verified").size(11.).color(rgb(0x7c7f86)));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let label = if self.copied { "List copied" } else { "Copy download list" };
                        if text_link(ui, label, SIM).clicked() {
                            let lists: Vec<_> = missing.iter().map(|part| part.download_list()).collect();
                            ui.ctx().copy_text(lists.join("\n"));
                            self.copied = true;
                        }
                    });
                });
            } else {
                let mut sources: Vec<_> = missing.iter().map(|part| (part.source(), part.source_url())).collect();
                sources.dedup_by_key(|(label, _)| *label);
                let bytes = missing.iter().map(|part| part.download_size()).sum();
                let space = missing.iter().map(|part| part.space()).sum::<u64>() * 1_000_000;
                spec_bar(ui, &size(bytes), &size(space), &sources);
                if missing.len() > 1 {
                    let note = match missing.as_slice() {
                        [Part::BASE, _] => "Includes the Arduino AVR compiler.",
                        [Part::Esp32, _] => "Includes the ESP32 boards compiler.",
                        [Part::BASE, Part::Esp32, _] => "Includes the Arduino AVR and ESP32 boards compilers.",
                        _ => "Includes the required compilers.",
                    };
                    ui.label(RichText::new(note).size(11.).color(ICON));
                }
            }
        }

        if self.removing
            && let (Some(root), Some(folder)) = (&self.root, self.chosen.folder())
        {
            let (folder, again) = (root.join(folder), size(self.chosen.download_size()));
            let question = format!("Remove {}? Installing it again downloads {again}.", folder.display());
            amber_card(ui, &question);
        }

        if !self.feedback.is_empty() {
            ui.add(Label::new(RichText::new(&self.feedback).size(11.5).color(INK)).wrap());
        }

        // Unboxed disclosure toggle for Setup details.
        let toggle_label = "Setup details";
        let label_w = ui.painter().layout_no_wrap(toggle_label.into(), FontId::monospace(11.5), DETAIL).size().x;
        let (t_rect, t_res) = ui.allocate_exact_size(vec2(label_w + 18., 20.), Sense::click());
        t_res.widget_info(|| WidgetInfo::selected(WidgetType::Button, true, self.details_open, toggle_label));
        let t_color = if t_res.hovered() || t_res.has_focus() { INK } else { DETAIL };
        paint_fold(ui.painter(), pos2(t_rect.left() + 5., t_rect.center().y), self.details_open, t_color);
        text(
            ui.painter(),
            pos2(t_rect.left() + 16., t_rect.center().y),
            Align2::LEFT_CENTER,
            toggle_label,
            11.5,
            t_color,
        );
        if t_res.on_hover_cursor(CursorIcon::PointingHand).clicked() {
            self.details_open = !self.details_open;
        }

        if self.details_open {
            self.details_card(ui, !missing.is_empty());
        }
        false
    }

    fn source_row(&mut self, ui: &mut Ui) {
        let items = [(false, "Online"), (true, "Local files")];
        let widths = items.map(|(_, label)| {
            (ui.painter().layout_no_wrap(label.into(), FontId::monospace(11.), INK).size().x + 16.).ceil()
        });
        let total_w = widths[0] + widths[1] + 8.;
        ui.horizontal(|ui| {
            ui.label(RichText::new("Install from").size(11.).color(rgb(0x7c7f86)));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.allocate_ui_with_layout(vec2(total_w, 24.), Layout::left_to_right(Align::Center), |ui| {
                    Frame::NONE
                        .fill(PAPER)
                        .stroke(Stroke::new(1_f32, rgb(0x2c2e33)))
                        .inner_margin(2)
                        .corner_radius(2)
                        .show(ui, |ui| {
                            ui.spacing_mut().item_spacing.x = 2.;
                            for ((offline, label), w) in items.into_iter().zip(widths) {
                                let active = self.offline == offline;
                                let (rect, res) = ui.allocate_exact_size(vec2(w, 20.), Sense::click());
                                res.widget_info(|| {
                                    WidgetInfo::selected(WidgetType::RadioButton, true, active, label)
                                });
                                let hot = res.hovered() || res.has_focus();
                                if active {
                                    ui.painter().rect_filled(rect, 2., rgb(0x2a2c31));
                                }
                                if res.has_focus() {
                                    ui.painter().rect_stroke(rect, 2., BUTTON_BORDER, StrokeKind::Inside);
                                }
                                let color = if active {
                                    INK
                                } else if hot {
                                    rgb(0xd0d2d6)
                                } else {
                                    ICON
                                };
                                text(ui.painter(), rect.center(), Align2::CENTER_CENTER, label, 11., color);
                                if res.on_hover_cursor(CursorIcon::PointingHand).clicked() && !active {
                                    self.offline = offline;
                                    self.copied = false;
                                    self.feedback.clear();
                                }
                            }
                        });
                });
            });
        });
    }

    fn folder_row(&mut self, ui: &mut Ui) -> bool {
        let browse = ui
            .horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.;
                let browse_w = 76.;
                let field_w = (ui.available_width() - browse_w - 6.).max(100.);
                let field = ui.add_sized(
                    [field_w, 26.],
                    TextEdit::singleline(&mut self.folder)
                        .font(FontId::monospace(11.5))
                        .hint_text("Select a folder or paste its path")
                        .margin(Margin::symmetric(8, 5))
                        .char_limit(4096),
                );
                field_hover(ui.painter(), field.rect, &field);
                if field.changed() {
                    self.feedback.clear();
                }
                quiet_action_button(ui, "Browse…", browse_w, 26., true, false).clicked()
            })
            .inner;
        if browse {
            match crate::project::folder::choose(
                ui.ctx().clone(),
                "Choose the folder with the downloaded archives",
            ) {
                Ok(request) => self.pending = Some(request),
                Err(e) => self.feedback = format!("Cannot open folder chooser. {e}"),
            }
            ui.ctx().request_repaint();
        }
        browse
    }

    fn details_card(&self, ui: &mut Ui, show_offline_hint: bool) {
        Frame::NONE
            .fill(PAPER)
            .stroke(Stroke::new(1_f32, rgb(0x282a2f)))
            .corner_radius(3)
            .inner_margin(Margin::symmetric(11, 9))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing.y = 7.;
                kv_row(ui, "Includes", self.chosen.contents(), false, None);
                if self.offline && show_offline_hint {
                    kv_row(
                        ui,
                        "Archives",
                        "Keep compressed. SiFlux checks SHA-256 hashes before use.",
                        false,
                        None,
                    );
                }
                if let Some(root) = &self.root {
                    kv_row(ui, "Tool folder", &root.display().to_string(), true, None);
                }
                kv_row(
                    ui,
                    "Projects",
                    &self.book,
                    true,
                    Some("Use File → Open → Other folder… to copy a project from somewhere else."),
                );
            });
    }

    fn footer_bar(&mut self, ui: &mut Ui) -> bool {
        let escape = ui.input(|i| i.key_pressed(Key::Escape));
        let removing = self.removing;
        let top = ui.cursor().top();
        let mut keep = true;
        let frame = Frame::NONE
            .fill(FIELD)
            .corner_radius(CornerRadius { sw: 3, se: 3, ..Default::default() })
            .inner_margin(Margin { left: 16, right: 12, top: 8, bottom: 8 })
            .show(ui, |ui| {
                ui.set_width(WIDTH - 28.);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.;
                    if !removing && self.can_remove() && danger_ghost_button(ui, "Remove…").clicked() {
                        self.removing = true;
                        self.feedback.clear();
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 8.;
                        if removing {
                            if danger_confirm_button(ui, "Remove", 74.).clicked() {
                                self.removing = false;
                                self.start(
                                    self.root
                                        .as_deref()
                                        .ok_or("No tool folder".into())
                                        .and_then(|r| installer::remove(self.chosen, r)),
                                );
                                ui.ctx().request_repaint();
                            } else if quiet_action_button(ui, "Keep", 58., 25., true, false).clicked() || escape {
                                self.removing = false;
                            }
                            return;
                        }
                        let missing = self.missing();
                        if !missing.is_empty() {
                            let enabled = !self.offline || !self.folder.trim().is_empty();
                            let label = self.chosen.action();
                            let w =
                                (ui.painter().layout_no_wrap(label.into(), FontId::monospace(11.5), INK).size().x
                                    + 24.)
                                    .ceil()
                                    .max(120.);
                            if quiet_action_button(ui, label, w, 25., enabled, true).clicked()
                                && let Some(root) = &self.root
                            {
                                let offline = self.offline.then(|| Path::new(&self.folder));
                                if offline.is_some_and(|p| {
                                    !p.is_absolute()
                                        || p.components().any(|c| c == std::path::Component::ParentDir)
                                }) {
                                    self.feedback = "Enter an absolute folder path without ..".into();
                                } else {
                                    self.start(installer::add(missing, root, offline));
                                }
                                ui.ctx().request_repaint();
                                return;
                            }
                        }
                        let close = quiet_action_button(ui, "Close", 58., 25., true, false).clicked();
                        keep = !close && !escape;
                    });
                });
            });
        ui.painter().hline(frame.response.rect.x_range(), top + 0.5, Stroke::new(1_f32, rgb(0x2b2d31)));
        keep
    }

    fn start(&mut self, job: Result<Job<Part>>) {
        self.leaving = false;
        match job {
            Ok(job) => self.job = Some(job),
            Err(e) => self.feedback = format!("Cannot start setup. {e}"),
        }
    }
}

fn paint_status_dot(p: &Painter, center: Pos2, state: &State) {
    match state {
        State::Ready => p.circle_filled(center, 3., GREEN),
        State::Missing => p.circle_stroke(center, 2.8, Stroke::new(1.3_f32, rgb(0x6e727a))),
        State::Broken(_) => p.circle_filled(center, 3., AMBER),
        State::Unusable(_) => p.circle_filled(center, 3., rgb(0x4c4f56)),
    };
}

fn amber_card(ui: &mut Ui, message: &str) {
    Frame::NONE
        .fill(Color32::from_rgba_unmultiplied(0xdf, 0xbf, 0x93, 20))
        .stroke(Stroke::new(1_f32, Color32::from_rgba_unmultiplied(0xdf, 0xbf, 0x93, 56)))
        .corner_radius(2)
        .inner_margin(Margin::symmetric(9, 7))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.add(Label::new(RichText::new(message).size(11.5).color(AMBER)).wrap());
        });
}

fn spec_bar(ui: &mut Ui, download: &str, disk: &str, sources: &[(&str, &str)]) {
    Frame::NONE
        .fill(PAPER)
        .stroke(Stroke::new(1_f32, rgb(0x282a2f)))
        .corner_radius(3)
        .inner_margin(Margin::symmetric(10, 7))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.;
                ui.label(RichText::new("Download").size(11.).color(rgb(0x7c7f86)));
                ui.label(RichText::new(download).size(11.).color(rgb(0xd6d8dc)));
                ui.add_space(10.);
                ui.label(RichText::new("Disk").size(11.).color(rgb(0x7c7f86)));
                ui.label(RichText::new(disk).size(11.).color(rgb(0xd6d8dc)));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 4.;
                    for (index, &(label, url)) in sources.iter().rev().enumerate() {
                        if index > 0 {
                            ui.label(RichText::new("&").size(11.).color(rgb(0x7c7f86)));
                        }
                        if text_link(ui, label, SIM).on_hover_text(url).clicked() {
                            ui.ctx().open_url(OpenUrl::new_tab(url));
                        }
                    }
                });
            });
        });
}

fn kv_row(ui: &mut Ui, key: &str, value: &str, selectable: bool, sub: Option<&str>) {
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 8.;
        let key_w = 84.;
        let (k_rect, _) = ui.allocate_exact_size(vec2(key_w, 15.), Sense::hover());
        text(ui.painter(), k_rect.left_center(), Align2::LEFT_CENTER, key, 11., rgb(0x7c7f86));
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 3.;
            ui.add(Label::new(RichText::new(value).size(11.).color(rgb(0xcfd1d5))).wrap().selectable(selectable));
            if let Some(sub) = sub {
                ui.add(Label::new(RichText::new(sub).size(10.5).color(rgb(0x7c7f86))).wrap());
            }
        });
    });
}

fn text_link(ui: &mut Ui, label: &str, color: Color32) -> Response {
    let galley = ui.painter().layout_no_wrap(label.into(), FontId::monospace(11.), Color32::PLACEHOLDER);
    let size = galley.size();
    let (rect, res) = ui.allocate_exact_size(vec2(size.x, 18.), Sense::click());
    res.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, label));
    let hot = res.hovered() || res.has_focus();
    let fg = if hot { Color32::WHITE } else { color };
    let p = ui.painter();
    p.galley(pos2(rect.left(), rect.center().y - size.y / 2.), galley, fg);
    if hot {
        let y = rect.center().y + size.y / 2. + 1.;
        p.hline(rect.x_range(), y, Stroke::new(1_f32, fg));
    }
    res.on_hover_cursor(CursorIcon::PointingHand)
}

/// Quiet neutral footer / inline button (primary is slightly brighter, never bright blue).
fn quiet_action_button(
    ui: &mut Ui,
    label: &str,
    width: f32,
    height: f32,
    enabled: bool,
    primary: bool,
) -> Response {
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, mut res) = ui.allocate_exact_size(vec2(width, height), sense);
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

fn danger_ghost_button(ui: &mut Ui, label: &str) -> Response {
    let w = (ui.painter().layout_no_wrap(label.into(), FontId::monospace(11.5), MUTED).size().x + 20.).ceil();
    let (rect, res) = ui.allocate_exact_size(vec2(w, 25.), Sense::click());
    res.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, label));
    let hot = res.hovered() || res.has_focus();
    let p = ui.painter();
    if hot {
        p.rect(rect, 2., rgb(0x321f23), Stroke::new(1_f32, rgb(0x62353c)), StrokeKind::Inside);
    }
    text(p, rect.center(), Align2::CENTER_CENTER, label, 11.5, if hot { rgb(0xf0b4b6) } else { rgb(0x9b9fa6) });
    res.on_hover_cursor(CursorIcon::PointingHand)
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
mod tests {
    use super::*;

    #[test]
    fn tool_folder_follows_the_system_and_overrides() {
        let base = env::temp_dir();
        let vars = |set: &'static [&str]| {
            let base = base.clone();
            move |name: &str| set.contains(&name).then(|| base.join(name).join("µ"))
        };
        let home = Some(base.join("home"));
        let at = |path: &str| base.join(path).join("SiFlux").join("Uno");
        let all = ["LOCALAPPDATA", "XDG_DATA_HOME"].as_slice();
        assert_eq!(
            resolve(vars(all), home.clone()).unwrap(),
            at(if cfg!(windows) {
                "LOCALAPPDATA/µ"
            } else if cfg!(target_os = "macos") {
                "home/Library/Application Support"
            } else {
                "XDG_DATA_HOME/µ"
            })
        );
        #[cfg(target_os = "linux")]
        assert_eq!(resolve(vars(&[]), home.clone()).unwrap(), at("home/.local/share"));
        assert_eq!(resolve(vars(&["SIFLUX_TOOLS"]), home).unwrap(), base.join("SIFLUX_TOOLS").join("µ"));
        assert!(resolve(vars(&[]), None).is_err());
        for invalid in ["relative".into(), base.join("..").join("tools")] {
            assert!(resolve(|_| Some(invalid.clone()), None).is_err());
        }
    }

    #[test]
    fn long_windows_appdata_falls_back_to_short_home_folder() {
        let user = |len: usize| {
            let home = PathBuf::from(format!(r"C:\Users\{}", "a".repeat(len)));
            let default = home.join("AppData").join("Local").join("SiFlux").join("Uno");
            let short = home.join(".siflux").join("Uno");
            (home, default, short)
        };
        // 16-char username: default is 50 chars and fits all compilers.
        let (home, default, _) = user(16);
        assert_eq!(shorten_windows_path(default.clone(), Some(home), |_| false), default);
        // 17-char username: default is 51 chars (exceeds ESP32 limit), falls back to home\.siflux\Uno.
        let (home, default, short) = user(17);
        assert_eq!(shorten_windows_path(default.clone(), Some(home.clone()), |_| false), short);
        // Existing installations at the default path are preserved.
        assert_eq!(shorten_windows_path(default.clone(), Some(home), |_| true), default);
        // 29-char username: fallback is 50 chars and still fits.
        let (home, default, short) = user(29);
        assert_eq!(shorten_windows_path(default, Some(home), |_| false), short);
        // 30-char username: fallback is 51 chars (also too long), keep default so check_path_length explains.
        let (home, default, _) = user(30);
        assert_eq!(shorten_windows_path(default.clone(), Some(home), |_| false), default);
    }
}
