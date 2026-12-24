//! With code and wiring side by side, pointing at a pin in one of them lights it up in the other.
use crate::{App, editor::pins::Pins, shell::view_switch::View};
use eframe::egui::Context;
use embedded_lab::desktop::Board;
use std::{collections::BTreeSet, ops::Range};

/// The pins in the open file.
#[derive(Default)]
pub(crate) struct PinLinks {
    pins: Pins,
    /// The revision, the board and the tab that this was read for.
    read: Option<(u64, Board, String)>,
    /// Where the file names pins, and what the wiring calls them.
    uses: Vec<(Range<usize>, Vec<String>)>,
}

impl App {
    /// The places in a tab that mean what is pointed at now.
    pub(crate) fn lit_pins(&mut self, tab: &str) -> Vec<Range<usize>> {
        if self.view() != View::Both {
            return Vec::new();
        }
        let board = self.board();
        let now = (self.libraries.revision, board, tab.to_owned());
        if self.links.read.as_ref() != Some(&now) {
            self.links.pins.read(self.project.firmware());
            let name = |written: &String| {
                let pin = embedded_lab::desktop::board_pin(board.id, written)?;
                Some([self.canvas.other_name(&pin).map(str::to_owned), Some(pin)].into_iter().flatten())
            };
            let uses = self.links.pins.uses(tab).into_iter();
            let named = uses.map(|(at, pins)| (at, pins.iter().filter_map(name).flatten().collect::<Vec<_>>()));
            self.links.uses = named.filter(|(_, pins)| !pins.is_empty()).collect();
            self.links.read = Some(now);
        }
        let mut pins = self.canvas.pointed(self.wiring);
        if pins.is_empty() {
            pins = self.canvas.called.iter().cloned().collect::<BTreeSet<_>>();
        }
        let lit = self.links.uses.iter().filter(|(_, names)| names.iter().any(|name| pins.contains(name)));
        lit.map(|(at, _)| at.clone()).collect()
    }

    /// Tell the wiring what the code points at: the pin below the pointer, or else at the caret.
    pub(crate) fn call_pins(&mut self, ctx: &Context, tab: &str) {
        let caret = (!self.wiring).then(|| self.editor.selection(tab).start);
        let at =
            |place: usize| self.links.uses.iter().find(|(range, _)| range.start <= place && place <= range.end);
        let called = [self.editor.over, caret].into_iter().flatten().find_map(at);
        let called =
            called.filter(|_| self.view() == View::Both).map(|(_, pins)| pins.clone()).unwrap_or_default();
        if self.canvas.called != called {
            self.canvas.called = called;
            ctx.request_repaint();
        }
    }
}
