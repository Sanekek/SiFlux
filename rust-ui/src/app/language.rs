//! The code helper: what it is told about the project, what it is asked, and what it answers.
use crate::{
    App,
    editor::{Ask, page::Problem, text::Splice, text::word},
    libraries::split_key,
};
use eframe::egui::Context;
use embedded_lab::desktop::{
    Board,
    language::{self, Answer, Edits, Fix, Helper, News, Question, State},
};
use std::{collections::BTreeMap, path::PathBuf, sync::Arc};

/// What the window knows about the helper.
pub struct Link {
    /// The tool folder, once clangd is in it.
    pub tools: Option<PathBuf>,
    pub enabled: bool,
    pub state: Option<State>,
    helper: Option<Helper>,
    /// The number of the project that was sent last.
    version: u64,
    /// The first number of the project that is open. What is older belongs to another one.
    first: u64,
    /// What was sent last: the revision, the board, the tab and the session of the editor.
    sent: Option<(u64, Board, String, u64)>,
    asked: BTreeMap<u64, Asked>,
    last: u64,
}

struct Asked {
    tab: String,
    ask: Ask,
}

impl Default for Link {
    fn default() -> Self {
        Self {
            tools: None,
            enabled: true,
            state: None,
            helper: None,
            version: 0,
            first: 0,
            sent: None,
            asked: BTreeMap::new(),
            last: 0,
        }
    }
}

impl Link {
    pub fn is_ready(&self) -> bool {
        self.state == Some(State::Ready)
    }
    /// End it. It starts again when it is needed.
    pub fn stop(&mut self) {
        (self.helper, self.state, self.sent) = (None, None, None);
        self.asked.clear();
    }
    /// What the status line says about it.
    pub fn status(&self) -> Option<&'static str> {
        match self.state {
            Some(State::Starting) => Some("Reading code…"),
            Some(State::Stopped(_)) => Some("Code helper off"),
            _ => None,
        }
    }
    /// Why it cannot help now.
    fn absence(&self) -> Option<String> {
        if !self.enabled {
            Some("Turn on the code helper in Edit → Preferences for this.".into())
        } else if self.tools.is_none() {
            Some("Add the code helper in Tools → Compiler setup for this.".into())
        } else if let Some(State::Stopped(why)) = &self.state {
            Some(why.clone())
        } else {
            None
        }
    }
}

impl App {
    /// Tell the helper what has changed and pass on what the editor asks.
    pub(crate) fn tell_helper(&mut self, ctx: &Context) {
        if self.language.absence().is_some() {
            let is_off = !self.language.enabled || self.language.tools.is_none();
            if is_off && self.language.helper.is_some() {
                self.language.stop();
                self.forget_problems();
            }
            for ask in std::mem::take(&mut self.editor.asks) {
                if !matches!(ask, Ask::Complete { .. } | Ask::Signature { .. } | Ask::Hover { .. }) {
                    self.editor.notice = self.language.absence().unwrap_or_default();
                }
            }
            // Another board may have what it needs.
            if self.language.sent.as_ref().is_none_or(|(_, board, ..)| *board == self.board()) {
                return;
            }
        }
        // Wiring needs no help, so nothing starts until there is code to see.
        let is_code = self.code_shown() && crate::editor::syntax::is_code(&self.active);
        if self.language.helper.is_none() {
            let Some(tools) = self.language.tools.as_ref().filter(|_| is_code) else { return };
            let ctx = ctx.clone();
            self.language.helper = Some(Helper::start(tools, move || ctx.request_repaint()));
        }
        let project = self.code_to_read();
        let questions = self.questions();
        if let Some(helper) = &self.language.helper {
            if let Some(project) = project {
                helper.show(project);
            }
            for (id, question) in questions {
                helper.ask(id, question);
            }
        }
    }

    /// The project, if it changed since the last time.
    pub(crate) fn code_to_read(&mut self) -> Option<language::Project> {
        let now = (self.libraries.revision, self.board(), self.active.clone(), self.editor.session);
        if self.language.sent.as_ref() == Some(&now) {
            return None;
        }
        self.language.version += 1;
        if self.language.sent.as_ref().is_none_or(|(.., session)| *session != now.3) {
            self.language.first = self.language.version;
        }
        self.language.sent = Some(now);
        let files = self.project.firmware().map(|(name, text)| (name.clone(), Arc::new(text.clone())));
        let libraries = self.project.libraries.iter();
        Some(language::Project {
            version: self.language.version,
            board: Some(self.board()),
            main: self.project.main(),
            files: files.collect(),
            libraries: libraries.filter_map(|l| Some((l.dir.clone(), l.files()?.clone()))).collect(),
            shown: Some(self.active.clone()),
        })
    }

