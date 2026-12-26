//! The open library: its facts, versions, headers and drawers.
use super::*;
use crate::libraries::catalog::{Entry, prose};

impl App {
    /// Everything about the open library. Returns what the user chose to do.
    pub(super) fn library_details(
        &mut self,
        ui: &mut Ui,
        catalog: Option<&Arc<Catalog>>,
        item: &Item,
    ) -> Option<Action> {
        let mut action: Option<Action> = None;
        let known = catalog.zip(item.entry).map(|(c, e)| (c, e, &c.entries[e]));
        let library = item.dir.as_deref().and_then(|dir| self.project.library(dir)).cloned();
        // A library added by hand describes itself.
        let props = match (&library, known) {
            (Some(l), None) => l
                .files()
                .and_then(|f| f.get("library.properties"))
                .map(|t| engine::properties(t))
                .unwrap_or_default(),
            _ => Default::default(),
        };
        let own = |key: &str| prose(props.get(key).map_or("", |s| s.as_str()));
        let (sentence, paragraph, url) = match known {
            Some((.., e)) => (e.sentence.clone(), e.paragraph.clone(), e.website.clone()),
            None => (own("sentence"), own("paragraph"), own("url")),
        };
        let width = ui.available_width();
        ui.set_width(width);
        ui.spacing_mut().item_spacing = vec2(6., 8.);

        // Many paragraphs repeat the sentence before going on.
        let about = if paragraph.starts_with(&sentence) { paragraph } else { format!("{sentence} {paragraph}") };
        if !about.trim().is_empty() {
            let all = self.catalog.more.contains("about");
            let mut job =
                text::LayoutJob::simple(about.trim().to_owned(), FontId::monospace(12.), BODY_INK, width);
            job.wrap.max_rows = if all { usize::MAX } else { 4 };
            let galley = ui.fonts_mut(|f| f.layout_job(job));
            let cut = galley.elided;
            ui.label(galley);
            if (cut || all) && quiet_link(ui, if all { "Less" } else { "More" }, "", false) {
                self.show_more("about", !all);
            }
        }

        // Board compatibility and retirement warnings stay pinned above controls.
        let board = architecture(self.board());
        if let Some((.., entry)) = known {
            if entry.retired {
                warn_banner(ui, "Arduino has retired this library.");
            }
            if !entry.supports(board) {
                let made = entry.architectures.join(", ");
                warn_banner(ui, &format!("Made for {made}. It may not build for {board}."));
            }
        }

        let inline_project_actions = match known {
            Some((catalog, index, entry)) => {
                self.library_versions(ui, catalog, index, entry, library.as_ref(), &mut action)
            }
            None => false,
        };
        if let Some(l) = &library
            && !inline_project_actions
        {
            ui.horizontal(|ui| {
                self.project_actions(ui, l, &mut action);
            });
        }

        self.library_headers(ui, known, library.as_ref(), &mut action);
        self.library_drawers(ui, known, library.as_ref(), &url, &mut action);
        action
    }

