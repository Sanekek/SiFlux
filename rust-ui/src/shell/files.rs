//! File tree, tabs and file selection.
use super::{
    tree::{
        Look, NAME_INK, ROW, Row, add_rows, clicked_again, file_icon, name_of, paint_name, paint_row, path_hint,
    },
    *,
};
use crate::project::CIRCUIT;

pub(super) struct FileSelection {
    pub(super) active: String,
    anchor: String,
    pub(super) names: std::collections::BTreeSet<String>,
}

impl FileSelection {
    pub(super) fn change(&mut self, rows: &[&str], index: usize, modifiers: Modifiers) {
        let key = rows[index];
        if modifiers.shift {
            let start = rows.iter().position(|&row| row == self.anchor).unwrap_or(index);
            if !modifiers.ctrl {
                self.names.clear();
            }
            self.names.extend(rows[start.min(index)..=start.max(index)].iter().map(|&row| row.to_owned()));
        } else {
            self.anchor = key.into();
            if !self.names.remove(key) {
                self.names.insert(key.into());
            }
        }
    }
}

/// Returns the tab without its button, and whether that closes it. The name of a `passing` tab is slanted.
pub(super) fn file_tab(
    ui: &mut Ui,
    rect: Rect,
    key: &str,
    name: &str,
    selected: bool,
    passing: bool,
) -> (Response, bool) {
    let id = Id::new(("file-tab", key));
    let mut label = rect;
    label.max.x -= 28.;
    let button = Rect::from_min_max(label.right_top(), rect.max);
    let open = ui.interact(label, id, Sense::click());
    let close = ui.interact(button, id.with("close"), Sense::click()).on_hover_text("Close tab");
    let hot = open.hovered() || open.has_focus() || close.hovered() || close.has_focus();
    let p = ui.painter();
    if selected || hot {
        p.rect_filled(rect, 0., if selected { rgb(0x292a2d) } else { rgb(0x212225) });
    }
    if selected {
        p.hline(rect.left() + 12. ..=rect.right() - 10., rect.bottom() - 1., Stroke::new(2_f32, rgb(0xd6d8db)));
    }
    let color = if selected || hot { Color32::WHITE } else { MUTED };
    let format = TextFormat { italics: passing, ..TextFormat::simple(FontId::monospace(13.), color) };
    let name = p.layout_job(text::LayoutJob::single_section(name.into(), format));
    p.galley(label.left_center() + vec2(12., -name.size().y / 2.), name, color);
    if selected || hot {
        let c = button.center() - vec2(4., 0.);
        let highlight = close.hovered() || close.has_focus();
        if highlight {
            p.rect(Rect::from_center_size(c, Vec2::splat(20.)), 2., BORDER, BUTTON_BORDER, StrokeKind::Inside);
        }
        for d in [vec2(4., 4.), vec2(4., -4.)] {
            p.line_segment([c - d, c + d], Stroke::new(1.4_f32, if highlight { INK } else { MUTED }));
        }
    }
    (open, close.clicked())
}

