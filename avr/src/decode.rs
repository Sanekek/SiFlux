//! Machine words to instructions, once per program instead of once per step.

/// One decoded instruction. Jump and branch targets are absolute word addresses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Op {
    Invalid,
    Nop,
    Add {
        d: u8,
        r: u8,
    },
    Adc {
        d: u8,
        r: u8,
    },
    Sub {
        d: u8,
        r: u8,
    },
    Sbc {
        d: u8,
        r: u8,
    },
    And {
        d: u8,
        r: u8,
    },
    Or {
        d: u8,
        r: u8,
    },
    Eor {
        d: u8,
        r: u8,
    },
    Mov {
        d: u8,
        r: u8,
    },
    Movw {
        d: u8,
        r: u8,
    },
    Cp {
        d: u8,
        r: u8,
    },
    Cpc {
        d: u8,
        r: u8,
    },
    Cpse {
        d: u8,
        r: u8,
    },
    Mul {
        d: u8,
        r: u8,
    },
    Muls {
        d: u8,
        r: u8,
    },
    Mulsu {
        d: u8,
        r: u8,
    },
    Fmul {
        d: u8,
        r: u8,
    },
    Fmuls {
        d: u8,
        r: u8,
    },
    Fmulsu {
        d: u8,
        r: u8,
    },
    Ldi {
        d: u8,
        k: u8,
    },
    Cpi {
        d: u8,
        k: u8,
    },
    Subi {
        d: u8,
        k: u8,
    },
    Sbci {
        d: u8,
        k: u8,
    },
    Andi {
        d: u8,
        k: u8,
    },
    Ori {
        d: u8,
        k: u8,
    },
    Adiw {
        d: u8,
        k: u8,
    },
    Sbiw {
        d: u8,
        k: u8,
    },
    Com {
        d: u8,
    },
    Neg {
        d: u8,
    },
    Swap {
        d: u8,
    },
    Inc {
        d: u8,
    },
    Dec {
        d: u8,
    },
    Asr {
        d: u8,
    },
    Lsr {
        d: u8,
    },
    Ror {
        d: u8,
    },
    Bset {
        mask: u8,
    },
    Bclr {
        mask: u8,
    },
    Bst {
        d: u8,
        mask: u8,
    },
    Bld {
        d: u8,
        mask: u8,
    },
    Branch {
        mask: u8,
        set: bool,
        to: u32,
    },
    Skip {
        r: u8,
        mask: u8,
        set: bool,
    },
    SkipIo {
        a: u8,
        mask: u8,
        set: bool,
    },
    SetIo {
        a: u8,
        mask: u8,
        set: bool,
    },
    In {
        d: u8,
        a: u8,
    },
    Out {
        a: u8,
        r: u8,
    },
    Lds {
        d: u8,
        a: u16,
    },
    Sts {
        a: u16,
        r: u8,
    },
    /// `p` is the low register of X, Y or Z.
    Ld {
        d: u8,
        p: u8,
        q: u8,
    },
    LdInc {
        d: u8,
        p: u8,
    },
    LdDec {
        d: u8,
        p: u8,
    },
    St {
        p: u8,
        q: u8,
        r: u8,
    },
    StInc {
        p: u8,
        r: u8,
    },
    StDec {
        p: u8,
        r: u8,
    },
    Push {
        r: u8,
    },
    Pop {
        d: u8,
    },
    Lpm {
        d: u8,
        far: bool,
        inc: bool,
    },
    Rjmp {
        to: u32,
    },
    Rcall {
        to: u32,
    },
    Jmp {
        to: u32,
    },
    Call {
        to: u32,
    },
    Ijmp {
        far: bool,
    },
    Icall {
        far: bool,
    },
    Ret,
    Reti,
    /// The first instruction of an empty counting loop, which can run many rounds at once.
    SpinDec {
        d: u8,
    },
    SpinSbiw {
        d: u8,
    },
    /// The registers of a 24-bit count, lowest first.
    SpinSubi {
        d: u8,
        middle: u8,
        high: u8,
    },
    Sleep,
    Wdr,
    Spm,
    Break,
    /// Stands in for an instruction with a breakpoint.
    Stop {
        long: bool,
    },
}

impl Op {
    /// A skipped two-word instruction costs an extra cycle.
    pub const fn words(self) -> u32 {
        match self {
            Self::Lds { .. } | Self::Sts { .. } | Self::Jmp { .. } | Self::Call { .. } => 2,
            Self::Stop { long: true } => 2,
            _ => 1,
        }
    }

