//! Which functions wait for which, and what the registers were in each of them.
use super::symbols::{Function, Reader, Symbols};
use gimli::{
    CfaRule, EvaluationResult, Expression, Location, Operation, Piece, Register, RegisterRule, UnwindContext,
    UnwindSection as _, Value,
};
use siflux_avr::Avr;

/// Deep enough for any sketch. Endless recursion runs out of memory before that on most chips.
const DEPTH: usize = 200;
/// The compiler's number for the stack pointer, and for the return address.
const SP: u16 = 32;
const RETURN: u16 = 36;
/// Where the compiler puts RAM and EEPROM in its single address space. Flash is at zero.
const DATA: u64 = 0x80_0000;
const EEPROM: u64 = 0x81_0000;
/// Furthest that hand-written code keeps its return address from the top of the stack.
const SCAN: u16 = 40;

/// A function that has not returned yet.
#[derive(Clone, Debug)]
pub(super) struct Frame {
    /// The next instruction in this function.
    pub pc: u32,
    /// An address in the statement that is being executed. It differs from `pc` when a call was
    /// the last instruction of a statement.
    pub at: u32,
    /// The stack pointer once this function has returned.
    pub base: u16,
    registers: [u8; 32],
    sp: u16,
}

/// Where a value is.
#[derive(Debug)]
pub(super) enum Place {
    Ram(u16),
    Flash(u32),
    Eeprom(u32),
    /// The bytes that are known, for values that are not in one piece of memory.
    Bytes(Vec<Option<u8>>),
}

impl Place {
    /// `size` bytes of the value, or nothing if one of them is unknown.
    pub fn read(&self, avr: &Avr, offset: usize, size: usize) -> Option<Vec<u8>> {
        let byte = |i: usize| match self {
            Self::Ram(at) => avr.peek(at.checked_add(i.try_into().ok()?)?),
            Self::Flash(at) => avr.flash().get(*at as usize + i).copied(),
            Self::Eeprom(at) => avr.eeprom().get(*at as usize + i).copied(),
            Self::Bytes(bytes) => bytes.get(i).copied().flatten(),
        };
        (offset..offset.checked_add(size)?).map(byte).collect()
    }

    /// The part of this value that starts `offset` bytes in.
    pub fn part(&self, offset: usize) -> Self {
        match self {
            Self::Ram(at) => Self::Ram(at.wrapping_add(offset as u16)),
            Self::Flash(at) => Self::Flash(at.wrapping_add(offset as u32)),
            Self::Eeprom(at) => Self::Eeprom(at.wrapping_add(offset as u32)),
            Self::Bytes(bytes) => Self::Bytes(bytes.get(offset..).unwrap_or_default().to_vec()),
        }
    }
}

/// A return address as the chip stores it, as a byte address.
fn return_address(avr: &Avr, first: u16) -> Option<u32> {
    let mut words = 0;
    for i in 0..avr.return_size() {
        words = words << 8 | u32::from(avr.peek(first.checked_add(i)?)?);
    }
    words.checked_mul(2).filter(|&at| at != 0 && (at as usize) < avr.flash().len())
}

/// Whether the instruction before this address calls code that starts shortly before `pc`.
fn follows_call(avr: &Avr, at: u32, pc: u32) -> bool {
    const REACH: u32 = 2048;
    let word = |at: Option<u32>| avr.instruction(at?).map(|i| i.word);
    let near = |target: u32| target <= pc && pc - target < REACH;
    let Some(last) = word(at.checked_sub(2)) else { return false };
    let long = word(at.checked_sub(4)).is_some_and(|first| {
        let high = u32::from(first >> 3 & 0x3e | first & 1) << 16;
        first & 0xfe0e == 0x940e && near(2 * (high | u32::from(last)))
    });
    let relative = i64::from(at) + 2 * i64::from((last << 4) as i16 >> 4);
    let short = last & 0xf000 == 0xd000 && near(relative.rem_euclid(avr.flash().len() as i64) as u32);
    long || short || matches!(last, 0x9509 | 0x9519)
}