impl App {
    pub(super) fn file_paths(book: &crate::Book, project: &str, names: &[&str]) -> crate::Result<String> {
        let dir = book.location()?.join(project);
        let paths = names
            .iter()
            .map(|name| dir.join(name).into_os_string().into_string())
            .collect::<Result<Vec<_>, _>>()
            .map_err(|_| "Cannot copy a non-UTF-8 path as text")?;
        Ok(paths.join("\n"))
    }
    pub(super) fn files(&mut self, ui: &mut Ui) {
        let p = ui.painter().clone();
        let list = ui.max_rect();
        p.rect_filled(list, 0., FIELD);
        let root = Rect::from_min_size(list.min, vec2(list.width(), ROW));
        let look = self.look();
        let rows = if self.panes.layout.collapsed { Vec::new() } else { self.file_rows() };
        let libraries_height = if self.panes.layout.collapsed { 0. } else { self.library_height() };
        // Long lists of files and libraries scroll in their own half.
        let room = (list.bottom() - root.bottom()).max(0.);
        let files_height = (ROW * rows.len() as f32).min(room - libraries_height.min(room / 2.));
        let files = Rect::from_min_size(root.left_bottom(), vec2(root.width(), files_height));
        let libraries =
            Rect::from_min_size(files.left_bottom(), vec2(list.width(), libraries_height)).intersect(list);
        let blank = Rect::from_min_max(pos2(list.left(), libraries.bottom()), list.max);
        let mut folder = ui.interact(root, ui.id().with("root"), Sense::click());
        let place = paint_row(&p, root, "", &look, &folder, false, INK);
        paint_fold(&p, place.arrow, !self.panes.layout.collapsed, MUTED);
        folder_icon(&p, place.icon, !self.panes.layout.collapsed);
        paint_name(&p, place.name, root.right() - 10., &self.project.name, place.ink);
        let mut toggle = folder.clicked();
        folder = folder.on_hover_ui(|ui| path_hint(ui, &self.place_of("")));
        if blank.is_positive() {
            folder = folder.union(ui.interact(blank, ui.id().with("blank"), Sense::click()));
        }
        folder.context_menu(|ui| {
            ui.set_width(160.);
            let label = if self.panes.layout.collapsed { "Expand" } else { "Collapse" };
            toggle |= item(ui, label, "", true, 0.);
            self.paste_item(ui, None);
            if item(ui, "New file…", "", true, 0.) {
                self.dialog = Some(Dialog::new_file());
            }
        });
        if folder.context_menu_opened() {
            self.panes.menu = Some(String::new());
        }
        if toggle {
            self.panes.layout.collapsed = !self.panes.layout.collapsed;
        }
        if !rows.is_empty() {
            self.file_list(ui, files, &rows, &look);
            if libraries.is_positive() {
                self.library_tree(ui, libraries, &look);
            }
        }
        // The rows above were painted before the menu opened or closed.
        if look.menu != self.panes.menu {
            ui.ctx().request_repaint();
        }
    }

    /// The main file, then folders and other files, then the circuit.
    fn file_rows(&self) -> Vec<Row> {
        let main = self.project.main();
        let files = self.project.listed_files().map(|(name, _)| name.as_str());
        let files: Vec<_> = files.filter(|&name| name != main).collect();
        let mut rows = vec![Row { path: main, folder: false }];
        add_rows(&mut rows, &files, "", &self.panes.folded);
        rows.extend(self.project.graph.as_ref().map(|_| Row { path: CIRCUIT.into(), folder: false }));
        rows
    }

    /// The file goes into `folder`, or to where it came from.
    fn paste_item(&mut self, ui: &mut Ui, folder: Option<&str>) {
        if let Some(file) = &self.file_clipboard
            && item(ui, "Paste As…", "", true, 0.)
        {
            self.dialog = Some(file.paste(&self.project, folder));
        }
    }

    fn copy_paths(&mut self, ui: &Ui, names: &[&str]) {
        match Self::file_paths(&self.book, &self.project.name, names) {
            Ok(paths) => ui.ctx().copy_text(paths),
            Err(e) => self.notice = e.to_string(),
        }
    }

