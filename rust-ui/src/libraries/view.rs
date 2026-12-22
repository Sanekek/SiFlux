//! Libraries in the Files tree, library editor tabs and their dialogs.
use super::{Imported, Reading, Status, compare, key, split_key};
use crate::{
    App, Dialog,
    project::folder,
    shell::{folder_icon, item, separator},
    theme::*,
};
use eframe::egui::*;
use std::{collections::BTreeSet, path::PathBuf, sync::Arc, thread::JoinHandle};

const ROW: f32 = 30.;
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
    expanded: BTreeSet<String>,
    collapsed: bool,
    /// Skip the confirmation when typing into an original library file.
    pub quiet_edits: bool,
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
    File(String, String),
}

fn triangle(p: &Painter, at: Pos2, open: bool) {
    let d = if open { vec2(0., 4.) } else { vec2(4., 0.) };
    p.add(Shape::convex_polygon(
        vec![at + d * 0.5, at - d * 0.5 + d.rot90(), at - d * 0.5 - d.rot90()],
        MUTED,
        Stroke::NONE,
    ));
}

fn file_glyph(p: &Painter, center: Pos2, color: Color32) {
    let at = center + vec2(-4.5, -6.);
    p.add(Shape::line(
        vec![at, at + vec2(5., 0.), at + vec2(9., 4.), at + vec2(9., 12.), at + vec2(0., 12.), at],
        Stroke::new(1.2_f32, color),
    ));
}