impl Frame {
    /// The function that is running now.
    pub fn top(avr: &Avr) -> Self {
        let registers = *avr.registers();
        Self { pc: avr.pc(), at: avr.pc(), base: avr.sp(), registers, sp: avr.sp() }
    }

    fn register(&self, number: u16) -> Option<u8> {
        self.registers.get(usize::from(number)).copied()
    }

    /// The compiler names a pointer in two registers after the first one.
    fn pointer(&self, number: u16) -> Option<u16> {
        if number == SP {
            return Some(self.sp);
        }
        Some(u16::from_le_bytes([self.register(number)?, self.register(number.checked_add(1)?)?]))
    }

    /// Follow the last instructions of a function, which the compiler does not describe. Returns
    /// the registers and the place of the return address, or nothing in the middle of a function.
    fn leaving(&self, avr: &Avr) -> Option<([u8; 32], u16)> {
        let (mut registers, mut sp, mut at) = (self.registers, self.sp, self.pc);
        let mut borrow = false;
        // 32 registers, a few special ones, and the steps that free the variables.
        for _ in 0..48 {
            let instruction = avr.instruction(at)?;
            at += instruction.size;
            let word = instruction.word;
            let constant = (word >> 4 & 0xf0 | word & 15) as u8;
            match word {
                // ret and reti
                0x9508 | 0x9518 => return Some((registers, sp.checked_add(1)?)),
                // out SPH, r29 and out SPL, r28
                0xbfde => sp = sp & 0xff | u16::from(registers[29]) << 8,
                0xbfcd => sp = sp & 0xff00 | u16::from(registers[28]),
                // in r0, SREG and cli and out SREG, r0
                0xb60f | 0x94f8 | 0xbe0f => {}
                // pop
                _ if word & 0xfe0f == 0x900f => {
                    sp = sp.checked_add(1)?;
                    registers[usize::from(word >> 4 & 31)] = avr.peek(sp)?;
                }
                // adiw r28 and subi r28 and sbci r29
                _ if word & 0xff30 == 0x9620 => {
                    let y = u16::from_le_bytes([registers[28], registers[29]]);
                    let y = y.wrapping_add(word >> 2 & 0x30 | word & 15).to_le_bytes();
                    registers[28..30].copy_from_slice(&y);
                }
                _ if word & 0xf0f0 == 0x50c0 => (registers[28], borrow) = registers[28].overflowing_sub(constant),
                _ if word & 0xf0f0 == 0x40d0 => {
                    registers[29] = registers[29].wrapping_sub(constant).wrapping_sub(borrow.into());
                }
                _ => return None,
            }
        }
        None
    }

    /// Special registers that an interrupt handler has saved, which the compiler does not describe.
    fn saved_specials(&self, avr: &Avr, start: u32) -> u16 {
        let (mut at, mut special, mut count) = (start, false, 0);
        while at < self.at
            && let Some(i) = avr.instruction(at)
        {
            // push r0 right after in r0
            count += u16::from(special && i.word == 0x920f);
            special = i.word & 0xf9f0 == 0xb000;
            at += i.size;
        }
        count
    }