    #[cfg(test)]
    pub(crate) fn code_version(&self) -> u64 {
        self.language.version
    }

    /// What the editor wants to know, for the helper.
    pub(crate) fn questions(&mut self) -> Vec<(u64, Question)> {
        let mut out = Vec::new();
        for ask in std::mem::take(&mut self.editor.asks) {
            let (at, kind) = match &ask {
                Ask::Complete { at, .. } => (*at, language::Ask::Complete),
                Ask::Signature { at } => (*at, language::Ask::Signature),
                Ask::Hover { at } => (*at, language::Ask::Hover),
                Ask::Define { at } => (*at, language::Ask::Define),
                Ask::Uses { at } => (*at, language::Ask::Uses),
                Ask::Rename { at, name } => (*at, language::Ask::Rename(name.clone())),
                Ask::Fix { at } => (*at, language::Ask::Fix),
                Ask::Format => {
                    let text = self.project.text(&self.active).map_or("", String::as_str);
                    let (width, tabs) = crate::editor::indentation(text, self.editor.tab_width);
                    (0, language::Ask::Format { width, tabs })
                }
            };
            if matches!(ask, Ask::Uses { .. } | Ask::Rename { .. }) {
                self.editor.notice = "Reading the files with this name…".into();
            }
            self.language.last += 1;
            let tab = self.active.clone();
            out.push((self.language.last, Question { file: tab.clone(), at, ask: kind }));
            // Only the last question of a kind is answered in full.
            let same = |old: &Asked| std::mem::discriminant(&old.ask) == std::mem::discriminant(&ask);
            self.language.asked.retain(|_, old| !same(old));
            self.language.asked.insert(self.language.last, Asked { tab, ask });
        }
        out
    }

    /// Take over everything that the helper has said since the last time.
    pub(crate) fn hear_helper(&mut self) {
        let news: Vec<_> = self.language.helper.iter().flat_map(Helper::news).collect();
        for news in news {
            self.heard(news);
        }
        if let Some(fix) = self.editor.chosen.take() {
            self.apply_fix(&fix);
        }
    }

    fn forget_problems(&mut self) {
        for (_, page) in self.editor.pages() {
            page.problems.retain(|problem| problem.build);
        }
    }

    pub(crate) fn heard(&mut self, news: News) {
        match news {
            News::State(state) => {
                if let State::Stopped(why) = &state {
                    self.notice = format!("The code helper is off. {why}");
                    self.forget_problems();
                }
                self.language.state = Some(state);
            }
            News::Problems { version, file, text, problems } => {
                let Some(now) = self.project.text(&file).filter(|_| version >= self.language.first) else {
                    return;
                };
                let problems = problems.into_iter().map(|p| Problem {
                    range: p.range,
                    severity: p.severity,
                    message: p.message,
                    fix: p.fix,
                    build: false,
                });
                self.editor.page(&file, now).checked(&text, problems.collect());
            }
            News::Answer { id, version, answer } => {
                let Some(asked) = self.language.asked.remove(&id) else { return };
                // Places only fit the text that they were asked for.
                let current = version == self.language.version
                    && self.language.sent.as_ref().is_some_and(|sent| sent.0 == self.libraries.revision);
                self.answered(asked, answer, current);
            }
        }
    }

