//! Window layout: rail, sidebar, workspace, output and status bar.
mod access;
pub(crate) mod changes;
mod chat;
mod files;
mod menus;
mod no_file;
pub(crate) mod palette;
mod rail;
mod tabs;
mod toolbar;
pub(crate) mod tree;
pub(crate) mod view_switch;

use crate::{
    App, Dialog, FileClipboard, Project,
    run::{CIRCUIT, CircuitTab},
    shortcuts::Shortcut,
    theme::*,
};
pub(crate) use access::app_icon;
use chat::*;
use eframe::egui::containers::menu::{MenuConfig, SubMenu};
use eframe::egui::*;
use embedded_lab::desktop::{Board, Family};
use files::*;
use rail::*;
use serde::{Deserialize, Serialize};
use view_switch::View;

const RAIL: f32 = 44.;

const SECTIONS: [&str; 5] = ["Parts", "Pin inspector", "Files", "Libraries", "Debugger"];

pub(crate) const FILES: usize = 2;
pub(crate) const LIBRARIES: usize = 3;
const DEBUGGER: usize = 4;

// Paint over egui's instantaneous separator using the same resize response.
// The panel keeps ownership of hit testing, cursor changes and dragging.
fn fade_divider(ctx: &Context, panel: &str, edge: Rect) {
    let id = Id::new(panel);
    let Some(handle) = ctx.read_response(id.with("__resize")) else { return };
    let hot = handle.hovered() || handle.dragged();
    let t = ctx.animate_bool_with_time(id.with("divider-fade"), hot, 0.14);
    let color = BORDER.lerp_to_gamma(rgb(0x85888e), t);
    ctx.layer_painter(handle.layer_id).rect_filled(edge, 0., color);
}

/// Rows of menus.
const ITEM: f32 = 24.;

pub(crate) fn item(ui: &mut Ui, label: &str, shortcut: &str, enabled: bool) -> bool {
    let layout =
        |text: &str| ui.painter().layout_no_wrap(text.into(), FontId::monospace(13.), Color32::PLACEHOLDER);
    let (label, keys) = (layout(label), layout(shortcut));
    let gap = if shortcut.is_empty() { 0. } else { 24. };
    let need = 24. + label.size().x + gap + keys.size().x;
    let width = if ui.is_sizing_pass() { need } else { ui.available_width().max(need) };
    let (r, res) =
        ui.allocate_exact_size(vec2(width, ITEM), if enabled { Sense::click() } else { Sense::hover() });
    let selected = enabled && (res.hovered() || res.has_focus());
    if selected {
        fill_row(ui, r, HOT);
    }
    let (ink, dim) = match (selected, enabled) {
        (true, _) => (INK, rgb(0xa9adb4)),
        (_, true) => (rgb(0xb4b7bc), rgb(0x747880)),
        _ => (rgb(0x585a60), rgb(0x4a4c51)),
    };
    let middle = |galley: &Galley| -galley.size().y / 2.;
    ui.painter().galley(r.left_center() + vec2(12., middle(&label)), label, ink);
    ui.painter().galley(r.right_center() + vec2(-12. - keys.size().x, middle(&keys)), keys, dim);
    if enabled && res.clicked() {
        ui.close();
        Popup::close_all(ui.ctx());
        true
    } else {
        false
    }
}

fn submenu_style(style: &mut Style) {
    style.spacing.menu_margin = Margin::ZERO;
    style.visuals.clip_rect_margin = 0.;
    style.visuals.window_fill = PANEL;
    style.visuals.menu_corner_radius = (CORNER + 1).into();
    style.visuals.window_stroke = Stroke::new(1_f32, rgb(0x454649));
    style.visuals.popup_shadow =
        epaint::Shadow { offset: [0, 6], blur: 16, spread: 0, color: Color32::from_black_alpha(0x80) };
}

pub(crate) fn submenu(ui: &mut Ui, label: &str, add: impl FnOnce(&mut Ui)) {
    if !ui.is_visible() {
        add(ui);
        return;
    }
    let label = ui.painter().layout_no_wrap(label.into(), FontId::monospace(13.), Color32::PLACEHOLDER);
    let need = 24. + label.size().x + 12. + 8.;
    let width = if ui.is_sizing_pass() { need } else { ui.available_width().max(need) };
    let (r, res) = ui.allocate_exact_size(vec2(width, ITEM), Sense::click());
    let config = MenuConfig::new().close_behavior(PopupCloseBehavior::CloseOnClickOutside).style(submenu_style);
    let shown = ui
        .scope(|ui| {
            submenu_style(ui.style_mut());
            SubMenu::new().config(config).show(ui, &res, |ui| edge_rows(ui, add))
        })
        .inner;
    let selected = res.hovered() || res.has_focus() || shown.is_some();
    if selected {
        fill_row(ui, r, HOT);
    }
    let ink = if selected { INK } else { rgb(0xb4b7bc) };
    let middle = |galley: &Galley| -galley.size().y / 2.;
    ui.painter().galley(r.left_center() + vec2(12., middle(&label)), label, ink);
    paint_fold(ui.painter(), r.right_center() + vec2(-14., 0.), false, if selected { INK } else { MUTED });
}