    /// The registers that this changes, one bit each. A call counts as harmless: what it returns
    /// with is up to the function.
    pub const fn writes(self) -> u32 {
        const fn pair(p: u8) -> u32 {
            3 << p
        }
        match self {
            Self::Add { d, .. }
            | Self::Adc { d, .. }
            | Self::Sub { d, .. }
            | Self::Sbc { d, .. }
            | Self::And { d, .. }
            | Self::Or { d, .. }
            | Self::Eor { d, .. }
            | Self::Mov { d, .. }
            | Self::Ldi { d, .. }
            | Self::Subi { d, .. }
            | Self::Sbci { d, .. }
            | Self::Andi { d, .. }
            | Self::Ori { d, .. }
            | Self::Com { d }
            | Self::Neg { d }
            | Self::Swap { d }
            | Self::Inc { d }
            | Self::Dec { d }
            | Self::Asr { d }
            | Self::Lsr { d }
            | Self::Ror { d }
            | Self::Bld { d, .. }
            | Self::In { d, .. }
            | Self::Lds { d, .. }
            | Self::Ld { d, .. }
            | Self::Pop { d }
            | Self::Lpm { d, inc: false, .. } => 1 << d,
            Self::LdInc { d, p } | Self::LdDec { d, p } => 1 << d | pair(p),
            Self::Lpm { d, inc: true, .. } => 1 << d | pair(30),
            Self::StInc { p, .. } | Self::StDec { p, .. } => pair(p),
            Self::Movw { d, .. } | Self::Adiw { d, .. } | Self::Sbiw { d, .. } => pair(d),
            Self::Mul { .. }
            | Self::Muls { .. }
            | Self::Mulsu { .. }
            | Self::Fmul { .. }
            | Self::Fmuls { .. }
            | Self::Fmulsu { .. } => pair(0),
            _ => 0,
        }
    }

    /// The first instruction of a counting loop without its shortcut, and how many follow it.
    pub const fn plain(self) -> Option<(Self, u32)> {
        match self {
            Self::SpinDec { d } => Some((Self::Dec { d }, 1)),
            Self::SpinSbiw { d } => Some((Self::Sbiw { d, k: 1 }, 1)),
            Self::SpinSubi { d, .. } => Some((Self::Subi { d, k: 1 }, 3)),
            _ => None,
        }
    }
}

/// Mark the loops that `_delay_ms`, `_delay_us` and `delayMicroseconds` consist of.
pub(crate) fn mark_loops(code: &mut [Op]) {
    for i in 0..code.len() {
        let loops = |n: usize| matches!(code.get(i + n), Some(&Op::Branch { mask: 2, set: false, to }) if to as usize == i);
        code[i] = match (code[i], code.get(i + 1), code.get(i + 2)) {
            (Op::Dec { d }, ..) if loops(1) => Op::SpinDec { d },
            (Op::Sbiw { d, k: 1 }, ..) if loops(1) => Op::SpinSbiw { d },
            (Op::Subi { d, k: 1 }, Some(&Op::Sbci { d: middle, k: 0 }), Some(&Op::Sbci { d: high, k: 0 }))
                if loops(3) && d != middle && middle != high && d != high =>
            {
                Op::SpinSubi { d, middle, high }
            }
            (op, ..) => op,
        };
    }
}

/// Decode the instruction `word` at address `pc`. `next` is the word after it and `mask` wraps
/// relative jumps at the end of flash.
pub(crate) fn decode(word: u16, next: u16, pc: u32, mask: u32) -> Op {
    let d = (word >> 4 & 31) as u8;
    let r = (word >> 5 & 16 | word & 15) as u8;
    let (high_d, k) = (16 + (word >> 4 & 15) as u8, (word >> 4 & 0xf0 | word & 15) as u8);
    let relative = |distance: i32| (pc as i32 + 1 + distance) as u32 & mask;
    match word >> 12 {
        0 => match word >> 10 {
            0 => match word >> 8 {
                0 if word == 0 => Op::Nop,
                1 => Op::Movw { d: 2 * (d & 15), r: 2 * (r & 15) },
                2 => Op::Muls { d: 16 + (d & 15), r: 16 + (r & 15) },
                3 => {
                    let (d, r) = (16 + (d & 7), 16 + (r & 7));
                    match word & 0x88 {
                        0x00 => Op::Mulsu { d, r },
                        0x08 => Op::Fmul { d, r },
                        0x80 => Op::Fmuls { d, r },
                        _ => Op::Fmulsu { d, r },
                    }
                }
                _ => Op::Invalid,
            },
            1 => Op::Cpc { d, r },
            2 => Op::Sbc { d, r },
            _ => Op::Add { d, r },
        },
        1 => match word >> 10 & 3 {
            0 => Op::Cpse { d, r },
            1 => Op::Cp { d, r },
            2 => Op::Sub { d, r },
            _ => Op::Adc { d, r },
        },
        2 => match word >> 10 & 3 {
            0 => Op::And { d, r },
            1 => Op::Eor { d, r },
            2 => Op::Or { d, r },
            _ => Op::Mov { d, r },
        },
        3 => Op::Cpi { d: high_d, k },
        4 => Op::Sbci { d: high_d, k },
        5 => Op::Subi { d: high_d, k },
        6 => Op::Ori { d: high_d, k },
        7 => Op::Andi { d: high_d, k },
        8 | 10 => {
            let p = if word & 8 != 0 { 28 } else { 30 };
            let q = (word >> 8 & 0x20 | word >> 7 & 0x18 | word & 7) as u8;
            if word & 0x200 == 0 { Op::Ld { d, p, q } } else { Op::St { p, q, r: d } }
        }
        9 => decode_nine(word, next, d, r),
        11 => {
            let a = 0x20 + (word >> 5 & 0x30 | word & 15) as u8;
            if word & 0x800 == 0 { Op::In { d, a } } else { Op::Out { a, r: d } }
        }
        12 => Op::Rjmp { to: relative(i32::from((word << 4) as i16 >> 4)) },
        13 => Op::Rcall { to: relative(i32::from((word << 4) as i16 >> 4)) },
        14 => Op::Ldi { d: high_d, k },
        _ => {
            let bit = 1 << (word & 7);
            match word >> 9 & 7 {
                0..=3 => {
                    let to = relative(i32::from((word << 6) as i16 >> 9));
                    Op::Branch { mask: bit, set: word & 0x400 == 0, to }
                }
                _ if word & 8 != 0 => Op::Invalid,
                4 => Op::Bld { d, mask: bit },
                5 => Op::Bst { d, mask: bit },
                6 => Op::Skip { r: d, mask: bit, set: false },
                _ => Op::Skip { r: d, mask: bit, set: true },
            }
        }
    }
}