    fn file_list(&mut self, ui: &mut Ui, area: Rect, rows: &[Row], look: &Look) {
        let main = self.project.main();
        let current = self.open_row().to_owned();
        let keys: Vec<_> = rows.iter().filter(|row| !row.folder).map(|row| row.path.as_str()).collect();
        let modifiers = ui.input(|input| input.modifiers);
        let id = ui.id();
        let mut inner = pane(ui, area, "file-rows");
        ScrollArea::vertical().auto_shrink([false, true]).show(&mut inner, |ui| {
            ui.spacing_mut().item_spacing = Vec2::ZERO;
            for row in rows {
                let key = row.path.as_str();
                let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::hover());
                let res = ui.interact(rect, id.with(key), Sense::click());
                let p = ui.painter().clone();
                if row.folder {
                    let open = !self.panes.folded.contains(key);
                    let place = paint_row(&p, rect, key, look, &res, false, INK);
                    paint_fold(&p, place.arrow, open, MUTED);
                    folder_icon(&p, place.icon, open);
                    paint_name(&p, place.name, rect.right() - 10., name_of(key), place.ink);
                    self.folder_row(res, key, open);
                    continue;
                }
                let active = self.panes.selection.as_ref().map_or(key == current, |s| s.names.contains(key));
                let place = paint_row(&p, rect, key, look, &res, active, NAME_INK);
                if !self.ai_disabled && key == "AGENTS.md" {
                    agent_icon(&p, place.icon);
                } else {
                    file_icon(&p, place.icon, if key == main { rgb(0xa7cde7) } else { INK });
                }
                paint_name(&p, place.name, rect.right() - 10., name_of(key), place.ink);
                let res = res.on_hover_ui(|ui| path_hint(ui, &self.place_of(key)));
                res.context_menu(|ui| self.row_menu(ui, key, &keys, active));
                if res.context_menu_opened() {
                    self.panes.menu = Some(key.into());
                }
                if res.clicked() && (modifiers.ctrl || modifiers.shift) {
                    let selection = self.panes.selection.get_or_insert_with(|| FileSelection {
                        active: current.clone(),
                        anchor: current.clone(),
                        names: keys.iter().filter(|&&row| row == current).map(|&row| row.into()).collect(),
                    });
                    let index = keys.iter().position(|&row| row == key).unwrap_or_default();
                    selection.change(&keys, index, modifiers);
                    ui.ctx().request_repaint();
                } else if res.clicked() {
                    self.open_file(key);
                    // Two quick clicks can be on two files.
                    if clicked_again(&res) && key == current {
                        self.panes.keep_tab(key);
                    }
                }
            }
        });
    }

    fn open_file(&mut self, key: &str) {
        self.panes.clear_selection();
        self.wiring = key == CIRCUIT;
        if !self.wiring {
            self.panes.visit(key);
            self.active = key.into();
        }
    }

    fn folder_row(&mut self, res: Response, path: &str, open: bool) {
        let res = res.on_hover_ui(|ui| path_hint(ui, &self.place_of(path)));
        let mut toggle = res.clicked();
        res.context_menu(|ui| {
            ui.set_width(160.);
            toggle |= item(ui, if open { "Collapse" } else { "Expand" }, "", true, 0.);
            separator(ui);
            self.paste_item(ui, Some(path));
            if item(ui, "Copy Path", "", self.saved, 0.) {
                self.copy_paths(ui, &[path]);
            }
            if item(ui, "Copy Relative Path", "", true, 0.) {
                ui.ctx().copy_text(path.into());
            }
            if item(ui, "New file…", "", true, 0.) {
                self.dialog = Some(Dialog::new_file_in(&format!("{path}/")));
            }
        });
        if res.context_menu_opened() {
            self.panes.menu = Some(path.into());
        }
        if toggle {
            // Files that nobody sees must not stay selected.
            self.panes.clear_selection();
            self.panes.toggle_folder(path);
        }
    }

    fn row_menu(&mut self, ui: &mut Ui, key: &str, keys: &[&str], active: bool) {
        ui.set_width(160.);
        if item(ui, "Open", "", true, 0.) {
            self.open_file(key);
            self.panes.keep_tab(key);
        }
        let group = self.panes.selection.as_ref().filter(|s| active && s.names.len() > 1);
        let names = group.map_or_else(
            || vec![key],
            |group| keys.iter().copied().filter(|k| group.names.contains(*k)).collect(),
        );
        let single = group.is_none();
        let source = single && self.project.is_free(key);
        separator(ui);
        if item(ui, "Cut", "", source, 0.) {
            self.file_clipboard = Some(FileClipboard::Cut(key.into()));
            self.notice = format!("Cut {key}. Choose Paste As… to move it.");
        }
        if item(ui, "Copy", "", single, 0.) {
            let text = if let Some(text) = self.project.files.get(key) {
                text.clone()
            } else {
                self.project.graph.as_ref().map(ToString::to_string).unwrap_or_default()
            };
            ui.ctx().copy_text(text.clone());
            self.file_clipboard = source.then(|| FileClipboard::Copy(key.into(), text));
            self.notice = format!("Copied {key}");
        }
        self.paste_item(ui, None);
        separator(ui);
        if item(ui, "Copy Path", "", self.saved, 0.) {
            self.copy_paths(ui, &names);
        }
        if item(ui, "Copy Relative Path", "", true, 0.) {
            ui.ctx().copy_text(names.join("\n"));
        }
        if item(ui, "New file…", "", true, 0.) {
            self.dialog = Some(Dialog::new_file());
        }
        if source {
            separator(ui);
            if item(ui, "Rename…", "", true, 0.) {
                self.dialog = Some(Dialog::rename_file(key));
            }
            if item(ui, "Delete", "", true, 0.) {
                self.remove_file(key);
            }
        }
    }
}