    /// Fill in `base` and return the function that called this one.
    fn caller(&mut self, symbols: &Symbols, avr: &Avr, function: Option<&Function>) -> Option<Self> {
        let size = avr.return_size();
        let mut next = self.clone();
        let from = if let Some((registers, from)) = self.leaving(avr) {
            next.registers = registers;
            from
        } else {
            let (sections, mut context) = (gimli::BaseAddresses::default(), UnwindContext::new());
            let row = symbols.frames.unwind_info_for_address(
                &sections,
                &mut context,
                self.at.into(),
                gimli::DebugFrame::cie_from_offset,
            );
            if let Ok(row) = row {
                let CfaRule::RegisterAndOffset { register, offset } = row.cfa() else { return None };
                let base = i64::from(self.pointer(register.0)?).checked_add(*offset)?;
                let handler = function.filter(|f| f.is_interrupt());
                let specials = handler.map_or(0, |f| self.saved_specials(avr, f.start));
                let mut from = None;
                for (register, rule) in row.registers() {
                    let RegisterRule::Offset(offset) = rule else { continue };
                    // Only what was pushed before the special registers is further away than it says.
                    let early = matches!(register.0, 0 | 1 | RETURN);
                    let at = base.checked_add(*offset)?.checked_add(if early { specials.into() } else { 0 })?;
                    let at = at.try_into().ok()?;
                    if register.0 == RETURN {
                        from = Some(at);
                    } else if let Some(saved) = next.registers.get_mut(usize::from(register.0)) {
                        *saved = avr.peek(at)?;
                    }
                }
                from?
            } else {
                // Hand-written code says nothing about its stack.
                let mut places = (1..SCAN).filter_map(|i| self.sp.checked_add(i));
                places.find(|&at| return_address(avr, at).is_some_and(|to| follows_call(avr, to, self.pc)))?
            }
        };
        self.base = from.checked_add(size - 1)?;
        next.pc = return_address(avr, from)?;
        next.at = next.pc;
        next.sp = self.base;
        Some(next)
    }

    /// All functions that have not returned, the running one first.
    pub fn all(self, symbols: &Symbols, avr: &Avr) -> Vec<Self> {
        let mut frames = vec![];
        let mut next = Some(self);
        while let Some(mut frame) = next
            && frames.len() < DEPTH
        {
            let function = symbols.function_at(frame.at).map(|f| &symbols.functions[f]);
            next = frame.caller(symbols, avr, function).filter(|_| function.is_none_or(|f| f.name != "main"));
            // An interrupt can come at any instruction, but a call belongs to the statement before.
            if let Some(next) = next.as_mut().filter(|_| !function.is_some_and(Function::is_interrupt)) {
                next.at -= 1;
            }
            frames.push(frame);
        }
        frames
    }
}

/// Works out where the compiler put things, for one function and those that wait for it.
#[derive(Clone, Copy)]
pub(super) struct Finder<'f, 'a> {
    pub symbols: &'f Symbols<'a>,
    pub avr: &'f Avr,
    /// The function of interest first, then its callers.
    pub frames: &'f [Frame],
}

