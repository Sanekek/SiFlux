//! Libraries in the Files tree, library editor tabs and their dialogs.
use super::{Imported, Reading, Status, compare, key, split_key};
use crate::{
    App, Dialog,
    project::folder,
    shell::{
        folder_icon, item, separator,
        tree::{
            Look, NAME_INK, ROW, Row as Inside, add_rows, clicked_again, file_icon, name_of, paint_name,
            paint_row, path_hint,
        },
    },
    theme::*,
};
use eframe::egui::*;
use std::{collections::BTreeSet, path::PathBuf, thread::JoinHandle};

/// The path of the row above all libraries.
const HEADER: &str = "libraries";
pub(crate) const FROM_CATALOG: &str = "Add library…";
pub(crate) const FROM_FOLDER: &str = "Add library from folder…";
pub(crate) const FROM_ZIP: &str = "Add library from .zip…";
/// Files above this open on request, since syntax highlighting and layout get slow.
const LARGE_TAB: usize = 2 << 20;

/// A tree action deferred until the rows release their borrows.
pub(crate) type Action = Box<dyn FnOnce(&mut App, &Context)>;

/// Libraries pane state: import progress and expanded rows.
#[derive(Default)]
pub struct Pane {
    chooser: Option<folder::Request>,
    job: Option<JoinHandle<Result<(PathBuf, Reading), String>>>,
    pub(crate) expanded: BTreeSet<String>,
    collapsed: bool,
    /// Bumped on every project edit so cached comparisons know to rebuild.
    pub revision: u64,
    pub(crate) compare: Option<compare::View>,
    /// Comparison tabs showing whole files instead of changes with context.
    pub(super) whole: BTreeSet<String>,
    /// Large library files the user chose to open anyway.
    opened: BTreeSet<String>,
}

impl Pane {
    pub fn busy(&self) -> bool {
        self.chooser.is_some() || self.job.is_some()
    }
}

enum Row {
    Header,
    Library(String),
    /// A file or folder in a library, by the key of its tab.
    Inside(String, Inside),
}

fn status_text(status: Status) -> (String, Color32) {
    match status {
        Status::Original => ("Original".into(), MUTED),
        Status::Edited(0) => ("Editable".into(), TEAL),
        Status::Edited(n) => (format!("Edited · {n}"), AMBER),
        Status::EditedUnknown => ("Edited".into(), AMBER),
        Status::Missing => ("Missing".into(), rgb(0xf0b4b6)),
    }
}

/// Where a library can come from. The Libraries panel is itself the catalog, so it leaves that out.
pub(crate) fn add_menu(ui: &mut Ui, enabled: bool, catalog: bool) -> Option<Action> {
    let mut action: Option<Action> = None;
    if catalog && item(ui, FROM_CATALOG, "", true, 0.) {
        action = Some(Box::new(|app, _| app.open_libraries(None)));
    }
    for (label, zip) in [(FROM_FOLDER, false), (FROM_ZIP, true)] {
        if item(ui, label, "", enabled, 0.) {
            action = Some(Box::new(move |app, ctx| app.add_library(ctx, zip)));
        }
    }
    action
}

impl App {
    fn library_rows(&self) -> Vec<Row> {
        let mut rows = vec![Row::Header];
        if self.libraries.collapsed {
            return rows;
        }
        for library in &self.project.libraries {
            rows.push(Row::Library(library.dir.clone()));
            if self.libraries.expanded.contains(&library.dir) {
                let names: Vec<_> = library.listed().map(|path| key(&library.dir, path)).collect();
                let names: Vec<_> = names.iter().map(String::as_str).collect();
                let mut inside = Vec::new();
                add_rows(&mut inside, &names, &key(&library.dir, ""), &self.panes.folded);
                rows.extend(inside.into_iter().map(|row| Row::Inside(library.dir.clone(), row)));
            }
        }
        rows
    }

    /// Height the Libraries section wants below the project files.
    pub(crate) fn library_height(&self) -> f32 {
        self.library_rows().len() as f32 * ROW
    }

    /// Ask for a library folder, or a `.zip` archive when `zip` is set.
    pub(crate) fn add_library(&mut self, ctx: &Context, zip: bool) {
        if self.libraries.busy() {
            self.notice = "A library is already being added".into();
            return;
        }
        let request = if zip {
            folder::choose_zip(ctx.clone(), "Choose a library .zip")
        } else {
            folder::choose(ctx.clone(), "Choose a library folder")
        };
        match request {
            Ok(request) => self.libraries.chooser = Some(request),
            Err(e) => self.notice = format!("File chooser unavailable. {e}"),
        }
    }