fn decode_nine(word: u16, next: u16, d: u8, r: u8) -> Op {
    let bit_io = |mask_of: u16| (0x20 + (word >> 3 & 31) as u8, 1u8 << (mask_of & 7));
    match word >> 8 & 15 {
        0 | 1 => match word & 15 {
            0 => Op::Lds { d, a: next },
            1 => Op::LdInc { d, p: 30 },
            2 => Op::LdDec { d, p: 30 },
            4 => Op::Lpm { d, far: false, inc: false },
            5 => Op::Lpm { d, far: false, inc: true },
            6 => Op::Lpm { d, far: true, inc: false },
            7 => Op::Lpm { d, far: true, inc: true },
            9 => Op::LdInc { d, p: 28 },
            10 => Op::LdDec { d, p: 28 },
            12 => Op::Ld { d, p: 26, q: 0 },
            13 => Op::LdInc { d, p: 26 },
            14 => Op::LdDec { d, p: 26 },
            15 => Op::Pop { d },
            _ => Op::Invalid,
        },
        2 | 3 => match word & 15 {
            0 => Op::Sts { a: next, r: d },
            1 => Op::StInc { p: 30, r: d },
            2 => Op::StDec { p: 30, r: d },
            9 => Op::StInc { p: 28, r: d },
            10 => Op::StDec { p: 28, r: d },
            12 => Op::St { p: 26, q: 0, r: d },
            13 => Op::StInc { p: 26, r: d },
            14 => Op::StDec { p: 26, r: d },
            15 => Op::Push { r: d },
            _ => Op::Invalid,
        },
        4 | 5 => match word & 15 {
            0 => Op::Com { d },
            1 => Op::Neg { d },
            2 => Op::Swap { d },
            3 => Op::Inc { d },
            5 => Op::Asr { d },
            6 => Op::Lsr { d },
            7 => Op::Ror { d },
            10 => Op::Dec { d },
            12..=15 => {
                let to = (u32::from(word >> 3 & 0x3e) | u32::from(word & 1)) << 16 | u32::from(next);
                if word & 2 == 0 { Op::Jmp { to } } else { Op::Call { to } }
            }
            _ => match word {
                0x9409 => Op::Ijmp { far: false },
                0x9419 => Op::Ijmp { far: true },
                0x9509 => Op::Icall { far: false },
                0x9519 => Op::Icall { far: true },
                0x9508 => Op::Ret,
                0x9518 => Op::Reti,
                0x9588 => Op::Sleep,
                0x9598 => Op::Break,
                0x95a8 => Op::Wdr,
                0x95c8 => Op::Lpm { d: 0, far: false, inc: false },
                0x95d8 => Op::Lpm { d: 0, far: true, inc: false },
                0x95e8 => Op::Spm,
                0x9408..=0x9478 if word & 15 == 8 => Op::Bset { mask: 1 << (word >> 4 & 7) },
                0x9488..=0x94f8 if word & 15 == 8 => Op::Bclr { mask: 1 << (word >> 4 & 7) },
                _ => Op::Invalid,
            },
        },
        6 | 7 => {
            let (d, k) = (24 + 2 * (d & 3), (word >> 2 & 0x30 | word & 15) as u8);
            if word & 0x100 == 0 { Op::Adiw { d, k } } else { Op::Sbiw { d, k } }
        }
        bits @ 8..=11 => {
            let (a, mask) = bit_io(word);
            match bits {
                8 => Op::SetIo { a, mask, set: false },
                9 => Op::SkipIo { a, mask, set: false },
                10 => Op::SetIo { a, mask, set: true },
                _ => Op::SkipIo { a, mask, set: true },
            }
        }
        _ => Op::Mul { d, r },
    }
}
