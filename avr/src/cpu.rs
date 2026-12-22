//! Instructions, flags and cycle counts, from the AVR instruction set manual.
use crate::{
    Avr, Error,
    decode::Op,
    flag::{C, H, I, N, S, T, V, Z},
};

/// `flag` if the condition holds.
#[inline(always)]
const fn when(on: bool, flag: u8) -> u8 {
    on as u8 * flag
}

/// N, Z, V and S for a result, with the overflow in bit 8 of the index.
static SIGNS: [u8; 0x200] = {
    let mut table = [0; 0x200];
    let mut i = 0;
    while i < table.len() {
        let (negative, overflow) = (i & 0x80 != 0, i & 0x100 != 0);
        let sign = when(negative, N) | when(overflow, V) | when(negative != overflow, S);
        table[i] = sign | when(i & 0xff == 0, Z);
        i += 1;
    }
    table
};

/// N, Z, V and S for a result. The top bit of `overflow` counts.
#[inline(always)]
fn signs(result: u8, overflow: u8) -> u8 {
    SIGNS[usize::from(result) | usize::from(overflow >> 7) << 8]
}

/// All arithmetic flags. The carries out of bits 7 and 3 become C and H.
#[inline(always)]
fn arithmetic(result: u8, carries: u8, overflow: u8) -> (u8, u8) {
    (result, signs(result, overflow) | carries >> 7 | (carries & 8) << 2)
}

#[inline(always)]
fn add(a: u8, b: u8, carry: u8) -> (u8, u8) {
    let r = a.wrapping_add(b).wrapping_add(carry);
    arithmetic(r, a & b | (a | b) & !r, (a ^ r) & (b ^ r))
}

#[inline(always)]
fn subtract(a: u8, b: u8, carry: u8) -> (u8, u8) {
    let r = a.wrapping_sub(b).wrapping_sub(carry);
    arithmetic(r, !a & b | (!a | b) & r, (a ^ b) & (a ^ r))
}

/// Subtract with carry. Z only survives, so that a multi-byte comparison is equal when every byte is.
#[inline(always)]
fn subtract_more(a: u8, b: u8, sreg: u8) -> (u8, u8) {
    let (r, flags) = subtract(a, b, sreg & C);
    (r, flags & (sreg | !Z))
}

#[inline(always)]
fn logic(value: u8) -> (u8, u8) {
    (value, signs(value, 0))
}

/// A shifted value. V is N xor C.
#[inline(always)]
fn shift(value: u8, carry: u8) -> (u8, u8) {
    (value, signs(value, value ^ carry << 7) | carry)
}

/// A 16-bit result. Bit 15 of `carry` and `overflow` are the flags.
#[inline(always)]
const fn word(value: u16, carry: u16, overflow: u16) -> (u16, u8) {
    let (overflow, negative) = (overflow >> 15 != 0, value >> 15 != 0);
    let sign = when(negative, N) | when(overflow, V) | when(negative != overflow, S);
    (value, when(carry >> 15 != 0, C) | when(value == 0, Z) | sign)
}

#[inline(always)]
const fn product(value: u16, carry: u16) -> (u16, u8) {
    (value, when(carry & 1 != 0, C) | when(value == 0, Z))
}

const ARITHMETIC: u8 = C | Z | N | V | S | H;
const LOGIC: u8 = Z | N | V | S;
const SHIFT: u8 = C | Z | N | V | S;

/// Registers r0 to r31. The mask keeps every index in range.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Registers(pub [u8; 32]);

impl Registers {
    #[inline(always)]
    fn get(&self, r: u8) -> u8 {
        self.0[usize::from(r & 31)]
    }

    #[inline(always)]
    fn set(&mut self, d: u8, value: u8) {
        self.0[usize::from(d & 31)] = value;
    }

    #[inline(always)]
    fn pair(&self, r: u8) -> u16 {
        u16::from_le_bytes([self.get(r), self.get(r + 1)])
    }

    #[inline(always)]
    fn set_pair(&mut self, d: u8, value: u16) {
        let [low, high] = value.to_le_bytes();
        self.set(d, low);
        self.set(d + 1, high);
    }
}

impl Avr {
    #[cold]
    pub(crate) fn fail(&mut self, fault: Error) {
        self.fault = Some(fault);
        self.deadline = 0;
    }

    #[inline(always)]
    fn is_ram(&self, address: u16) -> bool {
        address.wrapping_sub(self.ram_start) <= self.ram_last
    }