pub(crate) fn folder_icon(p: &Painter, center: Pos2, expanded: bool) {
    let at = |x, y| center + vec2(x, y);
    let back = rgb(0xce8e39);
    let front = rgb(0xf3c46c);
    p.add(Shape::convex_polygon(
        vec![at(-8., -3.), at(-8., -6.), at(-7., -7.), at(-2., -7.), at(1., -4.), at(1., -3.)],
        back,
        Stroke::NONE,
    ));
    p.rect_filled(Rect::from_min_max(at(-8., -4.5), at(7., 6.)), 1.5, back);
    if expanded {
        p.rect_filled(Rect::from_min_max(at(-6.5, -3.), at(5.5, 4.)), 1., rgb(0xffefd0));
        p.add(Shape::convex_polygon(
            vec![at(-8., 6.), at(-5.5, -1.), at(9.5, -1.), at(7., 6.)],
            front,
            Stroke::NONE,
        ));
    } else {
        p.rect_filled(Rect::from_min_max(at(-8., -3.), at(7., 6.)), 1.5, front);
    }
}

pub(crate) fn separator(ui: &mut Ui) {
    let width = if ui.is_sizing_pass() { 0. } else { ui.available_width() };
    let (r, _) = ui.allocate_exact_size(vec2(width, 9.), Sense::hover());
    ui.painter().hline(r.x_range(), r.center().y, Stroke::new(1_f32, rgb(0x34363a)));
}

fn section(ui: &mut Ui, label: &str) {
    let width = if ui.is_sizing_pass() { 0. } else { ui.available_width() };
    let (r, _) = ui.allocate_exact_size(vec2(width, 23.), Sense::hover());
    text(ui.painter(), r.left_center() + vec2(12., 0.), Align2::LEFT_CENTER, label, 11., MUTED);
}

#[derive(Clone, Serialize, Deserialize)]
pub struct LayoutPrefs {
    pub left: bool,
    pub right: bool,
    pub collapsed: bool,
    /// Code and wiring side by side.
    #[serde(default)]
    pub both: bool,
    #[serde(default)]
    pub wiring_width: Option<f32>,
    pub left_width: Option<f32>,
    pub right_width: Option<f32>,
    pub output_height: Option<f32>,
    pub window: [f32; 2],
}

impl Default for LayoutPrefs {
    fn default() -> Self {
        Self {
            left: true,
            right: true,
            collapsed: false,
            both: false,
            wiring_width: None,
            left_width: None,
            right_width: None,
            output_height: None,
            window: [1240., 800.],
        }
    }
}

pub struct Panes {
    selection: Option<FileSelection>,
    pub section: usize,
    pub tabs: Vec<String>,
    /// The tab that the user only looks at so far. The next file that they look at takes its place.
    pub passing: Option<String>,
    moving: Option<tabs::Moving>,
    /// The open tab that was scrolled into sight.
    in_sight: String,
    /// Folders of the project and its libraries that are closed in the tree.
    pub folded: std::collections::BTreeSet<String>,
    /// The row of the tree with an open menu.
    pub menu: Option<String>,
    pub layout: LayoutPrefs,
    /// Width between the side panels.
    pub middle: f32,
    /// The left panel made room for code and wiring side by side.
    made_room: bool,
    draft: String,
    model_search: String,
    slash_index: usize,
    slash_dismissed: Option<String>,
    fun_starter: usize,
    /// The reply in the chat whose changes are unfolded.
    changes_open: Option<usize>,
    /// Completed replies whose collapsible Thinking section is expanded.
    thoughts_open: std::collections::BTreeSet<usize>,
    /// Manual expand/collapse override for the currently streaming Thinking section.
    live_thinking_open: Option<bool>,
    last_title: String,
    before_live: Option<(bool, usize)>,
}

impl Default for Panes {
    fn default() -> Self {
        let seed =
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().subsec_nanos()
                as usize;
        Self {
            selection: None,
            section: FILES,
            tabs: vec!["Untitled.ino".into()],
            passing: None,
            moving: None,
            in_sight: String::new(),
            folded: Default::default(),
            menu: None,
            layout: LayoutPrefs::default(),
            middle: f32::INFINITY,
            made_room: false,
            draft: String::new(),
            model_search: String::new(),
            slash_index: 0,
            slash_dismissed: None,
            fun_starter: seed % FUN_STARTERS.len(),
            changes_open: None,
            thoughts_open: Default::default(),
            live_thinking_open: None,
            last_title: String::new(),
            before_live: None,
        }
    }
}

