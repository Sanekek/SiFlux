//! Just enough of an assembler to write test programs. Data addresses, never I/O numbers.
pub const NOP: u16 = 0;
pub const SEI: u16 = 0x9478;
pub const SLEEP: u16 = 0x9588;
pub const RETI: u16 = 0x9518;
pub const RET: u16 = 0x9508;
/// Jump to itself.
pub const HALT: u16 = 0xcfff;

pub fn ldi(d: u16, k: u8) -> u16 {
    assert!((16..32).contains(&d));
    0xe000 | (u16::from(k) & 0xf0) << 4 | (d - 16) << 4 | u16::from(k) & 15
}
/// `rjmp` or `rcall` over this many words, counted from the next instruction.
pub fn rjmp(words: i16) -> u16 {
    0xc000 | words as u16 & 0xfff
}
pub fn rcall(words: i16) -> u16 {
    0xd000 | words as u16 & 0xfff
}
pub fn brne(words: i16) -> u16 {
    0xf401 | (words as u16 & 0x7f) << 3
}
pub fn sts(address: u16, r: u16) -> [u16; 2] {
    [0x9200 | r << 4, address]
}
pub fn lds(d: u16, address: u16) -> [u16; 2] {
    [0x9000 | d << 4, address]
}
pub fn out(address: u16, r: u16) -> u16 {
    let a = address - 0x20;
    0xb800 | (a & 0x30) << 5 | r << 4 | a & 15
}
pub fn input(d: u16, address: u16) -> u16 {
    let a = address - 0x20;
    0xb000 | (a & 0x30) << 5 | d << 4 | a & 15
}
pub fn sbi(address: u16, bit: u16) -> u16 {
    0x9a00 | (address - 0x20) << 3 | bit
}
pub fn inc(d: u16) -> u16 {
    0x9403 | d << 4
}
pub fn dec(d: u16) -> u16 {
    0x940a | d << 4
}
pub fn sbiw_r24(k: u16) -> u16 {
    0x9700 | (k & 0x30) << 2 | k & 15
}

/// `ldi r16, value` and `sts address, r16`: four words and three cycles for every pair.
pub fn set(registers: &[(u16, u8)]) -> Vec<u16> {
    registers
        .iter()
        .flat_map(|&(address, value)| {
            let [a, b] = sts(address, 16);
            [ldi(16, value), a, b]
        })
        .collect()
}