    /// Everything a load can reach except RAM.
    #[inline(never)]
    fn load_other(&mut self, address: u16, at: u64) -> u8 {
        if address < self.ram_start {
            return self.read_io(address, at);
        }
        self.fail(Error::Memory { at: 2 * self.pc.wrapping_sub(1), address });
        0
    }

    #[inline(never)]
    fn store_other(&mut self, address: u16, value: u8, at: u64) {
        if address < self.ram_start {
            return self.write_io(address, value, at);
        }
        self.fail(Error::Memory { at: 2 * self.pc.wrapping_sub(1), address });
    }

    #[inline(always)]
    fn push(&mut self, value: u8) {
        let sp = self.sp;
        if self.is_ram(sp) {
            self.data[usize::from(sp)] = value;
            self.sp = sp - 1;
        } else {
            self.fail(Error::Stack { at: 2 * self.pc.wrapping_sub(1), sp });
        }
    }

    #[inline(always)]
    fn pop(&mut self) -> u8 {
        let sp = self.sp.wrapping_add(1);
        if self.is_ram(sp) {
            self.sp = sp;
            self.data[usize::from(sp)]
        } else {
            self.fail(Error::Stack { at: 2 * self.pc.wrapping_sub(1), sp });
            0
        }
    }

    pub(crate) fn push_pc(&mut self, pc: u32) {
        let [low, high, top, _] = pc.to_le_bytes();
        self.push(low);
        self.push(high);
        if self.spec.long_pc {
            self.push(top);
        }
    }

    fn pop_pc(&mut self) -> u32 {
        let top = if self.spec.long_pc { self.pop() } else { 0 };
        let high = self.pop();
        let low = self.pop();
        u32::from_le_bytes([low, high, top, 0]) & (self.spec.flash as u32 / 2 - 1)
    }

    /// Replace the status register. Setting I delays interrupts by one instruction.
    pub(crate) fn set_sreg(&mut self, value: u8, at: u64) {
        if value & !self.sreg & I != 0 {
            self.enabled_at = at;
            if self.irq != 0 {
                self.deadline = 0;
            }
        }
        self.sreg = value;
    }

    /// Word address in Z, with EIND above it.
    fn indirect(&self, z: u16, far: bool) -> u32 {
        let bank = if far { u32::from(self.eind) << 16 } else { 0 };
        (u32::from(z) | bank) & (self.spec.flash as u32 / 2 - 1)
    }