    pub(crate) fn poll_libraries(&mut self, ctx: &Context) {
        if let Some(request) = &self.libraries.chooser
            && let Ok(selection) = request.result.try_recv()
        {
            self.libraries.chooser = None;
            match selection {
                Ok(Some(path)) => self.read_library(ctx, path, false),
                Ok(None) => {}
                Err(e) => self.notice = e.into(),
            }
        }
        if self.libraries.job.as_ref().is_some_and(JoinHandle::is_finished) {
            let job = self.libraries.job.take().expect("finished job");
            let result = job.join().unwrap_or_else(|_| Err("Library import stopped unexpectedly".into()));
            let added = result.map_err(Into::into).and_then(|(path, reading)| match reading {
                Reading::Ready(imported) => self.install_library(imported),
                Reading::Confirm(findings) => {
                    self.notice.clear();
                    self.dialog = Some(Dialog::ConfirmLibrary { path, findings });
                    Ok(())
                }
            });
            if let Err(e) = added {
                self.notice = format!("Could not add the library. {e}");
            }
        }
    }

    /// Read a library folder or archive off the UI thread. `force` accepts everything the first read asked about.
    pub(crate) fn read_library(&mut self, ctx: &Context, path: PathBuf, force: bool) {
        if self.libraries.job.is_some() {
            return;
        }
        self.notice = "Reading library…".into();
        let ctx = ctx.clone();
        self.libraries.job = Some(std::thread::spawn(move || {
            let path = super::library_root(path);
            let result = super::read(&path, force).map(|r| (path, r)).map_err(|e| e.to_string());
            ctx.request_repaint();
            result
        }));
    }

    pub(crate) fn install_library(&mut self, imported: Imported) -> crate::Result<()> {
        self.install_libraries(vec![imported], false)
    }

    /// Add libraries together or not at all. `replace` lets the first one change the version of an
    /// unedited copy; the rest are dependencies, and ones the project already has stay as they are.
    pub(crate) fn install_libraries(&mut self, all: Vec<Imported>, replace: bool) -> crate::Result<()> {
        let mut next = self.project.clone();
        let (mut skipped, mut warnings, mut added) = (0, vec![], vec![]);
        for (i, imported) in all.into_iter().enumerate() {
            let library = imported.library;
            let present = next.library(&library.dir);
            if i > 0 && present.is_some_and(|l| l.original.is_some() || l.base != library.base) {
                continue;
            }
            let restored = present.is_some_and(|l| l.base == library.base && l.original.is_none());
            // A missing original is only ever restored, never swapped for something else.
            if i == 0 && replace && present.is_some_and(|l| l.original.is_some() && l.base != library.base) {
                next.replace_library(library.clone())?;
            } else {
                next.add_library(library.clone())?;
            }
            self.book.store_library(&library)?;
            added.push((library.dir.clone(), library.label(), restored));
            skipped += imported.skipped;
            warnings.extend(imported.warnings);
        }
        let Some((dir, label, restored)) = added.first().cloned() else { return Ok(()) };
        self.project = next;
        self.libraries.collapsed = false;
        self.libraries.expanded.insert(dir);
        self.edited();
        if restored && added.len() == 1 {
            self.notice = format!("Restored the original of {label}");
            return Ok(());
        }
        let label = match added.len() - 1 {
            0 => label,
            1 => format!("{label} and {}", added[1].1),
            n => format!("{label} and {n} libraries it needs"),
        };
        let left = match skipped {
            0 => String::new(),
            1 => " · 1 file left out (not source or license)".into(),
            n => format!(" · {n} files left out (not source or license)"),
        };
        let review = match warnings.len() {
            0 => String::new(),
            1 => " · 1 include to review before building".into(),
            n => format!(" · {n} includes to review before building"),
        };
        self.notice = format!("Added {label}{left}{review}. Save to keep it in the project.");
        Ok(())
    }

    pub(crate) fn open_library_file(&mut self, dir: &str, path: &str) {
        self.panes.clear_selection();
        self.wiring = false;
        self.active = key(dir, path);
    }

    /// Show a library's files in the Files tree.
    pub(crate) fn show_library_files(&mut self, dir: &str) {
        self.panes.files();
        self.panes.layout.collapsed = false;
        self.libraries.collapsed = false;
        self.libraries.expanded.insert(dir.to_owned());
    }