    fn answered(&mut self, asked: Asked, answer: Answer, current: bool) {
        let shown = asked.tab == self.active && self.code_shown();
        let quiet = matches!(asked.ask, Ask::Complete { .. } | Ask::Signature { .. } | Ask::Hover { .. });
        if !quiet {
            self.editor.notice.clear();
        }
        match (asked.ask, answer) {
            (Ask::Complete { start, .. }, Answer::Items(items, complete)) if shown => {
                self.editor.found(&asked.tab, start, items, complete);
            }
            (Ask::Signature { .. }, Answer::Signature(signature)) if shown => {
                self.editor.assist.set_signature(signature);
            }
            (Ask::Hover { at }, Answer::Hover(about)) if shown => {
                let resting = self.editor.assist.resting.as_ref().map(|(range, ..)| range.clone());
                self.editor.assist.hover = resting.filter(|range| range.contains(&at)).zip(about);
            }
            (Ask::Define { .. } | Ask::Uses { .. } | Ask::Rename { .. } | Ask::Format | Ask::Fix { .. }, _)
                if !current =>
            {
                self.notice = "The code changed. Try again.".into();
            }
            (Ask::Define { at }, Answer::Places(places)) => match places.as_slice() {
                [] => self.notice = "This name has no definition here.".into(),
                [place] => {
                    self.trail.leave(&asked.tab, at);
                    self.open_range(place.file.clone(), place.range.clone());
                }
                _ => self.show_places(&asked.tab, at, &places),
            },
            (Ask::Define { at }, Answer::Outside(file)) => {
                let text = self.project.text(&asked.tab).map_or("", String::as_str);
                self.notice = format!("{} comes with the board, from {file}.", &text[word(text, at)]);
            }
            (Ask::Uses { at }, Answer::Places(places)) => {
                if places.is_empty() {
                    self.notice = "This name is not used in the project.".into();
                } else {
                    self.show_places(&asked.tab, at, &places);
                }
            }
            (Ask::Rename { name, .. }, Answer::Edits(edits)) => {
                let files = edits.len();
                if let Some(count) = self.apply_edits(edits) {
                    let files = if files == 1 { "1 file".into() } else { format!("{files} files") };
                    let places = if count == 1 { "1 place".into() } else { format!("{count} places") };
                    self.did(format!("Renamed to {name} in {places} in {files}"));
                }
            }
            (Ask::Format, Answer::Edits(edits)) => {
                if let Some(count) = self.apply_edits(edits) {
                    self.did(if count == 0 { "The layout is fine already" } else { "Formatted" }.into());
                }
            }
            (Ask::Fix { at }, Answer::Fixes(mut fixes)) => match fixes.len() {
                0 => self.notice = "No fix is known for this line.".into(),
                1 => {
                    if let Some(fix) = fixes.pop() {
                        self.apply_fix(&fix);
                    }
                }
                _ => self.editor.assist.offer(at, fixes),
            },
            (_, Answer::Failed(why)) if !quiet && !why.is_empty() => self.notice = why,
            _ => {}
        }
    }

    fn show_places(&mut self, tab: &str, at: usize, places: &[language::Place]) {
        let text = self.project.text(tab).map_or("", String::as_str);
        let name = text[word(text, at)].to_owned();
        let places: Vec<_> = places.iter().map(|place| (place.file.clone(), place.range.clone())).collect();
        self.trail.leave(tab, at);
        self.editor.search.show_uses(&self.project, &self.active, &name, &places);
    }

    fn apply_fix(&mut self, fix: &Fix) {
        if self.apply_edits(fix.edits.clone()).is_some() {
            self.did(format!("Done: {}", fix.title));
        }
    }

    /// Says what the edits did, unless they made a library editable. That matters more.
    fn did(&mut self, done: String) {
        if !self.says_copied() {
            self.notice = done;
        }
    }

    /// Change files for the user, who can undo it in each of them. Returns the number of places. Nothing
    /// changes if one of the files cannot.
    fn apply_edits(&mut self, edits: Edits) -> Option<usize> {
        let mut changes = Vec::new();
        for (file, edits) in edits {
            // A change to the file that is shown makes a copy, like typing there.
            let original = file != self.active
                && split_key(&file).is_some_and(|(dir, _)| {
                    self.project.library(dir).is_none_or(|library| library.edited.is_none())
                });
            if original {
                self.notice =
                    "This also changes an original library. Choose Edit for this project there first.".into();
                return None;
            }
            let text = self.project.text(&file)?.clone();
            let splices: Vec<_> = edits.iter().map(|edit| Splice::new(edit.range.clone(), &edit.text)).collect();
            if edits.iter().any(|edit| text.get(edit.range.clone()).is_none()) {
                self.notice = "The code changed. Try again.".into();
                return None;
            }
            changes.push((file, text, splices));
        }
        // An older message must not stand for what happens now.
        self.notice.clear();
        let mut count = 0;
        for (file, text, splices) in changes.into_iter().filter(|(.., splices)| !splices.is_empty()) {
            count += splices.len();
            let typed = self.editor.change(&file, &text, splices);
            self.typed(&file, typed);
        }
        Some(count)
    }
}