    /// Run instructions until the deadline.
    ///
    /// The state that every instruction changes lives in local variables, so that it can stay in
    /// machine registers. `outside!` puts it back around calls that look at it.
    pub(crate) fn execute(&mut self) {
        let code = std::mem::take(&mut self.code);
        let mut r = self.registers;
        let (mut pc, mut cycle, mut sreg, mut deadline) = (self.pc, self.cycle, self.sreg, self.deadline);

        macro_rules! outside {
            ($call:expr) => {{
                (self.pc, self.cycle, self.sreg) = (pc, cycle, sreg);
                let value = $call;
                (cycle, sreg, deadline) = (self.cycle, self.sreg, self.deadline);
                value
            }};
        }
        macro_rules! flags {
            ($affected:expr, $result:expr) => {{
                let (value, flags) = $result;
                sreg = sreg & !$affected | flags;
                value
            }};
        }
        // A two-cycle load reaches the bus in its second cycle, and a store at its end.
        macro_rules! load {
            ($address:expr) => {{
                let address: u16 = $address;
                if self.is_ram(address) {
                    self.data[usize::from(address)]
                } else if address < 0x20 {
                    r.get(address as u8)
                } else {
                    outside!(self.load_other(address, cycle + 1))
                }
            }};
        }
        macro_rules! store {
            ($address:expr, $value:expr) => {{
                let (address, value): (u16, u8) = ($address, $value);
                if self.is_ram(address) {
                    self.data[usize::from(address)] = value;
                } else if address < 0x20 {
                    r.set(address as u8, value);
                } else {
                    outside!(self.store_other(address, value, cycle + 2));
                }
            }};
        }
        // Each skipped word takes a cycle.
        macro_rules! skip_if {
            ($condition:expr) => {
                if $condition {
                    let words = code.get(pc as usize).map_or(1, |op| op.words());
                    pc += words;
                    cycle += u64::from(words);
                }
            };
        }
        // Rounds of an empty counting loop that fit before the deadline. One whole round is left
        // to run normally, so that the flags are right.
        macro_rules! spin {
            ($count:expr, $limit:expr, $cycles:expr) => {{
                let left = if $count == 0 { $limit } else { u64::from($count) } - 1;
                let rounds = left.min(((deadline - cycle) / $cycles).saturating_sub(1));
                cycle += rounds * $cycles;
                rounds
            }};
        }

        while cycle < deadline {
            let Some(&op) = code.get(pc as usize) else {
                self.fail(Error::Lost { at: 2 * pc });
                break;
            };
            pc += 1;
            let mut cycles = 1;
            match op {
                Op::Nop => {}
                Op::Add { d, r: s } => {
                    let value = flags!(ARITHMETIC, add(r.get(d), r.get(s), 0));
                    r.set(d, value);
                }
                Op::Adc { d, r: s } => {
                    let value = flags!(ARITHMETIC, add(r.get(d), r.get(s), sreg & C));
                    r.set(d, value);
                }
                Op::Sub { d, r: s } => {
                    let value = flags!(ARITHMETIC, subtract(r.get(d), r.get(s), 0));
                    r.set(d, value);
                }
                Op::Subi { d, k } => {
                    let value = flags!(ARITHMETIC, subtract(r.get(d), k, 0));
                    r.set(d, value);
                }
                Op::Sbc { d, r: s } => {
                    let value = flags!(ARITHMETIC, subtract_more(r.get(d), r.get(s), sreg));
                    r.set(d, value);
                }
                Op::Sbci { d, k } => {
                    let value = flags!(ARITHMETIC, subtract_more(r.get(d), k, sreg));
                    r.set(d, value);
                }
                Op::Cp { d, r: s } => {
                    flags!(ARITHMETIC, subtract(r.get(d), r.get(s), 0));
                }
                Op::Cpi { d, k } => {
                    flags!(ARITHMETIC, subtract(r.get(d), k, 0));
                }
                Op::Cpc { d, r: s } => {
                    flags!(ARITHMETIC, subtract_more(r.get(d), r.get(s), sreg));
                }
                Op::And { d, r: s } => {
                    let value = flags!(LOGIC, logic(r.get(d) & r.get(s)));
                    r.set(d, value);
                }
                Op::Andi { d, k } => {
                    let value = flags!(LOGIC, logic(r.get(d) & k));
                    r.set(d, value);
                }
                Op::Or { d, r: s } => {
                    let value = flags!(LOGIC, logic(r.get(d) | r.get(s)));
                    r.set(d, value);
                }
                Op::Ori { d, k } => {
                    let value = flags!(LOGIC, logic(r.get(d) | k));
                    r.set(d, value);
                }
                Op::Eor { d, r: s } => {
                    let value = flags!(LOGIC, logic(r.get(d) ^ r.get(s)));
                    r.set(d, value);
                }
                Op::Mov { d, r: s } => r.set(d, r.get(s)),
                Op::Movw { d, r: s } => r.set_pair(d, r.pair(s)),
                Op::Ldi { d, k } => r.set(d, k),
                Op::Com { d } => {
                    let value = !r.get(d);
                    r.set(d, flags!(SHIFT, (value, signs(value, 0) | C)));
                }
                Op::Neg { d } => {
                    let value = flags!(ARITHMETIC, subtract(0, r.get(d), 0));
                    r.set(d, value);
                }
                Op::Swap { d } => r.set(d, r.get(d).rotate_left(4)),
                Op::Inc { d } => {
                    let value = r.get(d).wrapping_add(1);
                    r.set(d, flags!(LOGIC, (value, signs(value, if value == 0x80 { 0x80 } else { 0 }))));
                }
                Op::Dec { d } | Op::SpinDec { d } => {
                    if let Op::SpinDec { .. } = op {
                        let rounds = spin!(r.get(d), 0x100, 3);
                        r.set(d, r.get(d).wrapping_sub(rounds as u8));
                    }
                    let value = r.get(d).wrapping_sub(1);
                    r.set(d, flags!(LOGIC, (value, signs(value, if value == 0x7f { 0x80 } else { 0 }))));
                }
                Op::Asr { d } => {
                    let value = r.get(d);
                    r.set(d, flags!(SHIFT, shift(value >> 1 | value & 0x80, value & 1)));
                }
                Op::Lsr { d } => {
                    let value = r.get(d);
                    r.set(d, flags!(SHIFT, shift(value >> 1, value & 1)));
                }
                Op::Ror { d } => {
                    let value = r.get(d);
                    r.set(d, flags!(SHIFT, shift(value >> 1 | (sreg & C) << 7, value & 1)));
                }
                Op::Adiw { d, k } => {
                    let a = r.pair(d);
                    let value = a.wrapping_add(u16::from(k));
                    r.set_pair(d, flags!(SHIFT, word(value, a & !value, !a & value)));
                    cycles = 2;
                }
                Op::Sbiw { d, k } => {
                    let a = r.pair(d);
                    let value = a.wrapping_sub(u16::from(k));
                    r.set_pair(d, flags!(SHIFT, word(value, !a & value, a & !value)));
                    cycles = 2;
                }
                Op::SpinSbiw { d } => {
                    let rounds = spin!(r.pair(d), 0x10000, 4);
                    let a = r.pair(d).wrapping_sub(rounds as u16);
                    let value = a.wrapping_sub(1);
                    r.set_pair(d, flags!(SHIFT, word(value, !a & value, a & !value)));
                    cycles = 2;
                }
                Op::SpinSubi { d, middle, high } => {
                    let count = u32::from_le_bytes([r.get(d), r.get(middle), r.get(high), 0]);
                    let rounds = spin!(count, 0x100_0000, 5);
                    let bytes = count.wrapping_sub(rounds as u32).to_le_bytes();
                    r.set(middle, bytes[1]);
                    r.set(high, bytes[2]);
                    r.set(d, flags!(ARITHMETIC, subtract(bytes[0], 1, 0)));
                }
                Op::Mul { d, r: s } => {
                    let value = u16::from(r.get(d)) * u16::from(r.get(s));
                    r.set_pair(0, flags!(C | Z, product(value, value >> 15)));
                    cycles = 2;
                }
                Op::Muls { d, r: s } => {
                    let value = (i16::from(r.get(d) as i8) * i16::from(r.get(s) as i8)) as u16;
                    r.set_pair(0, flags!(C | Z, product(value, value >> 15)));
                    cycles = 2;
                }
                Op::Mulsu { d, r: s } => {
                    let value = i16::from(r.get(d) as i8).wrapping_mul(i16::from(r.get(s))) as u16;
                    r.set_pair(0, flags!(C | Z, product(value, value >> 15)));
                    cycles = 2;
                }
                Op::Fmul { d, r: s } => {
                    let value = u16::from(r.get(d)) * u16::from(r.get(s));
                    r.set_pair(0, flags!(C | Z, product(value << 1, value >> 15)));
                    cycles = 2;
                }
                Op::Fmuls { d, r: s } => {
                    let value = (i16::from(r.get(d) as i8) * i16::from(r.get(s) as i8)) as u16;
                    r.set_pair(0, flags!(C | Z, product(value << 1, value >> 15)));
                    cycles = 2;
                }
                Op::Fmulsu { d, r: s } => {
                    let value = i16::from(r.get(d) as i8).wrapping_mul(i16::from(r.get(s))) as u16;
                    r.set_pair(0, flags!(C | Z, product(value << 1, value >> 15)));
                    cycles = 2;
                }
                Op::Bset { mask: I } => outside!(self.set_sreg(sreg | I, cycle + 1)),
                Op::Bset { mask } => sreg |= mask,
                Op::Bclr { mask } => sreg &= !mask,
                Op::Bst { d, mask } => sreg = sreg & !T | when(r.get(d) & mask != 0, T),
                Op::Bld { d, mask } => {
                    let on = if sreg & T != 0 { mask } else { 0 };
                    r.set(d, r.get(d) & !mask | on);
                }
                Op::Branch { mask, set, to } => {
                    if (sreg & mask != 0) == set {
                        pc = to;
                        cycles = 2;
                    }
                }
                Op::Cpse { d, r: s } => skip_if!(r.get(d) == r.get(s)),
                Op::Skip { r: s, mask, set } => skip_if!((r.get(s) & mask != 0) == set),
                Op::SkipIo { a, mask, set } => {
                    let value = outside!(self.read_io(u16::from(a), cycle));
                    skip_if!((value & mask != 0) == set);
                }
                Op::SetIo { a, mask, set } => {
                    outside!(self.write_io_bit(u16::from(a), mask, set, cycle + 2));
                    cycles = 2;
                }
                Op::In { d, a } => r.set(d, outside!(self.read_io(u16::from(a), cycle))),
                Op::Out { a, r: s } => outside!(self.write_io(u16::from(a), r.get(s), cycle + 1)),
                Op::Lds { d, a } => {
                    r.set(d, load!(a));
                    pc += 1;
                    cycles = 2;
                }
                Op::Sts { a, r: s } => {
                    store!(a, r.get(s));
                    pc += 1;
                    cycles = 2;
                }
                Op::Ld { d, p, q } => {
                    r.set(d, load!(r.pair(p).wrapping_add(u16::from(q))));
                    cycles = 2;
                }
                Op::LdInc { d, p } => {
                    let address = r.pair(p);
                    r.set_pair(p, address.wrapping_add(1));
                    r.set(d, load!(address));
                    cycles = 2;
                }
                Op::LdDec { d, p } => {
                    let address = r.pair(p).wrapping_sub(1);
                    r.set_pair(p, address);
                    r.set(d, load!(address));
                    cycles = 2;
                }
                Op::St { p, q, r: s } => {
                    store!(r.pair(p).wrapping_add(u16::from(q)), r.get(s));
                    cycles = 2;
                }
                Op::StInc { p, r: s } => {
                    let (address, value) = (r.pair(p), r.get(s));
                    r.set_pair(p, address.wrapping_add(1));
                    store!(address, value);
                    cycles = 2;
                }
                Op::StDec { p, r: s } => {
                    let (address, value) = (r.pair(p).wrapping_sub(1), r.get(s));
                    r.set_pair(p, address);
                    store!(address, value);
                    cycles = 2;
                }
                Op::Push { r: s } => {
                    if self.is_ram(self.sp) {
                        self.data[usize::from(self.sp)] = r.get(s);
                        self.sp -= 1;
                    } else {
                        outside!(self.push(r.get(s)));
                    }
                    cycles = 2;
                }
                Op::Pop { d } => {
                    let sp = self.sp.wrapping_add(1);
                    if self.is_ram(sp) {
                        r.set(d, self.data[usize::from(sp)]);
                        self.sp = sp;
                    } else {
                        outside!(self.pop());
                    }
                    cycles = 2;
                }
                Op::Lpm { d, far, inc } => {
                    let z = u32::from(r.pair(30)) | if far { u32::from(self.rampz) << 16 } else { 0 };
                    let value = self.flash[z as usize & (self.spec.flash - 1)];
                    if inc {
                        r.set_pair(30, (z + 1) as u16);
                        if far {
                            self.rampz = ((z + 1) >> 16) as u8;
                        }
                    }
                    r.set(d, value);
                    cycles = 3;
                }
                Op::Rjmp { to } => {
                    pc = to;
                    cycles = 2;
                }
                Op::Jmp { to } => {
                    pc = to;
                    cycles = 3;
                }
                Op::Rcall { to } => {
                    outside!(self.push_pc(pc));
                    pc = to;
                    cycles = 3 + self.long_pc;
                }
                Op::Call { to } => {
                    outside!(self.push_pc(pc + 1));
                    pc = to;
                    cycles = 4 + self.long_pc;
                }
                Op::Ijmp { far } => {
                    pc = self.indirect(r.pair(30), far);
                    cycles = 2;
                }
                Op::Icall { far } => {
                    outside!(self.push_pc(pc));
                    pc = self.indirect(r.pair(30), far);
                    cycles = 3 + self.long_pc;
                }
                Op::Ret => {
                    pc = outside!(self.pop_pc());
                    cycles = 4 + self.long_pc;
                }
                Op::Reti => {
                    cycles = 4 + self.long_pc;
                    pc = outside!({
                        self.set_sreg(sreg | I, cycle + cycles);
                        self.pop_pc()
                    });
                }
                Op::Sleep => outside!(self.sleep(cycle + 1)),
                Op::Wdr => outside!(self.feed_watchdog(cycle + 1)),
                // Without a debugger attached BREAK does nothing.
                Op::Break => {}
                Op::Spm => outside!(self.fail(Error::SelfProgramming { at: 2 * (pc - 1) })),
                Op::Invalid => outside!(self.fail(Error::Instruction { at: 2 * (pc - 1) })),
                Op::Stop { .. } => {
                    pc -= 1;
                    self.stopped = true;
                    break;
                }
            }
            cycle += cycles;
        }
        self.code = code;
        self.registers = r;
        (self.pc, self.cycle, self.sreg) = (pc, cycle, sreg);
    }
}