impl Panes {
    pub fn clear_selection(&mut self) {
        self.selection = None;
    }
    #[cfg(test)]
    pub fn draft(&self) -> &str {
        &self.draft
    }
    pub fn reset_draft(&mut self) {
        self.draft.clear();
        self.model_search.clear();
        self.slash_index = 0;
        self.slash_dismissed = None;
        self.fun_starter = (self.fun_starter + 1) % FUN_STARTERS.len();
    }
    pub fn slash_menu_open(&self) -> bool {
        let draft = self.draft.as_str();
        draft.starts_with('/')
            && !draft.contains(['\n', '\r', ' ', '\t'])
            && self.slash_dismissed.as_deref() != Some(draft)
    }
    pub fn close_changes(&mut self) {
        self.changes_open = None;
    }
    pub fn reset_live_thinking(&mut self) {
        self.live_thinking_open = None;
    }
    pub fn close_thoughts(&mut self) {
        self.thoughts_open.clear();
        self.live_thinking_open = None;
    }
    /// Gives a file a tab that stays only if the user does more with it.
    pub fn visit(&mut self, name: &str) {
        if self.tabs.iter().any(|tab| tab == name) {
            return;
        }
        let passed = self.passing.replace(name.into());
        match self.tabs.iter_mut().find(|tab| Some(&**tab) == passed.as_ref()) {
            Some(tab) => *tab = name.into(),
            None => self.tabs.push(name.into()),
        }
    }
    /// The tab stays from now on.
    pub fn keep_tab(&mut self, name: &str) {
        self.passing.take_if(|tab| tab == name);
    }
    /// Opens the folders that a file is in.
    pub fn unfold(&mut self, name: &str) {
        self.folded.retain(|folder| !name.strip_prefix(folder.as_str()).is_some_and(|rest| rest.starts_with('/')));
    }
    pub fn toggle_folder(&mut self, path: &str) {
        if !self.folded.remove(path) {
            self.folded.insert(path.into());
        }
    }
    pub fn rename_tab(&mut self, old: &str, new: &str) {
        for tab in self.tabs.iter_mut().chain(&mut self.passing).filter(|tab| *tab == old) {
            *tab = new.into();
        }
    }
    pub fn files(&mut self) {
        self.layout.left = true;
        self.section = FILES;
    }
    /// Show the debugger until the run ends.
    pub fn debugger(&mut self) {
        self.before_live.get_or_insert((self.layout.left, self.section));
        self.layout.left = true;
        self.section = DEBUGGER;
    }
}

/// A text in the status bar that does something, underlined if it is blue. Returns whether it was clicked.
fn link(ui: &Ui, p: &Painter, at: Pos2, text: &str, color: Color32, hint: &str) -> bool {
    let label = p.layout_no_wrap(text.to_owned(), FontId::monospace(12.), color);
    let rect = Rect::from_min_size(at, label.size());
    let link = ui
        .interact(rect.expand2(vec2(6., 7.)), ui.id().with(text), Sense::click())
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text(hint);
    let hot = link.hovered() || link.has_focus();
    let color = if hot { INK } else { color };
    if color != MUTED {
        p.hline(rect.x_range(), rect.bottom(), Stroke::new(1_f32, color));
    }
    p.galley_with_override_text_color(at, label, color);
    link.clicked()
}