impl<'a> Finder<'_, 'a> {
    /// The registers that an expression reads, if it only reads registers.
    pub fn registers(&self, unit: usize, expression: Expression<Reader<'a>>) -> u32 {
        let mut mask = 0u32;
        let mut operations = expression.operations(self.symbols.units[unit].encoding());
        while let Ok(Some(operation)) = operations.next() {
            mask |= match operation {
                Operation::Register { register: Register(n @ 0..32) } => 1 << n,
                Operation::RegisterOffset { register: Register(n @ 0..31), .. } => 3 << n,
                _ => 0,
            };
        }
        mask
    }

    fn pieces(&self, unit: usize, expression: Expression<Reader<'a>>) -> Option<Vec<Piece<Reader<'a>>>> {
        let frame = self.frames.first()?;
        let mut evaluation = expression.evaluation(self.symbols.units[unit].encoding());
        evaluation.set_max_iterations(1000);
        let mut step = evaluation.evaluate().ok()?;
        loop {
            step = match step {
                EvaluationResult::Complete => return Some(evaluation.result()),
                EvaluationResult::RequiresRegister { register: Register(n), .. } => {
                    evaluation.resume_with_register(Value::Generic(frame.pointer(n)?.into()))
                }
                EvaluationResult::RequiresFrameBase => {
                    let function = &self.symbols.functions[self.symbols.function_at(frame.at)?];
                    let (unit, base, _) =
                        self.symbols.expression(function.entry, gimli::DW_AT_frame_base, frame.at)?;
                    // The base of a base would never end.
                    let mut operations = base.operations(self.symbols.units[unit].encoding());
                    if matches!(operations.next().ok()?, Some(Operation::FrameOffset { .. })) {
                        return None;
                    }
                    evaluation.resume_with_frame_base(self.number(unit, base)?)
                }
                EvaluationResult::RequiresCallFrameCfa => evaluation.resume_with_call_frame_cfa(frame.base.into()),
                EvaluationResult::RequiresRelocatedAddress(at) => evaluation.resume_with_relocated_address(at),
                EvaluationResult::RequiresMemory { address, size, .. } => {
                    let bytes = Place::Ram(address as u16).read(self.avr, 0, size.into())?;
                    let value = bytes.iter().rev().fold(0, |value, &byte| value << 8 | u64::from(byte));
                    evaluation.resume_with_memory(Value::Generic(value))
                }
                EvaluationResult::RequiresEntryValue(expression) => {
                    evaluation.resume_with_entry_value(Value::Generic(self.argument(unit, expression)?))
                }
                _ => return None,
            }
            .ok()?;
        }
    }

    /// What a register held when the function started, as its caller remembers it.
    fn argument(&self, unit: usize, expression: Expression<Reader<'a>>) -> Option<u64> {
        let mut operations = expression.operations(self.symbols.units[unit].encoding());
        let Some(Operation::Register { register }) = operations.next().ok()? else { return None };
        let caller = self.frames.get(1)?;
        let function = &self.symbols.functions[self.symbols.function_at(caller.at)?];
        let site = *function.sites.get(&caller.pc)?;
        let value = self.symbols.argument(site, register.0)?;
        Self { frames: &self.frames[1..], ..*self }.number(site.0, value)
    }

    /// The number that an expression stands for.
    fn number(&self, unit: usize, expression: Expression<Reader<'a>>) -> Option<u64> {
        match self.pieces(unit, expression)?.first()?.location {
            Location::Address { address } => Some(address & 0xffff),
            Location::Value { value } => value.to_u64(u64::MAX).ok(),
            Location::Register { register } => Some(self.frames[0].pointer(register.0)?.into()),
            _ => None,
        }
    }

    /// Where a variable is. `None` means that it is nowhere at this point.
    pub fn place(&self, unit: usize, expression: Expression<Reader<'a>>) -> Option<Place> {
        // Only a fixed address names its kind of memory. All others come from pointers to RAM.
        let first = expression.operations(self.symbols.units[unit].encoding()).next().ok()?;
        let fixed = matches!(first, Some(Operation::Address { .. }));
        let pieces = self.pieces(unit, expression)?;
        if let [piece] = &pieces[..]
            && let Location::Address { address } = piece.location
            && piece.size_in_bits.is_none()
        {
            return match address {
                // The linker moves what it dropped to zero.
                0 if fixed => None,
                EEPROM.. if fixed => Some(Place::Eeprom((address - EEPROM) as u32)),
                ..DATA if fixed => Some(Place::Flash(address as u32)),
                _ => Some(Place::Ram(address as u16)),
            };
        }
        let mut bytes = vec![];
        for piece in &pieces {
            let size = piece.size_in_bits.map(|bits| (bits / 8).min(1 << 16) as usize);
            match &piece.location {
                Location::Register { register: Register(n) } => {
                    // A single register stands for the ones after it as well.
                    let count = size.unwrap_or(8).min(32) as u16;
                    bytes.extend((0..count).map(|i| self.frames[0].register(n.checked_add(i)?)));
                }
                Location::Address { address } => {
                    let place = Place::Ram(*address as u16);
                    bytes.extend((0..size?).map(|i| Some(place.read(self.avr, i, 1)?[0])));
                }
                Location::Value { value } => {
                    let value = value.to_u64(u64::MAX).ok()?;
                    bytes.extend(value.to_le_bytes().into_iter().take(size.unwrap_or(8)).map(Some));
                }
                Location::Bytes { value } => bytes.extend(value.slice().iter().copied().map(Some)),
                _ => bytes.extend((0..size.unwrap_or(0)).map(|_| None)),
            }
        }
        bytes.iter().any(Option::is_some).then_some(Place::Bytes(bytes))
    }
}