fn lock_glyph(p: &Painter, center: Pos2) {
    let stroke = Stroke::new(1.1_f32, MUTED);
    let body = Rect::from_center_size(center + vec2(0., 2.), vec2(8., 6.));
    p.rect_stroke(body, 1., stroke, StrokeKind::Inside);
    p.add(Shape::line(
        vec![
            body.left_top() + vec2(1.5, 0.),
            center + vec2(-2.5, -3.5),
            center + vec2(2.5, -3.5),
            body.right_top() - vec2(1.5, 0.),
        ],
        stroke,
    ));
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

fn question_list(ui: &mut Ui, questions: &[String]) {
    ScrollArea::vertical().max_height(220.).auto_shrink([false, true]).show(ui, |ui| {
        for question in questions {
            ui.horizontal_top(|ui| {
                ui.label(RichText::new("•").color(AMBER));
                ui.add(Label::new(RichText::new(question).color(INK)).wrap());
            });
        }
    });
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
                rows.extend(library.listed().map(|path| Row::File(library.dir.clone(), path.clone())));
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
                Reading::Confirm(questions) => {
                    self.notice.clear();
                    self.dialog = Some(Dialog::ConfirmLibrary { path, questions });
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
        // Open tabs may now show another version's text.
        self.editor.session += 1;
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
        let Some(library) = self.project.library_mut(dir) else { return };
        match library.make_editable() {
            Ok(true) => {
                self.notice = format!(
                    "{} is now editable in this project. Other projects keep the original.",
                    library.label()
                );
                self.edited();
            }
            Ok(false) => {}
            Err(e) => self.notice = e.to_string(),
        }
    }

    pub(crate) fn revert_file(&mut self, dir: &str, path: &str) {
        let Some(library) = self.project.library_mut(dir) else { return };
        match library.revert_file(path) {
            Ok(()) => {
                self.notice = format!("Reverted {path} to the original");
                self.editor.session += 1;
                self.edited();
            }
            Err(e) => self.notice = e.to_string(),
        }
    }

    /// Draw the Libraries section of the Files tree in `area`.
    pub(crate) fn library_tree(&mut self, ui: &mut Ui, area: Rect) {
        let rows = self.library_rows();
        let mut inner = pane(ui, area, "library-tree");
        let current = if self.wiring { String::new() } else { self.active.clone() };
        let mut action: Option<Action> = None;
        ScrollArea::vertical().id_salt("library-rows").auto_shrink([false, true]).show(&mut inner, |ui| {
            ui.spacing_mut().item_spacing = Vec2::ZERO;
            for row in &rows {
                let (rect, res) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::click());
                let p = ui.painter().clone();
                let selected = matches!(row, Row::File(d, f) if key(d, f) == current);
                if selected || res.hovered() || res.context_menu_opened() {
                    p.rect_filled(rect, 0., if selected { rgb(0x303236) } else { rgb(0x242629) });
                }
                let y = rect.left_center();
                match row {
                    Row::Header => {
                        triangle(&p, y + vec2(26., 0.), !self.libraries.collapsed);
                        folder_icon(&p, y + vec2(48.5, 0.), !self.libraries.collapsed);
                        let count = self.project.libraries.len();
                        text(&p, y + vec2(62., 0.), Align2::LEFT_CENTER, "Libraries", 13., INK);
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
                        let plus = Rect::from_center_size(rect.right_center() - vec2(16., 0.), Vec2::splat(22.));
                        let add = ui
                            .interact(plus, ui.id().with("add-library"), Sense::click())
                            .on_hover_text("Add library");
                        if add.clicked() {
                            action = Some(Box::new(|app, _| app.open_libraries(None)));
                        }
                        if add.hovered() {
                            p.rect(plus, 2., rgb(0x292a2d), BUTTON_BORDER, StrokeKind::Inside);
                        }
                        for d in [vec2(5., 0.), vec2(0., 5.)] {
                            p.line_segment([plus.center() - d, plus.center() + d], Stroke::new(1.4_f32, MUTED));
                        }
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
                    }
                    Row::Library(dir) => {
                        let Some(library) = self.project.library(dir) else { continue };
                        let open = self.libraries.expanded.contains(dir);
                        triangle(&p, y + vec2(44., 0.), open);
                        let (status, color) = status_text(library.status());
                        let status_w = p.layout_no_wrap(status.clone(), FontId::monospace(11.), color).size().x;
                        let room = rect.width() - 62. - status_w - 20.;
                        let name = fit_label(&p, &library.label(), &FontId::monospace(13.), room);
                        text(&p, y + vec2(56., 0.), Align2::LEFT_CENTER, &name, 13., rgb(0xc7c9cc));
                        text(&p, rect.right_center() - vec2(10., 0.), Align2::RIGHT_CENTER, &status, 11., color);
                        let res = res.on_hover_text(match library.status() {
                            Status::Original => "Original, read-only. Shared with other projects.",
                            Status::Edited(_) => "Editable copy kept in this project",
                            Status::EditedUnknown => {
                                "Editable copy kept in this project. The original is not in this sketchbook."
                            }
                            Status::Missing => "Not in this sketchbook. Right-click and choose Show in Libraries, or add it again.",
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
                                    Some(Box::new(move |app, _| app.dialog = Some(Dialog::RevertLibrary(dir))));
                            }
                            separator(ui);
                            if item(ui, "Show in Libraries", "", true, 0.) {
                                let dir = dir.clone();
                                action = Some(Box::new(move |app, _| app.open_libraries(Some(&dir))));
                            }
                            if item(ui, "Copy name and version", "", true, 0.) {
                                ui.ctx().copy_text(label.clone());
                            }
                            if item(ui, "Remove from project…", "", true, 0.) {
                                let dir = dir.clone();
                                action =
                                    Some(Box::new(move |app, _| app.dialog = Some(Dialog::RemoveLibrary(dir))));
                            }
                        });
                    }
                    Row::File(dir, path) => {
                        let Some(library) = self.project.library(dir) else { continue };
                        let editable = library.edited.is_some();
                        let changed = library.file_changed(path);
                        if editable {
                            file_glyph(&p, y + vec2(76., 0.), INK);
                        } else {
                            lock_glyph(&p, y + vec2(76., 0.));
                        }
                        let room = rect.width() - 90. - 18.;
                        let label = fit_label(&p, path, &FontId::monospace(12.), room);
                        let color = if selected {
                            Color32::WHITE
                        } else if editable {
                            rgb(0xc7c9cc)
                        } else {
                            MUTED
                        };
                        text(&p, y + vec2(90., 0.), Align2::LEFT_CENTER, &label, 12., color);
                        if changed {
                            p.circle_filled(rect.right_center() - vec2(12., 0.), 3., AMBER);
                        }
                        let res = if changed { res.on_hover_text("Changed from the original") } else { res };
                        let (dir, path) = (dir.clone(), path.clone());
                        if res.clicked() {
                            self.open_library_file(&dir, &path);
                        }
                        res.context_menu(|ui| {
                            ui.set_width(200.);
                            if item(ui, "Open", "", true, 0.) {
                                self.open_library_file(&dir, &path);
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
                                ui.ctx().copy_text(key(&dir, &path));
                            }
                        });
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
        let state = if editable { "Edited for this project" } else { "Original · read-only" };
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
        let file = crate::debugger::file(&self.project, &active);
        let marks = crate::editor::Marks { debugger: &self.debugger, file: file.clone() };
        let next = self.editor.edit(&mut source, &active, &text_now, &marks);
        self.click_breakpoint(file.as_deref());
        let Some(next) = next else { return };
        if editable {
            if let Some(file) = &file {
                self.debugger.edited(file, &text_now, &next);
            }
            if let Some(text) =
                self.project.library_mut(dir).and_then(|l| l.edited.as_mut()).and_then(|files| files.get_mut(path))
            {
                *Arc::make_mut(text) = next;
                self.edited();
            }
        } else {
            if self.libraries.quiet_edits {
                self.apply_library_edit(&active, next);
            } else {
                self.dialog = Some(Dialog::EditLibrary { key: active.clone(), text: next, quiet: false });
            }
        }
    }

    /// Make the library editable and apply a pending edit from a read-only tab.
    pub(crate) fn apply_library_edit(&mut self, tab: &str, text: String) {
        let Some((dir, path)) = split_key(tab) else { return };
        self.make_editable(dir);
        if let Some(files) = self.project.library_mut(dir).and_then(|l| l.edited.as_mut()) {
            files.insert(path.into(), Arc::new(text));
            self.edited();
        }
    }

    pub(crate) fn remove_library(&mut self, dir: &str) {
        let Some(at) = self.project.libraries.iter().position(|l| l.dir == dir) else { return };
        let library = self.project.libraries.remove(at);
        let prefix = key(dir, "");
        let whole = compare::compare_key(dir, None);
        let ours = |tab: &str| tab.starts_with(&prefix) || tab == whole || tab.starts_with(&format!("{whole}/"));
        self.panes.tabs.retain(|tab| !ours(tab));
        if ours(&self.active) {
            self.active = self.project.main();
        }
        self.libraries.expanded.remove(dir);
        self.edited();
        self.notice = format!("Removed {} from this project. Save to apply.", library.label());
    }

    pub(crate) fn revert_library(&mut self, dir: &str) {
        let Some(library) = self.project.library_mut(dir) else { return };
        match library.revert_all() {
            Ok(()) => {
                self.notice = format!("{} restored to the original", library.label());
                self.editor.session += 1;
                self.edited();
            }
            Err(e) => self.notice = e.to_string(),
        }
    }

    /// Body of a library dialog. Returns false once it should close.
    pub(crate) fn library_dialog(&mut self, ui: &mut Ui, dialog: &mut Dialog) -> bool {
        let ctx = ui.ctx().clone();
        ui.set_width(460.);
        ui.spacing_mut().item_spacing = vec2(8., 10.);
        let heading = |ui: &mut Ui, text: String| {
            ui.label(RichText::new(text).size(16.).color(INK));
        };
        let body = |ui: &mut Ui, text: &str| {
            ui.add(Label::new(RichText::new(text).color(rgb(0xb4b7bb))).wrap());
        };
        let primary = match dialog {
            Dialog::EditLibrary { key, quiet, .. } => {
                let dir = split_key(key).map_or("", |(dir, _)| dir);
                heading(ui, format!("Edit {} for this project?", self.library_name(dir)));
                body(
                    ui,
                    "SiFlux keeps an editable copy in this project. Other projects keep the original, and you can compare or revert at any time.",
                );
                ui.checkbox(quiet, "Don’t ask again until SiFlux restarts");
                "Make editable"
            }
            Dialog::RemoveLibrary(dir) => {
                let edited = self.project.library(dir).is_some_and(|l| l.edited.is_some());
                heading(ui, format!("Remove {}?", self.library_name(dir)));
                body(
                    ui,
                    if edited {
                        "Saving removes the library and your edited copy from this project. The original stays available to other projects."
                    } else {
                        "Saving removes the library from this project. Other projects are unaffected."
                    },
                );
                "Remove"
            }
            Dialog::RevertLibrary(dir) => {
                heading(ui, format!("Revert {} to the original?", self.library_name(dir)));
                body(ui, "This discards every change in this project’s copy. Undo is not available after saving.");
                "Revert all"
            }
            Dialog::ConfirmLibrary { path, questions } => {
                let name =
                    path.file_name().map_or_else(|| path.display().to_string(), |n| n.to_string_lossy().into());
                heading(ui, format!("Add {name} anyway?"));
                body(ui, "This is unusual for a library. Check that it is the one you meant to add.");
                question_list(ui, questions);
                "Add anyway"
            }
            Dialog::ConfirmDownload(fetched) => {
                let name = fetched.imported.first().map(|i| i.library.label()).unwrap_or_default();
                heading(ui, format!("Add {name} anyway?"));
                body(ui, "The download matches Arduino’s catalog, but something in it needs a look.");
                question_list(ui, &fetched.questions);
                "Add anyway"
            }
            _ => return false,
        };
        ui.add_space(4.);
        let (mut confirm, mut cancel) = (false, false);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            confirm = dialog_button(ui, primary, 120., true, INK).clicked();
            cancel = dialog_button(ui, "Cancel", 88., false, INK).clicked();
        });
        if cancel || ctx.input(|i| i.key_pressed(Key::Escape)) {
            return false;
        }
        if !confirm {
            return true;
        }
        match dialog {
            Dialog::EditLibrary { key, text, quiet } => {
                self.libraries.quiet_edits = *quiet;
                let (key, text) = (key.clone(), std::mem::take(text));
                self.apply_library_edit(&key, text);
            }
            Dialog::RemoveLibrary(dir) => {
                let dir = dir.clone();
                self.remove_library(&dir);
            }
            Dialog::RevertLibrary(dir) => {
                let dir = dir.clone();
                self.revert_library(&dir);
            }
            Dialog::ConfirmDownload(fetched) => {
                let imported = std::mem::take(&mut fetched.imported);
                self.install_download(imported);
            }
            Dialog::ConfirmLibrary { path, .. } => self.read_library(&ctx, path.clone(), true),
            _ => {}
        }
        false
    }

    pub(crate) fn library_name(&self, dir: &str) -> String {
        self.project.library(dir).map_or_else(|| dir.to_owned(), super::Library::label)
    }
}