impl App {
    pub fn quit(&mut self, ctx: &Context) {
        if self.in_setup() {
            return;
        }
        if self.dirty() || self.monitor.busy() {
            self.dialog = Some(Dialog::Close(None))
        } else {
            ctx.send_viewport_cmd(ViewportCommand::Close)
        }
    }
    pub fn request_restart(&mut self) {
        if !self.monitor.busy() && !self.agent.busy() {
            self.restart = true;
        }
    }
    pub fn cycle(&mut self, back: bool) {
        let tabs = &self.panes.tabs;
        if tabs.is_empty() {
            return;
        }
        let i = tabs.iter().position(|id| *id == self.active).unwrap_or_default();
        self.active = tabs[(i + if back { tabs.len() - 1 } else { 1 }) % tabs.len()].clone();
        self.wiring = false;
    }
    pub(crate) fn select_board(&mut self, board: Board) -> crate::Result<()> {
        if !self.finish_fields() {
            return Err("Finish the current edit before changing boards.".into());
        }
        let before = self.board();
        // Picking a board for a new sketch is nothing to save yet.
        let untouched = !self.saved && !self.wiring && !self.dirty();
        if let Some(graph) = &self.project.graph
            && board.id != self.board().id
        {
            if graph["version"] != 2 {
                return Err("The fixed button kit requires Uno.".into());
            }
            let mut next = graph.clone();
            next["parts"]["uno"] =
                embedded_lab::desktop::wiring_kind(board.id).ok_or("Wiring requires a supported board.")?.into();
            // Validate connected terminals independently of any unused pins the user exposed.
            let saved = next.as_object_mut().and_then(|map| map.remove("board_slots"));
            let mut canvas = crate::canvas::Canvas::load(&next)
                .map_err(|e| format!("Cannot switch boards. Check the connected pins. {e}"))?;
            if let Some(slots) = saved
                && self.canvas.same_pin_catalog(&canvas)
            {
                next["board_slots"] = slots;
                canvas = crate::canvas::Canvas::load(&next)?;
            }
            self.canvas.replace(canvas);
            self.project.graph = Some(next);
            self.last_wiring = None;
            self.undo_review = None;
        }
        if self.project.graph.is_none() {
            self.sketch_board = board;
        }
        self.project.board = Some(board);
        if untouched {
            self.clean.board = self.project.board;
        }
        self.edited_here();
        // Uno and Nano ESP32 agree on what 13 is. Other ESP boards count the pins of the chip.
        let chip = |board: Board| board.family() != Family::Avr && !embedded_lab::desktop::own_pin_numbers(board);
        if !untouched && board.family() == before.family() && chip(board) != chip(before) {
            let pin = if chip(board) { "GPIO13" } else { "D13" };
            self.notice = format!("Check the pin numbers in the sketch. On this board 13 is {pin}.");
        }
        Ok(())
    }
    pub(crate) fn board_name(&self) -> String {
        self.board().label()
    }
    fn sidebar(&mut self, ui: &mut Ui) {
        ui.set_min_size(ui.max_rect().size());
        let r = ui.max_rect();
        let heading = Rect::from_min_size(r.min, vec2(r.width(), 39.));
        text(
            ui.painter(),
            heading.left_center() + vec2(14., 0.),
            Align2::LEFT_CENTER,
            SECTIONS[self.panes.section],
            13.,
            INK,
        );
        ui.painter().hline(heading.x_range(), heading.bottom() - 0.5, SEP);
        if self.panes.section == 1 && self.monitor.analyzer.available() {
            let show_label = heading.width() >= 205.;
            let width = if show_label { 64. } else { 26. };
            let rect = Rect::from_min_size(
                pos2(heading.right() - width - 10., heading.center().y - 12.),
                vec2(width, 24.),
            );
            let res = ui
                .interact(rect, ui.id().with("inspector-logic"), Sense::click())
                .on_hover_cursor(CursorIcon::PointingHand)
                .on_hover_text("Open logic analyzer");
            res.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, "Logic"));
            let hovered = res.hovered() || res.has_focus();
            let p = ui.painter();
            p.rect(
                rect,
                2.,
                if hovered { rgb(0x323439) } else { rgb(0x25262a) },
                if hovered { Stroke::new(1_f32, rgb(0x5a5d64)) } else { BUTTON_BORDER },
                StrokeKind::Inside,
            );
            let fg = if hovered { Color32::WHITE } else { INK };
            if show_label {
                paint_wave_icon(p, pos2(rect.left() + 13., rect.center().y), fg);
                text(p, pos2(rect.left() + 24., rect.center().y), Align2::LEFT_CENTER, "Logic", 11.5, fg);
            } else {
                paint_wave_icon(p, rect.center(), fg);
            }
            if res.clicked() {
                self.monitor.open_analyzer();
            }
        }
        let area = Rect::from_min_max(heading.left_bottom(), r.max);
        if self.panes.section == LIBRARIES {
            self.library_heading(ui, heading);
            self.library_panel(ui, area);
            return;
        }
        if self.panes.section == DEBUGGER {
            self.debug_panel(ui, area);
            return;
        }
        let mut body = pane(ui, area, "side");
        if self.panes.section == 0 {
            let shown = self.wiring_shown();
            match &mut self.project.graph {
                Some(g) if shown => {
                    let mut lib = pane(&mut body, area, "library");
                    lib.add_enabled_ui(!self.monitor.busy(), |ui| self.canvas.tools(ui, g));
                }
                graph => {
                    let mut note = pane(&mut body, area.shrink(9.), "no-library");
                    note.strong("Only for the circuit");
                    note.label(if graph.is_some() {
                        "Switch to Wiring to add parts."
                    } else {
                        "This sketch has none yet. Use Project → Add wiring to sketch to start one."
                    });
                }
            }
        } else if self.panes.section == 1 {
            let mut inspector = pane(&mut body, area.shrink(9.), "inspector");
            let stale = self.stale();
            if self.project.graph.is_some() {
                self.canvas.pins(
                    &mut inspector,
                    self.monitor.sample,
                    &mut self.monitor.contacts,
                    stale,
                    &mut self.monitor.analyzer,
                );
                if std::mem::take(&mut self.monitor.analyzer.open) {
                    self.monitor.open_analyzer();
                }
                if self.canvas.locating() {
                    self.wiring = true;
                }
            } else if self.monitor.analyzer.available() {
                if stale {
                    inspector.colored_label(AMBER, "Previous snapshot");
                }
                inspector.strong("Recorded pins");
                inspector.label("Pins that never changed stand below the signals. Click one to show it.");
            } else {
                inspector.strong("No circuit");
                inspector.label("Use Project → Add wiring to sketch to inspect pins.");
            }
        } else {
            let at = heading.right_center() - vec2(21., 0.);
            if plus_button(ui, at, 26., Id::new("new-file"), "New", "New file").clicked() {
                self.dialog = Some(Dialog::new_file());
            }
            self.files(&mut body)
        }
    }
    fn workspace(&mut self, ui: &mut Ui) {
        self.panes.middle = ui.max_rect().width();
        if !self.code_shown() || self.dialog.is_some() || self.active.is_empty() {
            self.editor.search.close();
        }
        let shown = self.view();
        if shown == View::Both {
            self.wiring_side(ui);
        } else {
            self.canvas.called.clear();
        }
        let mut rest = ui.new_child(UiBuilder::new().max_rect(ui.available_rect_before_wrap()));
        let ui = &mut rest;
        let inset = self.view_switch(ui);
        if shown == View::Wiring { self.wiring_view(ui, inset) } else { self.code_view(ui, inset) }
    }
    /// The wiring beside the code. The side that was pressed last gets the keys and the Edit menu.
    fn wiring_side(&mut self, ui: &mut Ui) {
        let width = ui.max_rect().width();
        let side = SidePanel::right("wiring-side")
            .default_width(self.panes.layout.wiring_width.unwrap_or(width / 2.))
            .width_range(view_switch::SIDE..=width - view_switch::SIDE)
            .frame(Frame::NONE)
            .show_inside(ui, |ui| {
                ui.set_min_size(ui.max_rect().size());
                self.wiring_view(ui, 0.)
            });
        let rect = side.response.rect;
        self.panes.layout.wiring_width = Some(rect.width());
        fade_divider(ui.ctx(), "wiring-side", rect.with_max_x(rect.left() + 2.));
        let pressed = ui.input(|i| i.pointer.any_pressed().then(|| i.pointer.interact_pos()).flatten());
        if let Some(at) = pressed.filter(|at| ui.max_rect().contains(*at))
            && ui.is_enabled()
            && ui.ctx().layer_id_at(at) == Some(ui.layer_id())
        {
            self.wiring = rect.contains(at);
        }
    }
    fn wiring_view(&mut self, ui: &mut Ui, inset: f32) {
        // The bar above the code says it if both are shown.
        let says = self.canvas.marked() || self.view() == View::Wiring;
        let code = if says { self.under_review().len() } else { 0 };
        self.canvas.elsewhere = match code {
            0 => String::new(),
            1 => "1 file".into(),
            count => format!("{count} files"),
        };
        let Some(g) = &mut self.project.graph else { return };
        self.canvas.bar_inset = inset;
        self.canvas.diff_available = self.last_wiring.is_some() && !self.monitor.busy() && !self.agent.busy();
        let locked = self.monitor.busy() || !ui.is_enabled();
        self.canvas.draw(ui, g, self.monitor.sample, locked, &mut self.monitor.contacts);
        if self.canvas.find_part {
            self.panes.section = 0;
            self.panes.layout.left = true;
        }
        if std::mem::take(&mut self.canvas.show_diff) {
            self.dialog = Some(Dialog::CircuitDiff);
        }
        if std::mem::take(&mut self.canvas.next_change) {
            self.next_change();
        }
        if let Some(keep) = self.canvas.decided.take() {
            self.decide_changes(keep);
        }
    }
    fn code_view(&mut self, ui: &mut Ui, inset: f32) {
        let r = ui.max_rect();
        if self.active.is_empty() {
            self.no_file(ui);
            return;
        }
        let open = |project: &crate::Project, k: &str| {
            project.has_text(k) || crate::libraries::compare::valid(project, k)
        };
        self.panes.tabs.retain(|k| open(&self.project, k));
        let tabs = &self.panes.tabs;
        self.panes.passing.take_if(|tab| !tabs.contains(tab));
        if !open(&self.project, &self.active) {
            self.active = self.project.main();
        }
        if !self.panes.tabs.contains(&self.active) {
            self.panes.tabs.push(self.active.clone())
        }
        let (bar, body) = r.split_top_bottom_at_y(r.top() + 37.);
        ui.painter().hline(bar.x_range(), bar.bottom() - 0.5, SEP);
        let bar = bar.with_min_x(bar.left() + inset);
        let comparing = self.active.starts_with(crate::libraries::COMPARE);
        let find = if comparing {
            Rect::from_min_max(pos2(bar.right(), bar.top()), bar.max)
        } else {
            self.code_search(ui, bar)
        };
        let strip = Rect::from_min_max(bar.min + vec2(3., 0.), pos2(find.left() - 33., bar.bottom()));
        let Some(end) = self.tab_strip(ui, strip) else { return };
        let center = pos2(end + 15., bar.center().y);
        if plus_button(ui, center, 30., Id::new("new-file-tab"), "", "New file").clicked() {
            self.dialog = Some(Dialog::new_file())
        }
        if comparing {
            self.compare_view(ui, body);
        } else if crate::libraries::split_key(&self.active).is_some() {
            self.library_editor(ui, body);
        } else {
            ui.painter().rect_filled(body, 0., PAPER);
            let body = self.changes_bar(ui, body);
            let mut source = pane(ui, body, "source");
            let tab = self.active.clone();
            if let Some(typed) = self.code(&mut source, &tab) {
                self.typed(&tab, typed);
            }
            if self.monitor.sample.ready && self.stale() {
                self.monitor.contacts.stop = true;
            }
        }
    }
    /// Says what an assistant changed, above the code. Returns the room that is left.
    fn changes_bar(&mut self, ui: &mut Ui, area: Rect) -> Rect {
        let files = self.under_review();
        let wiring = self.canvas.marked();
        let here = files.first().filter(|(name, _)| *name == self.active);
        let mut others = Vec::new();
        match files.len() - usize::from(here.is_some()) {
            0 => {}
            1 => others.push("1 other file".to_owned()),
            count => others.push(format!("{count} other files")),
        }
        if wiring {
            others.push("the wiring".into());
        }
        let others = others.join(" and ");
        let label = match here {
            None if others.is_empty() => return area,
            None => format!("Changes to review in {others}"),
            Some((_, count)) => {
                let changes = if *count == 1 { "1 change".into() } else { format!("{count} changes") };
                let others = if others.is_empty() { others } else { format!(" · {others}") };
                format!("{changes} to review{others}")
            }
        };
        // The wiring stays as it is during a build or run.
        let [keep, undo] = changes::decisions(!wiring || !self.monitor.busy());
        let next = changes::Button { label: "Next", tip: "Go to the next change", enabled: true };
        let buttons = [keep, undo, next];
        let (rest, pressed) = changes::bar(ui, area, &label, None, &buttons);
        match pressed {
            Some("Next") => self.next_change(),
            Some(decision) => self.decide_changes(decision == changes::KEEP),
            None => {}
        }
        rest
    }
    fn status(&mut self, ui: &mut Ui) {
        let r = ui.max_rect();
        let chat = Rect::from_min_size(r.right_top() - vec2(92., -2.), vec2(84., 30.));
        let output =
            Rect::from_min_size(chat.min - vec2(if self.ai_disabled { 7. } else { 89. }, 0.), vec2(84., 30.));
        for (rect, label, on, is_chat) in [
            (output, "Output", &mut self.monitor.show, false),
            (chat, "Agents", &mut self.panes.layout.right, true),
        ] {
            if is_chat && self.ai_disabled {
                continue;
            }
            let res = ui.interact(rect, Id::new(("panel", label)), Sense::click());
            let enabled = ui.is_enabled();
            res.widget_info(|| WidgetInfo::selected(WidgetType::SelectableLabel, enabled, *on, label));
            if res.clicked() {
                *on = !*on;
            }
            let hot = enabled && (res.hovered() || res.has_focus());
            let p = ui.painter();
            if hot {
                p.rect_filled(rect, 2., rgb(0x292a2d));
            }
            let color = match (hot, *on) {
                (true, _) => Color32::WHITE,
                (_, true) => INK,
                _ => rgb(0x85878d),
            };
            // The part of the window that the panel takes. It is filled while the panel is open.
            let icon = Rect::from_center_size(rect.left_center() + vec2(16., 0.), vec2(12., 12.));
            let part =
                if is_chat { icon.with_min_x(icon.right() - 5.) } else { icon.with_min_y(icon.bottom() - 5.) };
            let pen = Stroke::new(1.3_f32, color);
            p.rect_stroke(icon, 1., pen, StrokeKind::Inside);
            if *on {
                p.rect_filled(part, 1., color);
            } else if is_chat {
                p.vline(part.left() + 1., icon.y_range(), pen);
            } else {
                p.hline(icon.x_range(), part.top() + 1., pen);
            }
            text(p, rect.left_center() + vec2(27., 0.), Align2::LEFT_CENTER, label, 13., color);
        }
        let mut status = Rect::from_min_max(pos2(r.left() + 14., r.top()), output.left_bottom() - vec2(12., 0.));
        if self.project.graph.is_some() {
            let volume = Rect::from_min_size(output.min - vec2(42., 0.), vec2(34., 30.));
            self.sound.control(ui, volume);
            status.max.x = volume.left() - 14.;
        }
        let p = ui.painter().with_clip_rect(status);
        let small = |line: &str, color| p.layout_no_wrap(line.to_owned(), FontId::monospace(12.), color);
        let line = if self.editor.notice.is_empty() { &self.notice } else { &self.editor.notice };
        ui.interact(status, ui.id().with("status"), Sense::hover()).on_hover_text(line);
        let undo = self.can_undo().then(|| small("Undo", SIM));
        let update_text = self.updater.banner_label();
        let update = update_text.as_deref().map(|text| small(text, SIM));
        let beside = undo.as_ref().map_or(0., |label| label.size().x + 12.)
            + update.as_ref().map_or(0., |label| label.size().x + 16.);
        let font = FontId::monospace(12.);
        let line =
            if beside > 0. { &fit_label(&p, line, &font, (status.width() - beside).max(40.)) } else { line };
        let notice = small(line, MUTED);
        let width = notice.size().x + beside;
        let at = status.left_center() - vec2(0., notice.size().y / 2.);
        let mut cursor_x = at.x + notice.size().x;
        p.galley(at, notice, MUTED);
        if let Some(label) = undo {
            cursor_x += 12.;
            if link(ui, &p, pos2(cursor_x, at.y), "Undo", SIM, "Undo this") {
                self.undo();
            }
            cursor_x += label.size().x;
        }
        if let (Some(text), Some(label)) = (update_text, update) {
            cursor_x += 16.;
            if link(ui, &p, pos2(cursor_x, at.y), &text, SIM, "Open Updates") {
                self.open_updates(ui.ctx(), false);
            }
            let _ = label;
        }
        const GAP: f32 = 50.;
        let (apps, color) =
            if self.apps_may_upload() { ("External apps may upload", TEAL) } else { ("External apps on", MUTED) };
        let external = self.bridge.listening().then(|| small(apps, color));
        let taken = width + external.as_ref().map_or(0., |label| label.size().x + GAP);
        let shown = self.view();
        let mut facts: Vec<_> = self.language.status().map(|status| status.to_string()).into_iter().collect();
        if shown != View::Code {
            facts.push(self.canvas.extent());
        }
        if shown != View::Wiring {
            facts.push(format!("Ln {}, Col {}", self.editor.line + 1, self.editor.column + 1));
        }
        let info = small(&facts.join("   ·   "), MUTED);
        if status.width() > taken + info.size().x + GAP {
            let at = status.right_center() - info.size() * vec2(1., 0.5);
            p.galley(at, info, MUTED);
            if let Some(label) = external {
                let from = at - vec2(label.size().x + GAP, 0.);
                p.text(
                    pos2(at.x - GAP / 2., status.center().y),
                    Align2::CENTER_CENTER,
                    "·",
                    FontId::monospace(12.),
                    MUTED,
                );
                if link(ui, &p, from, apps, color, "See connected apps or turn this off") {
                    self.dialog = Some(Dialog::ExternalApps(Default::default()));
                }
            }
        }
    }
    /// Adds a question to the message in the chat. The person sends it, or changes it first.
    fn ask_about(&mut self, question: &str) {
        let draft = &mut self.panes.draft;
        if !draft.trim().is_empty() {
            draft.push_str("\n\n");
        }
        draft.push_str(question);
        self.panes.layout.right = true;
    }
    fn output_panel(&mut self, ctx: &Context, frame: Frame, size: Vec2, wide_capture: bool) {
        use crate::run::Destination;
        let tty = self.selected_port.as_ref().map(|port| port.tty.as_str());
        let current = match &self.monitor.destination {
            Destination::Board(selected) => self.on_board && selected.as_deref() == tty,
            Destination::Simulator => !self.on_board,
        };
        if !current {
            self.monitor.destination =
                if self.on_board { Destination::Board(tty.map(str::to_owned)) } else { Destination::Simulator };
        }
        let circuit_open = self.monitor.show && self.monitor.tab == CIRCUIT && self.project.graph.is_some();
        if self.project.graph.is_some() {
            self.canvas.calculate(ctx, circuit_open);
        } else {
            self.canvas.hide_circuit();
        }
        if self.monitor.show {
            let stale = self.stale();
            let mut inline_action = crate::device::upload::InlineAction::None;
            let sketch = self.project.main();
            let locked = self.monitor.busy();
            let mut question = None;
            let panel = TopBottomPanel::bottom("output")
                .resizable(true)
                .default_height(self.panes.layout.output_height.unwrap_or(197.))
                .min_height(match self.monitor.tab {
                    3 => (size.y * 0.32).min(280.),
                    crate::run::PLOTTER => (size.y * 0.32).min(280.) + crate::run::COMPOSER,
                    _ => 20.,
                })
                .max_height((size.y - if wide_capture { 360. } else { 230. }).max(20.))
                .frame(frame)
                .show(ctx, |ui| {
                    let suppress_busy =
                        matches!(self.upload, Some(crate::device::upload::InlineUpload::Building(_)));
                    let build_progress = self.monitor.build_progress();
                    let build_elapsed = self.monitor.build_elapsed();
                    let wiring = self.wiring_shown();
                    if !stale {
                        self.monitor.analyzer.tint(|pin| self.canvas.wire_color(pin));
                    }
                    let problems = self.canvas.problems();
                    let has_circuit = self.canvas.has_circuit();
                    let ask = !self.ai_disabled;
                    let board = self.board();
                    let graph = self.project.graph.as_mut().filter(|_| has_circuit);
                    let mut draw = graph.map(|graph| {
                        let canvas = &mut self.canvas;
                        let question = &mut question;
                        move |ui: &mut Ui, place| {
                            if let Some(asked) = canvas.circuit_tab(ui, place, graph, locked, ask) {
                                *question = Some(asked);
                            }
                        }
                    });
                    let circuit = draw.as_mut().map(|draw| CircuitTab { problems, draw });
                    self.monitor.board = board;
                    self.monitor.output_with(ui, stale, wiring, suppress_busy, circuit, |ui| {
                        inline_action = crate::device::upload::show_inline_banner(
                            ui,
                            &mut self.upload,
                            &sketch,
                            self.selected_port.as_ref(),
                            build_progress,
                            build_elapsed,
                        );
                    });
                });
            self.apply_inline_action(ctx, inline_action);
            if let Some(question) = question {
                self.ask_about(&question);
            }
            if let Some((file, line)) = self.monitor.jump.take()
                && self.project.has_text(&file)
            {
                self.open_line(file, line);
            }
            fade_divider(ctx, "output", panel.response.rect.with_max_y(panel.response.rect.top() + 2.));
            self.panes.layout.output_height = Some(panel.response.rect.height());
        }
    }
    pub fn layout(&mut self, ctx: &Context) {
        let title = format!("{}{}  —  SiFlux", self.project.name, if self.dirty() { " *" } else { "" });
        if self.panes.last_title != title {
            ctx.send_viewport_cmd(ViewportCommand::Title(title.clone()));
            self.panes.last_title = title;
        }
        let circuit = self.project.graph.is_some();
        if self.monitor.sample.ready && circuit {
            self.canvas.begin_live(&mut self.monitor.contacts);
        } else {
            self.canvas.end_live();
        }
        if self.monitor.sample.ready && (circuit || self.monitor.debugging()) {
            if self.panes.before_live.is_none() {
                self.panes.debugger();
                if !self.monitor.debugging() {
                    self.panes.section = 1;
                }
            }
        } else {
            if let Some((open, section)) = self.panes.before_live.take() {
                self.panes.layout.left = open;
                self.panes.section = section;
            }
        }
        let size = ctx.content_rect().size();
        if size.x >= 840.
            && size.y >= 550.
            && ctx.input(|i| {
                let v = i.viewport();
                v.maximized != Some(true) && v.fullscreen != Some(true)
            })
        {
            self.panes.layout.window = size.into();
        }
        let width = size.x;
        let side = ((width - 410.) / 2.).clamp(190., 370.);
        let right = ((width - 410.) / 2.).clamp(200., 350.);
        let frame = Frame::NONE.fill(PANEL);
        let enabled = self.dialog.is_none();
        TopBottomPanel::top("header").exact_height(36.).show_separator_line(false).frame(frame).show(ctx, |ui| {
            if !enabled {
                ui.disable()
            }
            self.header(ui)
        });
        self.access_bar(ctx);
        TopBottomPanel::bottom("status").exact_height(34.).frame(frame).show(ctx, |ui| self.status(ui));
        // Leave enough width for the names of the signals and some of their time.
        // Keep the same dock across tabs so switching views doesn't move the tabs.
        let layout = &self.panes.layout;
        let min_left = 180. + RAIL;
        let left_width = if layout.left { layout.left_width.unwrap_or(side + 2.).max(min_left) } else { RAIL };
        let right_width =
            if layout.right && !self.ai_disabled { layout.right_width.unwrap_or(right + 2.) } else { 0. };
        let wide_capture = self.monitor.analyzer.available() && width - left_width - right_width < 620.;
        if wide_capture {
            self.output_panel(ctx, frame, size, wide_capture);
        }
        SidePanel::left("sidebar-rail")
            .resizable(false)
            .exact_width(RAIL)
            .show_separator_line(false)
            .frame(Frame::NONE.fill(PAPER))
            .show(ctx, |ui| {
                if !enabled {
                    ui.disable();
                }
                let shown = |panes: &Panes| panes.layout.left && panes.section == LIBRARIES;
                let before = shown(&self.panes);
                sidebar_rail(ui, &mut self.panes);
                if !before && shown(&self.panes) {
                    self.open_libraries(None);
                }
            });
        // Saved widths include the rail, so existing layouts keep their divider position.
        for left in [true, false] {
            let layout = &self.panes.layout;
            let panel = if left && layout.left {
                SidePanel::left("side")
                    .default_width(layout.left_width.unwrap_or(side + 2.) - RAIL)
                    .width_range(180. ..=(side.max(width * 0.36) - RAIL).max(180.))
            } else if !left && !self.ai_disabled && layout.right {
                let max = right.max(width * 0.38);
                SidePanel::right("chat")
                    .default_width(layout.right_width.unwrap_or(right + 2.))
                    .width_range(262. ..=max)
            } else {
                continue;
            };
            let panel = panel.frame(frame).show(ctx, |ui| {
                if !enabled {
                    ui.disable();
                }
                if left { self.sidebar(ui) } else { self.chat(ui) }
            });
            let rect = panel.response.rect;
            if left {
                fade_divider(ctx, "side", rect.with_min_x(rect.right() - 2.));
                self.panes.layout.left_width = Some(rect.width() + RAIL);
            } else {
                fade_divider(ctx, "chat", rect.with_max_x(rect.left() + 2.));
                self.panes.layout.right_width = Some(rect.width());
            }
        }
        if !wide_capture {
            self.output_panel(ctx, frame, size, wide_capture);
        }
        if let Some(format) = self.monitor.analyzer.export.take()
            && self.export.is_none()
        {
            match self.book.export_trace(format, self.monitor.analyzer.export_job(format)) {
                Ok(job) => self.export = Some(job),
                Err(e) => self.notice = e.to_string(),
            }
        }
        if let Some(job) = self.showing.take_if(|job| job.is_finished())
            && !job.join().unwrap_or(false)
        {
            self.notice = "Could not open the file manager.".into();
        }
        if self.export.as_ref().is_some_and(|job| job.is_finished())
            && let Some(job) = self.export.take()
        {
            self.notice = job.join().unwrap_or_else(|_| "Trace export interrupted".into());
            ctx.request_repaint();
        } else if self.export.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(50));
        }
        self.canvas.inspector_visible = self.panes.layout.left && self.panes.section == 1;
        CentralPanel::default().frame(frame).show(ctx, |ui| {
            if !enabled {
                ui.disable()
            }
            self.workspace(ui)
        });
        let contacts = &self.monitor.contacts;
        let live = self.monitor.sample.ready;
        let active = !self.closing
            && (!live || !(contacts.stop || contacts.restart || contacts.paused))
            && self.canvas.buzzer_active(self.monitor.sample);
        self.sound.sync(ctx, active);
        self.palette(ctx);
    }
}