    pub(crate) fn make_editable(&mut self, dir: &str) {
        if self.copy_library(dir) {
            self.library_copied(dir);
        }
    }

    /// Gives the project its own copy of a library, unless it has one.
    pub(crate) fn copy_library(&mut self, dir: &str) -> bool {
        let Some(library) = self.project.library_mut(dir) else { return false };
        let copied = library.make_editable();
        if matches!(copied, Ok(true)) {
            self.edited();
        }
        copied.unwrap_or_else(|e| {
            self.notice = e.to_string();
            false
        })
    }

    pub(crate) fn revert_file(&mut self, dir: &str, path: &str) {
        let Some(library) = self.project.library_mut(dir) else { return };
        match library.revert_file(path) {
            Ok(()) => {
                self.notice = format!("Reverted {path} to the original");
                self.edited();
            }
            Err(e) => self.notice = e.to_string(),
        }
    }

    /// Draw the Libraries section of the Files tree in `area`.
    pub(crate) fn library_tree(&mut self, ui: &mut Ui, area: Rect, look: &Look) {
        let rows = self.library_rows();
        let mut inner = pane(ui, area, "library-tree");
        let current = if self.wiring { String::new() } else { self.active.clone() };
        let mut action: Option<Action> = None;
        ScrollArea::vertical().id_salt("library-rows").auto_shrink([false, true]).show(&mut inner, |ui| {
            ui.spacing_mut().item_spacing = Vec2::ZERO;
            for row in &rows {
                let (rect, res) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::click());
                let p = ui.painter().clone();
                match row {
                    Row::Header => {
                        let open = !self.libraries.collapsed;
                        let place = paint_row(&p, rect, HEADER, look, &res, false, INK);
                        paint_fold(&p, place.arrow, open, MUTED);
                        folder_icon(&p, place.icon, open);
                        let count = self.project.libraries.len();
                        paint_name(&p, place.name, rect.right() - 54., "Libraries", place.ink);
                        if count > 0 {
                            text(
                                &p,
                                rect.right_center() - vec2(36., 0.),
                                Align2::RIGHT_CENTER,
                                &count.to_string(),
                                11.,
                                MUTED,
                            );
                        }
                        // An odd size leaves the same room on both sides of a line of one pixel.
                        let middle = rect.right_center() + vec2(-15.5, 0.5);
                        let plus = Rect::from_center_size(middle, Vec2::splat(21.));
                        let add = ui
                            .interact(plus, ui.id().with("add-library"), Sense::click())
                            .on_hover_text("Add library");
                        if add.clicked() {
                            action = Some(Box::new(|app, _| app.open_libraries(None)));
                        }
                        if add.hovered() {
                            p.rect(plus, 2., rgb(0x292a2d), BUTTON_BORDER, StrokeKind::Inside);
                        }
                        paint_plus(&p, plus.center(), 11., MUTED);
                        let res = if count == 0 {
                            res.on_hover_text(
                                "Add libraries to this project with +. Other projects are unaffected.",
                            )
                        } else {
                            res
                        };
                        if res.clicked() {
                            self.libraries.collapsed = !self.libraries.collapsed;
                        }
                        res.context_menu(|ui| {
                            ui.set_width(230.);
                            action = add_menu(ui, !self.libraries.busy(), true).or(action.take());
                        });
                        if res.context_menu_opened() {
                            self.panes.menu = Some(HEADER.into());
                        }
                    }
                    Row::Library(dir) => {
                        let Some(library) = self.project.library(dir) else { continue };
                        let open = self.libraries.expanded.contains(dir);
                        let path = format!("{}{dir}", super::PREFIX);
                        let place = paint_row(&p, rect, &path, look, &res, false, INK);
                        paint_fold(&p, place.arrow, open, MUTED);
                        folder_icon(&p, place.icon, open);
                        let (status, color) = status_text(library.status());
                        let status = p.layout_no_wrap(status, FontId::monospace(11.), color);
                        let end = rect.right() - 10. - status.size().x;
                        paint_name(&p, place.name, end - 10., &library.label(), place.ink);
                        p.galley(pos2(end, rect.center().y - status.size().y / 2.), status, color);
                        let about = match library.status() {
                            Status::Original => "Original. Shared with other projects.",
                            Status::Edited(_) => "Editable copy kept in this project",
                            Status::EditedUnknown => {
                                "Editable copy kept in this project. The original is not in this sketchbook."
                            }
                            Status::Missing => "Not in this sketchbook. Right-click and choose Show in Libraries, or add it again.",
                        };
                        let res = res.on_hover_ui(|ui| {
                            path_hint(ui, &self.place_of(&path));
                            ui.label(about);
                        });
                        if res.clicked() {
                            if open {
                                self.libraries.expanded.remove(dir);
                            } else {
                                self.libraries.expanded.insert(dir.clone());
                            }
                        }
                        let status = library.status();
                        let label = library.label();
                        let dir = dir.clone();
                        res.context_menu(|ui| {
                            ui.set_width(210.);
                            let original = matches!(status, Status::Original);
                            let edited = matches!(status, Status::Edited(_));
                            if item(ui, "Edit for this project", "", original, 0.) {
                                let dir = dir.clone();
                                action = Some(Box::new(move |app, _| app.make_editable(&dir)));
                            }
                            if item(
                                ui,
                                "Compare with original",
                                "",
                                matches!(status, Status::Edited(n) if n > 0),
                                0.,
                            ) {
                                let dir = dir.clone();
                                action = Some(Box::new(move |app, _| app.open_compare(&dir, None)));
                            }
                            if item(ui, "Revert all to original…", "", edited, 0.) {
                                let dir = dir.clone();
                                action =
                                    Some(Box::new(move |app, _| app.ask_revert(&dir)));
                            }
                            separator(ui);
                            if item(ui, "Show in Libraries", "", true, 0.) {
                                let dir = dir.clone();
                                action = Some(Box::new(move |app, _| app.open_libraries(Some(&dir))));
                            }
                            if item(ui, "Copy name and version", "", true, 0.) {
                                ui.ctx().copy_text(label.clone());
                            }
                            if item(ui, "Remove from project", "", true, 0.) {
                                let dir = dir.clone();
                                action =
                                    Some(Box::new(move |app, _| app.remove_library(&dir)));
                            }
                        });
                        if res.context_menu_opened() {
                            self.panes.menu = Some(path);
                        }
                    }
                    Row::Inside(_, Inside { path, folder: true }) => {
                        let open = !self.panes.folded.contains(path);
                        let place = paint_row(&p, rect, path, look, &res, false, INK);
                        paint_fold(&p, place.arrow, open, MUTED);
                        folder_icon(&p, place.icon, open);
                        paint_name(&p, place.name, rect.right() - 10., name_of(path), place.ink);
                        let res = res.on_hover_ui(|ui| path_hint(ui, &self.place_of(path)));
                        let mut toggle = res.clicked();
                        res.context_menu(|ui| {
                            ui.set_width(200.);
                            toggle |= item(ui, if open { "Collapse" } else { "Expand" }, "", true, 0.);
                            if item(ui, "Copy Relative Path", "", true, 0.) {
                                ui.ctx().copy_text(path.clone());
                            }
                        });
                        if res.context_menu_opened() {
                            self.panes.menu = Some(path.clone());
                        }
                        if toggle {
                            self.panes.toggle_folder(path);
                        }
                    }
                    Row::Inside(dir, Inside { path: tab, folder: false }) => {
                        let Some(library) = self.project.library(dir) else { continue };
                        let Some((_, path)) = split_key(tab) else { continue };
                        let editable = library.edited.is_some();
                        let changed = library.file_changed(path);
                        let ink = if editable { NAME_INK } else { MUTED };
                        let place = paint_row(&p, rect, tab, look, &res, *tab == current, ink);
                        file_icon(&p, place.icon, if editable { INK } else { MUTED });
                        paint_name(&p, place.name, rect.right() - 22., name_of(path), place.ink);
                        if changed {
                            p.circle_filled(rect.right_center() - vec2(12., 0.), 3., AMBER);
                        }
                        let res = res.on_hover_ui(|ui| {
                            path_hint(ui, &self.place_of(tab));
                            if changed {
                                ui.label("Changed from the original");
                            }
                        });
                        let (dir, path) = (dir.clone(), path.to_owned());
                        if res.clicked() {
                            self.panes.visit(tab);
                            self.open_library_file(&dir, &path);
                            // Two quick clicks can be on two files.
                            if clicked_again(&res) && *tab == current {
                                self.panes.keep_tab(tab);
                            }
                        }
                        res.context_menu(|ui| {
                            ui.set_width(200.);
                            if item(ui, "Open", "", true, 0.) {
                                self.open_library_file(&dir, &path);
                                self.panes.keep_tab(tab);
                            }
                            if item(ui, "Compare with original", "", changed, 0.) {
                                let (dir, path) = (dir.clone(), path.clone());
                                action = Some(Box::new(move |app, _| app.open_compare(&dir, Some(&path))));
                            }
                            if item(ui, "Revert file", "", changed, 0.) {
                                let (dir, path) = (dir.clone(), path.clone());
                                action = Some(Box::new(move |app, _| app.revert_file(&dir, &path)));
                            }
                            separator(ui);
                            if item(ui, "Copy Relative Path", "", true, 0.) {
                                ui.ctx().copy_text(tab.clone());
                            }
                        });
                        if res.context_menu_opened() {
                            self.panes.menu = Some(tab.clone());
                        }
                    }
                }
            }
        });
        if let Some(action) = action {
            action(self, ui.ctx());
        }
    }

    /// Banner and editor for a `libraries/<dir>/<path>` tab.
    pub(crate) fn library_editor(&mut self, ui: &mut Ui, paper: Rect) {
        let active = self.active.clone();
        let Some((dir, path)) = split_key(&active) else { return };
        let Some(library) = self.project.library(dir) else { return };
        let (label, editable, changed) = (library.label(), library.edited.is_some(), library.file_changed(path));
        let comparable = editable && library.original.is_some();
        let Some(text_now) = library.files().and_then(|f| f.get(path)).cloned() else { return };
        let banner = Rect::from_min_size(paper.min, vec2(paper.width(), 34.));
        let p = ui.painter();
        p.rect_filled(banner, 0., rgb(0x1c1d20));
        p.hline(banner.x_range(), banner.bottom() - 0.5, SEP);
        let state = if editable { "Edited for this project" } else { "Original" };
        let mut x = banner.right() - 8.;
        let mut button = |ui: &mut Ui, label: &str, width: f32, enabled: bool| {
            let r = Rect::from_min_size(pos2(x - width, banner.top() + 5.), vec2(width, 24.));
            x -= width + 6.;
            ui.add_enabled_ui(enabled, |ui| flat(ui, r, label, false).clicked()).inner && enabled
        };
        if !editable {
            if button(ui, "Edit for this project", 168., true) {
                self.make_editable(dir);
            }
        } else if comparable {
            if button(ui, "Revert file", 96., changed) {
                self.revert_file(dir, path);
            }
            if button(ui, "Compare with original", 176., changed) {
                self.open_compare(dir, Some(path));
            }
        }
        let room = (x - banner.left() - 16.).max(40.);
        let caption = fit_label(ui.painter(), &format!("{label} · {state}"), &FontId::monospace(12.), room);
        let color = if editable { AMBER } else { MUTED };
        text(ui.painter(), banner.left_center() + vec2(12., 0.), Align2::LEFT_CENTER, &caption, 12., color);
        let body = Rect::from_min_max(banner.left_bottom(), paper.max);
        ui.painter().rect_filled(body, 0., PAPER);
        let mut source = pane(ui, body, "library-source");
        if text_now.len() > LARGE_TAB && !self.libraries.opened.contains(&active) {
            let center = body.center();
            let p = source.painter();
            let note = format!("{path} is {}. Opening it may be slow.", super::size(text_now.len()));
            text(p, center - vec2(0., 24.), Align2::CENTER_CENTER, &note, 13., MUTED);
            let r = Rect::from_center_size(center + vec2(0., 12.), vec2(128., 28.));
            if flat(&mut source, r, "Open anyway", false).clicked() {
                self.libraries.opened.insert(active);
            }
            return;
        }
        let Some(typed) = self.code(&mut source, &active) else { return };
        self.typed(&active, typed);
    }

    /// Reverts a library, but first shows what gets lost, if anything.
    pub(crate) fn ask_revert(&mut self, dir: &str) {
        let Some(library) = self.project.library(dir) else { return };
        let changes = library.amounts();
        if changes.is_empty() {
            self.revert_library(dir);
        } else {
            self.dialog = Some(Dialog::RevertLibrary(dir.into(), changes));
        }
    }

    pub(crate) fn revert_library(&mut self, dir: &str) {
        let Some(library) = self.project.library_mut(dir) else { return };
        match library.revert_all() {
            Ok(()) => {
                self.notice = format!("{} restored to the original", library.label());
                self.edited();
            }
            Err(e) => self.notice = e.to_string(),
        }
    }
}
