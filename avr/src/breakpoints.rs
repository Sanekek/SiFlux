//! Breakpoints replace the decoded instruction, so a program runs at full speed between them.
use crate::{Avr, decode::Op};
use std::collections::BTreeSet;

impl Avr {
    /// Stop `run` whenever the program is about to execute one of these byte addresses. Replaces
    /// all earlier breakpoints. Addresses outside the program are ignored.
    pub fn set_breakpoints(&mut self, addresses: &BTreeSet<u32>) {
        for (at, op) in std::mem::take(&mut self.replaced) {
            self.code[at as usize] = op;
        }
        let end = self.code.len() as u32;
        for at in addresses.iter().map(|a| a / 2).take_while(|&a| a < end) {
            // A counting loop would skip most rounds past a breakpoint inside it.
            for start in at.saturating_sub(3)..at {
                if let Some((plain, length)) = self.code[start as usize].plain()
                    && start + length >= at
                {
                    self.replace(start, plain);
                }
            }
            let long = self.code[at as usize].words() == 2;
            self.replace(at, Op::Stop { long });
        }
        self.passing = self.passing.filter(|at| self.replaced.contains_key(at));
    }

    fn replace(&mut self, at: u32, op: Op) {
        let old = std::mem::replace(&mut self.code[at as usize], op);
        // Only the first one is the instruction of the program.
        self.replaced.entry(at).or_insert(old);
    }

    /// Execute the instruction under a breakpoint that was reported before. Returns false if this
    /// one is new.
    pub(crate) fn pass_breakpoint(&mut self) -> bool {
        if self.passing != Some(self.pc) {
            self.passing = Some(self.pc);
            return false;
        }
        self.passing = None;
        let at = self.pc as usize;
        let stop = std::mem::replace(&mut self.code[at], self.replaced[&self.pc]);
        self.deadline = self.cycle + 1;
        self.execute();
        self.code[at] = stop;
        true
    }
}
