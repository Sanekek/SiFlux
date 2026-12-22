//! File tree, tabs and file selection.
use super::*;

pub(super) struct FileSelection {
    active: String,
    anchor: String,
    names: std::collections::BTreeSet<String>,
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

pub(super) fn file_tab(ui: &mut Ui, rect: Rect, name: &str, selected: bool) -> (bool, bool) {
    let id = Id::new(("file-tab", name));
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
    text(
        p,
        label.left_center() + vec2(12., 0.),
        Align2::LEFT_CENTER,
        name,
        13.,
        if selected || hot { Color32::WHITE } else { MUTED },
    );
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
    (open.clicked(), close.clicked())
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
        let r = ui.max_rect();
        let p = ui.painter().clone();
        let list = Rect::from_min_max(r.min, r.max - vec2(0., 30.));
        p.rect_filled(list, 0., FIELD);
        let root = Rect::from_min_size(list.min, vec2(list.width(), 30.));
        let rows = if self.panes.layout.collapsed {
            0
        } else {
            self.project.listed_files().count() + usize::from(self.project.graph.is_some())
        };
        let mut folder = ui.interact(root, ui.id().with("root"), Sense::click());
        let libraries_height = if self.panes.layout.collapsed { 0. } else { self.library_height() };
        // Long lists of files and libraries scroll in their own half.
        let room = (list.bottom() - root.bottom()).max(0.);
        let files_height = (root.height() * rows as f32).min(room - libraries_height.min(room / 2.));
        let libraries_top = root.bottom() + files_height;
        let libraries = Rect::from_min_max(
            pos2(list.left(), libraries_top),
            pos2(list.right(), (libraries_top + libraries_height).min(list.bottom())),
        );
        let blank = Rect::from_min_max(pos2(list.left(), libraries.bottom()), list.max);
        let mut toggle = folder.clicked();
        if blank.is_positive() {
            folder = folder.union(ui.interact(blank, ui.id().with("blank"), Sense::click()));
        }
        let paste = |ui: &mut Ui, clipboard: &Option<FileClipboard>, dialog: &mut Option<Dialog>| {
            if let Some(file) = clipboard
                && item(ui, "Paste As…", "", true, 0.)
            {
                *dialog = Some(file.paste());
            }
        };
        folder.context_menu(|ui| {
            ui.set_width(160.);
            let label = if self.panes.layout.collapsed { "Expand" } else { "Collapse" };
            toggle |= item(ui, label, "", true, 0.);
            paste(ui, &self.file_clipboard, &mut self.dialog);
            if item(ui, "New file…", "", true, 0.) {
                self.dialog = Some(Dialog::new_file());
            }
        });
        if toggle {
            self.panes.layout.collapsed = !self.panes.layout.collapsed;
        }
        let start = root.left_center();
        let direction = if self.panes.layout.collapsed { vec2(4., 0.) } else { vec2(0., 4.) };
        let a = start + vec2(8., 0.);
        p.add(Shape::convex_polygon(
            vec![
                a + direction * 0.5,
                a - direction * 0.5 + direction.rot90(),
                a - direction * 0.5 - direction.rot90(),
            ],
            MUTED,
            Stroke::NONE,
        ));
        folder_icon(&p, start + vec2(32., 0.), !self.panes.layout.collapsed);
        text(&p, start + vec2(46., 0.), Align2::LEFT_CENTER, &self.project.name, 13., INK);
        if !self.panes.layout.collapsed {
            let main = self.project.main();
            let files = self.project.listed_files().map(|(name, _)| name.as_str());
            let current = if self.wiring { "circuit.json" } else { self.active.as_str() };
            if self.panes.selection.as_ref().is_some_and(|s| s.active != current) {
                self.panes.clear_selection();
            }
            let keys: Vec<_> = std::iter::once(main.as_str())
                .chain(files.filter(|&name| name != main))
                .chain(self.project.graph.as_ref().map(|_| "circuit.json"))
                .collect();
            let modifiers = ui.input(|input| input.modifiers);
            let mut target = None;
            let id = ui.id();
            let area = Rect::from_min_size(root.left_bottom(), vec2(root.width(), files_height));
            let mut inner = pane(ui, area, "file-rows");
            ScrollArea::vertical().auto_shrink([false, true]).show(&mut inner, |ui| {
                ui.spacing_mut().item_spacing = Vec2::ZERO;
                for (i, &key) in keys.iter().enumerate() {
                    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 30.), Sense::hover());
                    let res = ui.interact(row, id.with(key), Sense::click());
                    let p = ui.painter().clone();
                    let selection = self.panes.selection.as_ref();
                    let active = selection.map_or(key == current, |s| s.names.contains(key));
                    if active || res.hovered() || res.context_menu_opened() {
                        p.rect_filled(row, 0., if active { rgb(0x303236) } else { rgb(0x242629) });
                    }
                    if !self.ai_disabled && key == "AGENTS.md" {
                        agent_icon(&p, row.left_center() + vec2(48.5, 0.));
                    } else {
                        let at = row.left_center() + vec2(44., -6.);
                        p.add(Shape::line(
                            vec![
                                at,
                                at + vec2(5., 0.),
                                at + vec2(9., 4.),
                                at + vec2(9., 12.),
                                at + vec2(0., 12.),
                                at,
                            ],
                            Stroke::new(1.2_f32, if key == main { rgb(0xa7cde7) } else { INK }),
                        ));
                    }
                    text(
                        &p,
                        row.left_center() + vec2(62., 0.),
                        Align2::LEFT_CENTER,
                        key,
                        13.,
                        if active { Color32::WHITE } else { rgb(0xc7c9cc) },
                    );
                    let mut open = false;
                    res.context_menu(|ui| {
                        ui.set_width(160.);
                        open |= item(ui, "Open", "", true, 0.);
                        let group = selection.filter(|s| active && s.names.len() > 1);
                        let names = group.map_or_else(
                            || vec![key],
                            |group| keys.iter().copied().filter(|k| group.names.contains(*k)).collect(),
                        );
                        let source = group.is_none() && self.project.is_free(key);
                        separator(ui);
                        if item(ui, "Cut", "", source, 0.) {
                            self.file_clipboard = Some(FileClipboard::Cut(key.into()));
                            self.notice = format!("Cut {key}. Choose Paste As… to move it.");
                        }
                        if item(ui, "Copy", "", group.is_none(), 0.) {
                            let text = if let Some(text) = self.project.files.get(key) {
                                text.clone()
                            } else {
                                self.project.graph.as_ref().map(ToString::to_string).unwrap_or_default()
                            };
                            ui.ctx().copy_text(text.clone());
                            self.file_clipboard = source.then(|| FileClipboard::Copy(key.into(), text));
                            self.notice = format!("Copied {key}");
                        }
                        paste(ui, &self.file_clipboard, &mut self.dialog);
                        separator(ui);
                        if item(ui, "Copy Path", "", self.saved, 0.) {
                            match Self::file_paths(&self.book, &self.project.name, &names) {
                                Ok(paths) => ui.ctx().copy_text(paths),
                                Err(e) => self.notice = e.to_string(),
                            }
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
                            if item(ui, "Delete…", "", true, 0.) {
                                self.dialog = Some(Dialog::Delete(key.into()));
                            }
                        }
                    });
                    if open || res.clicked() {
                        target = Some((i, open));
                    }
                }
            });
            if let Some((index, menu_open)) = target {
                if !menu_open && (modifiers.ctrl || modifiers.shift) {
                    let selection = self.panes.selection.get_or_insert_with(|| FileSelection {
                        active: current.into(),
                        anchor: current.into(),
                        names: keys.iter().filter(|&&row| row == current).map(|&row| row.into()).collect(),
                    });
                    selection.change(&keys, index, modifiers);
                    ui.ctx().request_repaint();
                } else {
                    let key = keys[index];
                    self.panes.clear_selection();
                    self.wiring = key == "circuit.json";
                    if !self.wiring {
                        self.active = key.into();
                    }
                }
            }
            if libraries.is_positive() {
                self.library_tree(ui, libraries);
            }
        }
        if flat(ui, Rect::from_min_max(list.left_bottom(), r.max).shrink(3.), "+ New file", false).clicked() {
            self.dialog = Some(Dialog::new_file())
        }
    }
}