    fn project_actions(&mut self, ui: &mut Ui, l: &Library, action: &mut Option<Action>) {
        let status = l.status();
        let dir = l.dir.clone();
        if quiet_button(ui, "Files", "Show its files in the Files tree").clicked() {
            *action = Some(Box::new(move |app, _| app.show_library_files(&dir)));
        }
        let dir = l.dir.clone();
        if status == Status::Original
            && quiet_button(ui, "Edit", "Keep an editable copy in this project. Other projects are unaffected.")
                .clicked()
        {
            *action = Some(Box::new(move |app, _| app.make_editable(&dir)));
        } else if matches!(status, Status::Edited(n) if n > 0)
            && quiet_button(ui, "Compare", "Compare your copy with the original").clicked()
        {
            *action = Some(Box::new(move |app, _| app.open_compare(&dir, None)));
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let more = overflow_button(ui, "library-more", "More library actions");
            Popup::menu(&more).frame(Frame::menu(ui.style())).width(205.).show(|ui| {
                let dir = l.dir.clone();
                if matches!(status, Status::Edited(n) if n > 0) && item(ui, "Compare with original", "", true, 0.)
                {
                    *action = Some(Box::new(move |app, _| app.open_compare(&dir, None)));
                }
                let dir = l.dir.clone();
                if matches!(status, Status::Edited(_)) && item(ui, "Revert all to original…", "", true, 0.) {
                    *action = Some(Box::new(move |app, _| app.dialog = Some(Dialog::RevertLibrary(dir))));
                }
                if item(ui, "Copy name and version", "", true, 0.) {
                    let label = l.label();
                    ui.ctx().copy_text(label.clone());
                    *action = Some(Box::new(move |app, _| app.notice = format!("Copied {label}")));
                }
                separator(ui);
                let dir = l.dir.clone();
                if item(ui, "Remove from project…", "", true, 0.) {
                    *action = Some(Box::new(move |app, _| app.dialog = Some(Dialog::RemoveLibrary(dir))));
                }
            });
        });
    }

    fn show_more(&mut self, part: &'static str, more: bool) {
        if more {
            self.catalog.more.insert(part);
        } else {
            self.catalog.more.remove(part);
        }
    }

    /// Version selector, action bar and dependency plan. Returns true when project actions
    /// were already placed inline beside the version picker.
    fn library_versions(
        &mut self,
        ui: &mut Ui,
        catalog: &Arc<Catalog>,
        index: usize,
        entry: &Entry,
        library: Option<&Library>,
        action: &mut Option<Action>,
    ) -> bool {
        let release = self.catalog.release.min(entry.releases.len() - 1);
        self.catalog.release = release;
        let version = &entry.releases[release].version;
        let state = self.library_state(&entry.name, version);
        let picks = self.library_picks(catalog, index, release, self.catalog.alone);
        let busy_any = self.catalog.download.is_some();
        let busy_this = self.catalog.download.as_ref().is_some_and(|d| d.name == entry.name);
        let bytes = size(total(catalog, &picks));
        let inline_present = state == State::Present && !busy_any && library.is_some();

        ui.horizontal(|ui| {
            ComboBox::from_id_salt(("library-version", &entry.name))
                .icon(crate::theme::combo_arrow)
                .width(86.)
                .height(300.)
                .selected_text(
                    RichText::new(fit_label(ui.painter(), version, &FontId::monospace(12.), 58.)).color(INK),
                )
                .show_ui(ui, |ui| {
                    for (i, r) in entry.releases.iter().enumerate() {
                        choice_value(ui, &mut self.catalog.release, i, &r.version);
                    }
                });
            if inline_present && let Some(l) = library {
                self.project_actions(ui, l, action);
            } else {
                let label = match &state {
                    _ if busy_this => "Adding…".into(),
                    State::Absent if picks.len() > 1 => format!("Add {} libraries · {bytes}", picks.len()),
                    State::Absent => format!("Add to project · {bytes}"),
                    State::Present => "In this project".into(),
                    State::Restore => format!("Restore original · {bytes}"),
                    State::Other(old) if Version::parse(old) < Version::parse(version) => {
                        format!("Update · {bytes}")
                    }
                    State::Other(_) => format!("Change version · {bytes}"),
                    State::Edited(_) => "Edited in this project".into(),
                };
                let enabled = !busy_any && !matches!(state, State::Present | State::Edited(_));
                let sense = if enabled { Sense::click() } else { Sense::hover() };
                let (rect, res) = ui.allocate_exact_size(vec2(ui.available_width(), 26.), sense);
                res.widget_info(|| WidgetInfo::labeled(WidgetType::Button, enabled, &label));
                let hot = res.hovered() || res.has_focus();
                let (fill, stroke, color) =
                    ChatBtnStyle::Primary.colors(hot, res.is_pointer_button_down_on(), enabled);
                let color = if enabled { color } else { MUTED };
                ui.painter().rect(rect, 2., fill, stroke, StrokeKind::Inside);
                let shown = fit_label(ui.painter(), &label, &FontId::monospace(12.), rect.width() - 12.);
                text(ui.painter(), rect.center(), Align2::CENTER_CENTER, &shown, 12., color);
                let cursor = if enabled { CursorIcon::PointingHand } else { CursorIcon::Default };
                if res.on_hover_cursor(cursor).clicked() && enabled {
                    self.start_download(ui.ctx(), catalog, index, release, self.catalog.alone);
                }
            }
        });
        if let State::Edited(old) = &state {
            warn_banner(
                ui,
                &format!(
                    "Your edited copy is {old}. Revert or remove it before changing versions, so no edits are lost."
                ),
            );
        }
        let present: Vec<_> = self.project.libraries.iter().map(|l| (l.name.clone(), l.version.clone())).collect();
        let plan = catalog.plan(index, release, &present);
        let here: Vec<_> = entry.releases[release]
            .dependencies
            .iter()
            .filter(|d| self.in_project(&d.name).is_some())
            .map(|d| d.name.as_str())
            .collect();
        if matches!(state, State::Absent | State::Other(_)) {
            let needed = self.library_picks(catalog, index, release, false).len() - 1;
            if needed > 0 {
                let label = match needed {
                    1 => "Also add the library it needs".to_owned(),
                    n => format!("Also add the {n} libraries it needs"),
                };
                let mut with = !self.catalog.alone;
                ui.checkbox(&mut with, RichText::new(label).size(11.5).color(MUTED));
                self.catalog.alone = !with;
            }
        }
        if plan.picks.len() > 1 || !here.is_empty() || !plan.notes.is_empty() {
            ui.scope(|ui| {
                ui.spacing_mut().item_spacing.y = 2.;
                fact(ui, "Needs", |ui| {
                    for name in here {
                        pair(ui, name, "✔ added", DIM);
                    }
                    for &(e, r) in &plan.picks[1..] {
                        let e = &catalog.entries[e];
                        pair(ui, &e.name, &e.releases[r].version, VERSION);
                    }
                    for note in &plan.notes {
                        ui.add(Label::new(RichText::new(format!("{note}.")).size(11.5).color(DIM)).wrap());
                    }
                });
            });
        }
        inline_present
    }

    /// All headers shown as calm `#include` snippet bars with Insert (installed) or Copy (catalog).
    fn library_headers(
        &mut self,
        ui: &mut Ui,
        known: Option<(&Arc<Catalog>, usize, &Entry)>,
        library: Option<&Library>,
        action: &mut Option<Action>,
    ) {
        let headers = library.map(Library::headers).or(known.map(|k| k.2.includes.clone())).unwrap_or_default();
        if headers.is_empty() {
            return;
        }
        let main = self.project.main();
        let sketch = self.project.files.get(&main).map_or("", String::as_str);
        ui.scope(|ui| {
            ui.spacing_mut().item_spacing.y = 4.;
            for header in &headers {
                let in_sketch = library.is_some() && libraries::includes(sketch, header);
                let copied = self.catalog.copied.as_deref() == Some(header.as_str());
                match include_snippet(ui, header, library.is_some(), in_sketch, copied) {
                    IncludeAction::Insert => {
                        let header = header.clone();
                        *action = Some(Box::new(move |app, _| app.insert_include(&header)));
                    }
                    IncludeAction::Copy => {
                        let snippet = format!("#include <{header}>");
                        ui.ctx().copy_text(snippet.clone());
                        self.catalog.copied = Some(header.clone());
                        self.notice = format!("Copied {snippet}");
                    }
                    IncludeAction::None => {}
                }
            }
        });
    }

    /// Collapsible Examples and Details drawers so secondary metadata stays calm until needed.
    fn library_drawers(
        &mut self,
        ui: &mut Ui,
        known: Option<(&Arc<Catalog>, usize, &Entry)>,
        library: Option<&Library>,
        url: &str,
        action: &mut Option<Action>,
    ) {
        ui.scope(|ui| {
            ui.spacing_mut().item_spacing.y = 2.;
            if let Some(l) = library {
                let examples = l.examples();
                if !examples.is_empty() {
                    let open = self.catalog.more.contains("examples");
                    let summary = if examples.len() == 1 {
                        "1 sketch".into()
                    } else {
                        format!("{} sketches", examples.len())
                    };
                    if drawer_header(ui, "Examples", &summary, open) {
                        self.show_more("examples", !open);
                    }
                    if open {
                        const SHOW: usize = 12;
                        let all = self.catalog.more.contains("examples-all");
                        let mut toggle = false;
                        ui.indent("examples-list", |ui| {
                            ui.spacing_mut().item_spacing.y = 1.;
                            for (name, path) in examples.iter().take(if all { usize::MAX } else { SHOW }) {
                                if example_row(ui, name) {
                                    let (dir, path) = (l.dir.clone(), path.clone());
                                    *action = Some(Box::new(move |app, _| app.open_library_file(&dir, &path)));
                                }
                            }
                            if examples.len() > SHOW {
                                let label = if all {
                                    "Show fewer".into()
                                } else {
                                    format!("Show all {} examples", examples.len())
                                };
                                toggle = quiet_link(ui, &label, "", false);
                            }
                        });
                        if toggle {
                            self.show_more("examples-all", !all);
                        }
                    }
                }
            }

            let board = architecture(self.board());
            let short_url = website(url);
            let details_summary = if let Some((.., entry)) = known {
                let mut parts = Vec::new();
                if !entry.supports(board) {
                    parts.push(format!("{} only", entry.architectures.join(", ")));
                } else if entry.architectures.is_empty() || entry.architectures.iter().any(|a| a == "*") {
                    parts.push("All boards".into());
                } else {
                    parts.push(board.to_owned());
                }
                if entry.dependents > 0 {
                    parts.push(if entry.dependents == 1 {
                        "1 lib".into()
                    } else {
                        format!("{} libs", entry.dependents)
                    });
                }
                if !entry.license.is_empty() {
                    parts.push(entry.license.clone());
                }
                parts.join(" · ")
            } else if self.catalog.data.is_some() {
                "Not in Arduino’s catalog".into()
            } else {
                String::new()
            };

            let has_details = known.is_some() || short_url.is_some() || self.catalog.data.is_some();
            if has_details {
                let open = self.catalog.more.contains("details");
                if drawer_header(ui, "Details", &details_summary, open) {
                    self.show_more("details", !open);
                }
                if open {
                    ui.indent("details-list", |ui| {
                        ui.spacing_mut().item_spacing.y = 2.;
                        if let Some((.., entry)) = known {
                            fact(ui, "Board", |ui| {
                                let text = if !entry.supports(board) {
                                    format!("Made for {}", entry.architectures.join(", "))
                                } else if entry.architectures.is_empty()
                                    || entry.architectures.iter().any(|a| a == "*")
                                {
                                    "✔ All boards".into()
                                } else {
                                    format!("✔ {board}")
                                };
                                pair(ui, &text, "", DIM);
                            });
                            match entry.dependents {
                                0 => {}
                                1 => fact(ui, "Used by", |ui| pair(ui, "1 library", "", DIM)),
                                n => fact(ui, "Used by", |ui| pair(ui, &format!("{n} libraries"), "", DIM)),
                            }
                            if !entry.license.is_empty() {
                                fact(ui, "License", |ui| pair(ui, &entry.license, "", DIM));
                            }
                        } else if self.catalog.data.is_some() {
                            fact(ui, "Source", |ui| pair(ui, "Not in Arduino’s catalog", "", DIM));
                        }
                        if let Some(short) = short_url {
                            fact(ui, "Website", |ui| {
                                if quiet_link(ui, short, &format!("Open {url} in your browser"), true) {
                                    ui.ctx().open_url(OpenUrl::new_tab(url));
                                }
                            });
                        }
                    });
                }
            }
        });
    }

    /// Add an include line to the main sketch.
    fn insert_include(&mut self, header: &str) {
        let main = self.project.main();
        let Some(code) = self.project.files.get_mut(&main) else { return };
        *code = libraries::with_include(code, header);
        self.notice = format!("Added #include <{header}> to {main}");
        self.edited();
    }
}
