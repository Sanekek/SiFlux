//! The tabs above the code.
use super::{tree::clicked_again, *};
use crate::libraries::{COMPARE, compare, split_key};

/// How long the tabs take to slide to their places.
const SLIDE: f32 = 0.12;
const GAP: f32 = 3.;

/// A tab that the user drags, or that slides to its place after that.
pub(super) struct Moving {
    name: String,
    /// From its left edge to the pointer.
    grab: f32,
    dropped: Option<f64>,
}

/// Returns the tab without its button, and whether that closes it. The name of a `passing` tab is slanted.
fn file_tab(ui: &mut Ui, rect: Rect, key: &str, name: &str, selected: bool, passing: bool) -> (Response, bool) {
    let id = Id::new(("file-tab", key));
    let mut label = rect;
    label.max.x -= 28.;
    let button = Rect::from_min_max(label.right_top(), rect.max);
    let open = ui.interact(label, id, Sense::click_and_drag());
    let close = ui.interact(button, id.with("close"), Sense::click()).on_hover_text("Close tab");
    let busy = open.dragged() || open.context_menu_opened();
    let hot = busy || open.hovered() || open.has_focus() || close.hovered() || close.has_focus();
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

/// Where a tab lands: before the first one of the others whose middle it has not passed.
fn landing(left: f32, others: impl Iterator<Item = f32>) -> usize {
    let mut start = 0.;
    others
        .take_while(|width| {
            let passed = left > start + width / 2.;
            start += width + GAP;
            passed
        })
        .count()
}

impl App {
    pub fn close_tab(&mut self) {
        self.panes.tabs.retain(|name| name != &self.active);
        self.panes.keep_tab(&self.active);
        self.active = self.panes.tabs.last().cloned().unwrap_or_default();
    }

    /// Returns where the tabs end, or nothing if the last one was closed.
    pub(super) fn tab_strip(&mut self, ui: &mut Ui, strip: Rect) -> Option<f32> {
        let mut strip_ui = pane(ui, strip, "tabs");
        let scroll =
            ScrollArea::horizontal().scroll_bar_visibility(scroll_area::ScrollBarVisibility::AlwaysHidden);
        let end = scroll.show(&mut strip_ui, |ui| self.tabs(ui, strip)).inner;
        (!self.active.is_empty()).then(|| (strip.left() + end).min(strip.right()))
    }

    fn tabs(&mut self, ui: &mut Ui, strip: Rect) -> f32 {
        let tabs = self.panes.tabs.clone();
        let origin = ui.max_rect().min;
        let labels: Vec<_> = tabs.iter().map(|name| tree::tab_name(name, &tabs)).collect();
        let font = FontId::monospace(13.);
        let width = |label: &String| ui.painter().layout_no_wrap(label.clone(), font.clone(), INK).size().x;
        let widths: Vec<_> = labels.iter().map(|label| width(label).ceil() + 52.).collect();
        let end = widths.iter().map(|width| width + GAP).sum::<f32>();
        ui.set_min_size(vec2(end, strip.height()));

        let (now, pointer) = ui.input(|i| (i.time, i.pointer.latest_pos()));
        self.panes.moving.take_if(|moving| {
            !tabs.contains(&moving.name) || moving.dropped.is_some_and(|at| now > at + f64::from(SLIDE))
        });
        let moving = self.panes.moving.as_ref();
        let held = moving.filter(|moving| moving.dropped.is_none()).and_then(|moving| {
            let at = tabs.iter().position(|name| *name == moving.name)?;
            let left = pointer?.x - origin.x - moving.grab;
            Some((at, left.clamp(0., (end - GAP - widths[at]).max(0.))))
        });
        let slide = if moving.is_some() { SLIDE } else { 0. };

        // The one that the user drags is above the others.
        let mut order: Vec<_> = (0..tabs.len()).collect();
        order.sort_by_key(|&at| held.is_some_and(|(held, _)| held == at));
        let starts: Vec<_> =
            (0..tabs.len()).map(|at| widths[..at].iter().map(|width| width + GAP).sum()).collect();
        for at in order {
            let name = &tabs[at];
            let id = Id::new(("tab-place", name));
            let left = match held {
                Some((held, left)) if held == at => {
                    ui.ctx().animate_value_with_time(id, left, 0.);
                    left
                }
                _ if slide > 0. => ui.ctx().animate_value_with_time(id, starts[at], slide),
                _ => {
                    ui.ctx().animate_value_with_time(id, starts[at], 0.);
                    starts[at]
                }
            };
            let rect = Rect::from_min_size(origin + vec2(left, 0.), vec2(widths[at], strip.height()));
            if *name == self.active && self.panes.in_sight != *name {
                self.panes.in_sight.clone_from(name);
                ui.scroll_to_rect(rect, None);
            }
            let passing = self.panes.passing.as_ref() == Some(name);
            let (tab, close) = file_tab(ui, rect, name, &labels[at], *name == self.active, passing);
            context_menu(&tab, |ui| self.tab_menu(ui, name));
            if tab.drag_started_by(PointerButton::Primary)
                && let Some(from) = ui.input(|i| i.pointer.press_origin())
            {
                self.panes.keep_tab(name);
                self.panes.moving = Some(Moving { name: name.clone(), grab: from.x - rect.left(), dropped: None });
            }
            if tab.drag_stopped()
                && let Some(moving) = &mut self.panes.moving
            {
                moving.dropped = Some(now);
                ui.ctx().request_repaint();
            }
            // Two quick clicks can be on two tabs.
            if clicked_again(&tab) && *name == self.active {
                self.panes.keep_tab(name);
            }
            let open = tab.clicked();
            if tab.dragged_by(PointerButton::Primary) {
                ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
            } else if compare::target(name).is_none() {
                tab.on_hover_ui(|ui| tree::path_hint(ui, &self.place_of(name)));
            }
            if close && *name == self.active {
                self.close_tab();
            } else if close {
                self.panes.tabs.retain(|tab| tab != name);
                self.panes.passing.take_if(|tab| !self.panes.tabs.contains(tab));
            } else if open {
                self.active.clone_from(name);
            }
        }

        if let Some((from, left)) = held {
            let others = widths.iter().enumerate().filter(|(at, _)| *at != from).map(|(_, width)| *width);
            let to = landing(left, others);
            if to != from && self.panes.tabs.len() == tabs.len() {
                let tab = self.panes.tabs.remove(from);
                self.panes.tabs.insert(to, tab);
                ui.ctx().request_repaint();
            }
            // More tabs come into sight at the edges.
            let over = pointer
                .map_or(0., |at| (strip.left() + 20. - at.x).max(0.) + (strip.right() - 20. - at.x).min(0.));
            if over != 0. {
                let step = vec2(over.clamp(-8., 8.), 0.);
                ui.scroll_with_delta_animation(step, style::ScrollAnimation::none());
                ui.ctx().request_repaint();
            }
        }
        end
    }

    fn tab_menu(&mut self, ui: &mut Ui, name: &str) {
        let at = self.panes.tabs.iter().position(|tab| tab == name).unwrap_or_default();
        let count = self.panes.tabs.len();
        let active = name == self.active;
        // The keys are for the open tab.
        let keys = if active { Shortcut::CloseTab.label(ui.ctx()) } else { String::new() };
        if item(ui, "Close", &keys, true) {
            if active {
                self.close_tab();
            } else {
                self.panes.tabs.retain(|tab| tab != name);
                self.panes.passing.take_if(|tab| !self.panes.tabs.contains(tab));
            }
        }
        if item(ui, "Close others", "", count > 1) {
            self.panes.tabs.retain(|tab| tab == name);
            self.panes.passing.take_if(|tab| !self.panes.tabs.contains(tab));
            self.active = name.into();
        }
        if item(ui, "Close to the right", "", at + 1 < count) {
            self.panes.tabs.truncate(at + 1);
            self.panes.passing.take_if(|tab| !self.panes.tabs.contains(tab));
            if !self.panes.tabs.contains(&self.active) {
                self.active = name.into();
            }
        }
        // The next file replaces a tab with a slanted name.
        if item(ui, "Keep open", "", self.panes.passing.as_deref() == Some(name)) {
            self.panes.keep_tab(name);
        }
        if name.starts_with(COMPARE) {
            return;
        }
        separator(ui);
        if split_key(name).is_some() {
            if item(ui, "Copy relative path", "", true) {
                ui.ctx().copy_text(name.into());
            }
        } else {
            self.show_item(ui, name);
            self.path_items(ui, &[name]);
        }
    }
}
