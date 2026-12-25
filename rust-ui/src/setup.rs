//! The window that shows, installs and removes the compilers and the code helper.
mod installer;
pub(crate) mod stage;
pub(crate) mod unpack;
use installer::Part;
use stage::Job;

use crate::{
    Book, Result,
    theme::{AMBER, GREEN, HEADER, INK, MUTED, SEP, dialog_button, dialog_header, rgb, text},
};
use eframe::egui::*;
use embedded_lab::desktop::{
    Family, added, check_host, language,
    packages::{self, Installed},
};
use std::{
    env,
    path::{Path, PathBuf},
};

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

fn resolve(var: impl Fn(&str) -> Option<PathBuf>, home: Option<PathBuf>) -> Result<PathBuf> {
    let path = var("SIFLUX_TOOLS")
        .or_else(|| data_dir(&var, home).map(|p| p.join("SiFlux").join("Uno")))
        .ok_or("SiFlux found no folder for its data. Set SIFLUX_TOOLS to a new folder.")?;
    if !path.is_absolute() || path.components().any(|c| c == std::path::Component::ParentDir) {
        return Err("Use a full path without .. for the tool folder. Check SIFLUX_TOOLS.".into());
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
            return if language::is_installed(root) {
                Self::Ready
            } else if is_absent(&root.join(language::FOLDER)) {
                Self::Missing
            } else {
                Self::Broken(OTHER.into())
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
        ui.set_width(514.);
        ui.spacing_mut().item_spacing = vec2(8., 0.);
        let header = dialog_header(ui, 514., 42.);
        let p = ui.painter();
        let stroke = Stroke::new(1.4_f32, MUTED);
        for (x, y) in [(6., -4.), (12., 4.)] {
            let c = header.left_center() + vec2(16., y);
            p.line_segment([c + vec2(1., 0.), c + vec2(17., 0.)], stroke);
            p.circle(c + vec2(x, 0.), 2.2, HEADER, stroke);
        }
        text(p, header.left_center() + vec2(44., 0.), Align2::LEFT_CENTER, "Compiler setup", 14., INK);
        let height = (ui.ctx().content_rect().height() - 150.).max(120.);
        let busy = ui
            .scope(|ui| {
                ui.set_max_height(height);
                ScrollArea::vertical()
                    .max_height(height)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        Frame::NONE
                            .inner_margin(16)
                            .show(ui, |ui| {
                                ui.spacing_mut().item_spacing.y = 8.;
                                self.body(ui)
                            })
                            .inner
                    })
                    .inner
            })
            .inner;
        if busy {
            return true;
        }
        ui.painter().hline(ui.max_rect().x_range(), ui.next_widget_position().y, SEP);
        Frame::NONE
            .inner_margin(Margin::symmetric(16, 11))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| self.footer(ui)).inner
                })
                .inner
            })
            .inner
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

    // While the portal or installer is active, only its cancel control is available.
    fn body(&mut self, ui: &mut Ui) -> bool {
        ui.set_width(ui.available_width().min(482.));
        if let Some(request) = &self.pending {
            match request.result.try_recv() {
                Ok(selection) => self.selected_folder(selection),
                Err(std::sync::mpsc::TryRecvError::Empty) => {
                    ui.label("Choose the folder containing your downloaded archives.");
                    if ui.button("Cancel").clicked() || ui.input(|i| i.key_pressed(Key::Escape)) {
                        self.selected_folder(Ok(None));
                        ui.ctx().request_repaint();
                    }
                    return true;
                }
                Err(_) => self.selected_folder(Err("Folder chooser stopped unexpectedly.")),
            }
        }
        if let Some(job) = &mut self.job {
            let removed = job.removed.is_some();
            match job.poll() {
                Ok(false) => {
                    job.show(ui);
                    if self.leaving {
                        let what = if removed { "Wait until this is done" } else { "Cancel the setup first" };
                        ui.colored_label(AMBER, format!("{what}, then close SiFlux."));
                    }
                    ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));
                    if !removed
                        && (ui.button("Cancel setup").clicked() || ui.input(|i| i.key_pressed(Key::Escape)))
                    {
                        job.cancel();
                    }
                    return true;
                }
                result => self.refresh(result.map(|_| ()), removed),
            }
        }
        self.parts(ui);
        ui.add(Label::new(RichText::new(self.chosen.about()).color(MUTED)).wrap());
        if let State::Broken(why) | State::Unusable(why) = self.state(self.chosen) {
            ui.add(Label::new(RichText::new(why).color(AMBER)).wrap());
        }
        let missing = self.missing();
        if !missing.is_empty() {
            ui.add_space(5.);
            self.source_switch(ui);
            ui.add_space(4.);
            let hint = if self.offline {
                if self.folder_row(ui) {
                    return true;
                }
                "Choose the folder with the downloaded archives. No downloads.".into()
            } else {
                let mut sources: Vec<_> = missing.iter().map(|part| part.source()).collect();
                sources.dedup();
                let bytes = missing.iter().map(|part| part.download_size()).sum();
                let space = missing.iter().map(|part| part.space()).sum::<u64>() * 1_000_000;
                let and = if missing.len() > 1 { " This includes the Arduino compiler." } else { "" };
                format!(
                    "SiFlux downloads {} from {} and needs {} of space.{and}",
                    size(bytes),
                    sources.join(" and "),
                    size(space)
                )
            };
            ui.label(RichText::new(hint).size(12.).color(MUTED));
        }
        if self.removing
            && let (Some(root), Some(folder)) = (&self.root, self.chosen.folder())
        {
            let (folder, again) = (root.join(folder), size(self.chosen.download_size()));
            let question = format!("Remove {}? Installing it again downloads {again}.", folder.display());
            ui.add(Label::new(question).wrap());
        }
        if !self.feedback.is_empty() {
            ui.add(Label::new(&self.feedback).wrap());
        }
        ui.horizontal(|ui| {
            let arrow = if self.details_open { "⌄" } else { "›" };
            let toggle = Button::new(RichText::new("Setup details").size(12.).color(MUTED))
                .right_text(arrow)
                .corner_radius(2);
            if ui.add(toggle).clicked() {
                self.details_open = !self.details_open;
            }
            if self.offline && !missing.is_empty() {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui
                        .add(
                            Button::new(
                                RichText::new(if self.copied { "List copied" } else { "Copy download list" })
                                    .size(12.)
                                    .color(INK),
                            )
                            .corner_radius(2),
                        )
                        .clicked()
                    {
                        let lists: Vec<_> = missing.iter().map(|part| part.download_list()).collect();
                        ui.ctx().copy_text(lists.join("\n"));
                        self.copied = true;
                    }
                });
            }
        });
        if self.details_open {
            ui.label(self.chosen.contents());
            if self.offline && !missing.is_empty() {
                ui.label("Keep the archives compressed. SiFlux checks their SHA-256 hashes before use.");
            }
            ui.label("Your projects");
            ui.add(Label::new(&self.book).wrap().selectable(true));
            ui.colored_label(MUTED, "Use File → Open → Other folder… to copy a project from somewhere else.");
            if let Some(root) = &self.root {
                ui.label("Tool folder");
                ui.add(Label::new(root.display().to_string()).wrap().selectable(true));
            }
        }
        false
    }

    /// The list of parts, which also chooses one.
    fn parts(&mut self, ui: &mut Ui) {
        Frame::NONE.fill(crate::theme::PAPER).stroke(SEP).inner_margin(3).corner_radius(2).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 2.;
            for part in Part::ALL {
                let chosen = self.chosen == part;
                let (rect, row) = ui.allocate_exact_size(vec2(ui.available_width(), 34.), Sense::click());
                row.widget_info(|| WidgetInfo::selected(WidgetType::RadioButton, true, chosen, part.name()));
                let p = ui.painter();
                if chosen || row.hovered() {
                    p.rect_filled(rect, 2., rgb(if chosen { 0x313337 } else { 0x222326 }));
                }
                if row.has_focus() {
                    p.rect_stroke(rect, 2., crate::theme::BUTTON_BORDER, StrokeKind::Inside);
                }
                let at = rect.left_center() + vec2(10., 0.);
                text(p, at, Align2::LEFT_CENTER, part.name(), 13., if chosen { Color32::WHITE } else { INK });
                let (state, color) = match self.state(part) {
                    State::Ready => ("Installed", GREEN),
                    State::Missing => ("Not installed", MUTED),
                    State::Broken(_) => ("Needs attention", AMBER),
                    State::Unusable(_) => ("Not available", MUTED),
                };
                let at = rect.right_center() - vec2(10., 0.);
                text(p, at, Align2::RIGHT_CENTER, state, 12., color);
                if row.clicked() && !chosen {
                    self.chosen = part;
                    self.removing = false;
                    self.copied = false;
                    self.feedback.clear();
                }
            }
        });
    }

    fn source_switch(&mut self, ui: &mut Ui) {
        Frame::NONE.fill(crate::theme::PAPER).stroke(SEP).inner_margin(3).corner_radius(2).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 2.;
                let width = (ui.available_width() - 2.) / 2.;
                for (offline, label) in [(false, "Online"), (true, "Local files")] {
                    let active = self.offline == offline;
                    let button = Button::new(RichText::new(label).color(if active { INK } else { MUTED }))
                        .selected(active)
                        .corner_radius(2);
                    let button = if active { button.fill(rgb(0x343539)) } else { button };
                    if ui.add_sized([width, 30.], button).clicked() && !active {
                        self.offline = offline;
                        self.copied = false;
                        self.feedback.clear();
                    }
                }
            });
        });
    }

    fn folder_row(&mut self, ui: &mut Ui) -> bool {
        let browse = ui
            .horizontal(|ui| {
                let width = ui.available_width() - 112.;
                let field = ui.add_sized(
                    [width, 32.],
                    TextEdit::singleline(&mut self.folder)
                        .hint_text("Select a folder or paste its path")
                        .margin(Margin::symmetric(8, 7))
                        .char_limit(4096),
                );
                crate::theme::field_hover(ui.painter(), field.rect, &field);
                if field.changed() {
                    self.feedback.clear();
                }
                let button = dialog_button(ui, "   Browse…", 104., false, INK);
                let at = |x, y| button.rect.left_center() + vec2(x, y);
                let stroke = Stroke::new(1.3_f32, MUTED);
                ui.painter().add(Shape::closed_line(
                    vec![at(10., -5.), at(15., -5.), at(17., -3.), at(24., -3.), at(24., 6.), at(10., 6.)],
                    stroke,
                ));
                ui.painter().line_segment([at(10., 0.), at(24., 0.)], stroke);
                button.clicked()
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

    fn footer(&mut self, ui: &mut Ui) -> bool {
        let escape = ui.input(|i| i.key_pressed(Key::Escape));
        if self.removing {
            if dialog_button(ui, "Remove", 85., true, INK).clicked() {
                self.removing = false;
                self.start(
                    self.root
                        .as_deref()
                        .ok_or("No tool folder".into())
                        .and_then(|r| installer::remove(self.chosen, r)),
                );
                ui.ctx().request_repaint();
            } else if dialog_button(ui, "Keep", 65., false, MUTED).clicked() || escape {
                self.removing = false;
            }
            return true;
        }
        let missing = self.missing();
        if !missing.is_empty() {
            let enabled = !self.offline || !self.folder.trim().is_empty();
            let label = self.chosen.action();
            let clicked =
                ui.add_enabled_ui(enabled, |ui| dialog_button(ui, label, 145., true, INK).clicked()).inner;
            if clicked && let Some(root) = &self.root {
                let offline = self.offline.then(|| Path::new(&self.folder));
                if offline.is_some_and(|p| {
                    !p.is_absolute() || p.components().any(|c| c == std::path::Component::ParentDir)
                }) {
                    self.feedback = "Enter an absolute folder path without ..".into();
                } else {
                    self.start(installer::add(missing, root, offline));
                }
                ui.ctx().request_repaint();
                return true;
            }
        }
        let close = dialog_button(ui, "Close", 65., false, MUTED).clicked();
        if self.can_remove() && dialog_button(ui, "Remove…", 85., false, MUTED).clicked() {
            self.removing = true;
            self.feedback.clear();
        }
        !close && !escape
    }

    fn start(&mut self, job: Result<Job<Part>>) {
        self.leaving = false;
        match job {
            Ok(job) => self.job = Some(job),
            Err(e) => self.feedback = format!("Cannot start setup. {e}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn choosing_archives_does_not_start_setup() {
        let mut status = Status::inspect(Err("No installation".into()));
        status.selected_folder(Ok(Some("/media/USB µ".into())));
        assert_eq!(status.folder, "/media/USB µ");
        status.selected_folder(Ok(None));
        assert_eq!(status.folder, "/media/USB µ");
        status.selected_folder(Err("Chooser unavailable"));
        assert_eq!(status.feedback, "Chooser unavailable");
        assert_eq!(status.folder, "/media/USB µ");
        assert!(status.job.is_none());
    }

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
}
