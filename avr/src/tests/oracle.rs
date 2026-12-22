//! simavr as a second opinion. `tests/avr.py` builds it and runs these.
use super::*;
use std::{
    io::{Read, Write},
    process::{Command, Stdio},
    thread,
};

fn oracle(chip: Chip, args: &[&str]) -> Command {
    let mut command = Command::new(std::env::var_os("AVR_ORACLE").expect("run python3 tests/avr.py"));
    command.arg(chip.name()).args(args);
    command
}

/// The generator that the oracle fills memory with.
struct Random(u32);
impl Random {
    fn next(&mut self) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        self.0
    }

    fn below(&mut self, n: u32) -> u32 {
        self.next() % n
    }
}

#[derive(Clone)]
struct Case {
    pc: u32,
    code: [u16; 3],
    sp: u16,
    registers: [u8; 32],
    sreg: u8,
    rampz: u8,
    eind: u8,
}

impl Case {
    /// A random instruction whose effect is defined, with pointers aimed at RAM.
    fn new(random: &mut Random, spec: &Spec) -> Self {
        let words = spec.flash as u32 / 2;
        let ram = |random: &mut Random| {
            spec.ram_start + 80 + random.below(u32::from(spec.ram_end - spec.ram_start) - 160) as u16
        };
        let mut case = Self {
            pc: random.below(words - 3),
            code: [0, random.next() as u16, random.next() as u16],
            sp: ram(random),
            registers: std::array::from_fn(|_| random.next() as u8),
            sreg: random.next() as u8,
            rampz: random.below((spec.flash as u32 >> 16).max(1)) as u8,
            eind: if spec.long_pc { random.below(2) as u8 } else { 0 },
        };
        // Values where carries and signs change are rare among random bytes.
        for _ in 0..random.below(4) {
            let r = random.below(32) as usize;
            case.registers[r] = [0, 1, 0x7f, 0x80, 0xff, case.registers[31 - r]][random.below(6) as usize];
        }
        loop {
            let mut word = random.next() as u16;
            // Aim at plain I/O registers.
            match word >> 11 {
                0b10110 | 0b10111 => {
                    let a = [0x1e, 0x2a, 0x2b, 0x3f, 0x3d, 0x3e][random.below(6) as usize];
                    word = word & !0x60f | (a & 0x30) << 5 | a & 15;
                }
                0b10011 if word >> 10 & 1 == 0 => word = word & !0xf8 | 0x1e << 3,
                _ => {}
            }
            case.code[0] = word;
            let op = decode(word, case.code[1], case.pc, words - 1);
            let overlap = |r: u8, p: u8| r & !1 == p;
            let pointer = match op {
                Op::Invalid | Op::Sleep | Op::Spm | Op::Break | Op::Wdr => continue,
                Op::Lpm { far: true, .. } if !spec.extended_flash => continue,
                Op::Ijmp { far: true } | Op::Icall { far: true } if !spec.long_pc => continue,
                Op::Lpm { d, inc: true, .. } if overlap(d, 30) => continue,
                Op::LdInc { d: r, p } | Op::LdDec { d: r, p } | Op::StInc { p, r } | Op::StDec { p, r }
                    if overlap(r, p) =>
                {
                    continue;
                }
                // Beyond the end of flash the result is undefined.
                Op::Lpm { .. } => {
                    case.registers[31] &= ((spec.flash - 1) >> 8) as u8;
                    None
                }
                Op::Lds { .. } | Op::Sts { .. } => {
                    case.code[1] = ram(random);
                    None
                }
                Op::Ld { p, .. } | Op::LdInc { p, .. } | Op::LdDec { p, .. } => Some(p),
                Op::St { p, .. } | Op::StInc { p, .. } | Op::StDec { p, .. } => Some(p),
                Op::Jmp { .. } | Op::Call { .. } => {
                    // The high address bits are part of the first word.
                    if (op != decode(word & !0x01f1 | word & (words >> 17) as u16, 0, 0, 0)) && words <= 0x10000 {
                        case.code[0] &= !0x01f1;
                    } else {
                        case.code[0] &= !0x01f0;
                    }
                    case.code[1] &= (words - 1) as u16;
                    None
                }
                _ => None,
            };
            if let Some(p) = pointer {
                let [low, high] = ram(random).to_le_bytes();
                (case.registers[usize::from(p)], case.registers[usize::from(p) + 1]) = (low, high);
            }
            return case;
        }
    }

    fn bytes(&self) -> Vec<u8> {
        let mut bytes = self.pc.to_le_bytes().to_vec();
        bytes.extend(self.code.iter().chain([&self.sp]).flat_map(|w| w.to_le_bytes()));
        bytes.extend(self.registers);
        bytes.extend([self.sreg, self.rampz, self.eind]);
        bytes
    }

    fn run(&self, avr: &mut Avr) -> Vec<u8> {
        let mask = avr.spec.flash as u32 / 2 - 1;
        let at = self.pc as usize;
        let saved: Vec<Op> = avr.code[at..at + 3].to_vec();
        for i in 0..3 {
            let next = self.code.get(i + 1).copied().unwrap_or(0);
            avr.code[at + i] = decode(self.code[i], next, self.pc + i as u32, mask);
        }
        // LPM may read the instruction itself.
        let flash: Vec<u8> = avr.flash[2 * at..2 * at + 6].to_vec();
        for (i, word) in self.code.iter().enumerate() {
            avr.flash[2 * (at + i)..][..2].copy_from_slice(&word.to_le_bytes());
        }
        avr.pc = self.pc;
        avr.sp = self.sp;
        avr.sreg = self.sreg;
        (avr.rampz, avr.eind) = (self.rampz, self.eind);
        avr.registers.0 = self.registers;
        let before = avr.cycle;
        avr.deadline = before + 1;
        avr.execute();
        assert_eq!(avr.fault, None, "{self:?}");
        avr.code[at..at + 3].copy_from_slice(&saved);
        avr.flash[2 * at..2 * at + 6].copy_from_slice(&flash);
        let ram = avr.ram().iter().fold(2166136261u32, |hash, &b| (hash ^ u32::from(b)).wrapping_mul(16777619));
        let mut out = Vec::new();
        for value in [avr.pc, (avr.cycle - before) as u32, ram] {
            out.extend(value.to_le_bytes());
        }
        out.extend(avr.sp.to_le_bytes());
        out.extend(avr.registers());
        out.extend([avr.sreg, avr.rampz, avr.data[0x3e]]);
        out
    }
}

impl fmt::Debug for Case {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let op = decode(self.code[0], self.code[1], self.pc, !0);
        write!(f, "{op:?} {:04x?} at word {:x}, sp {:x}, sreg {:08b}, ", self.code, self.pc, self.sp, self.sreg)?;
        write!(f, "rampz {}, eind {}, registers {:02x?}", self.rampz, self.eind, self.registers)
    }
}

/// Every instruction with random operands leaves the same registers, flags, memory and time.
fn instructions(chip: Chip) {
    const CASES: usize = 400_000;
    const RECORD: usize = 4 * 3 + 2 + 32 + 3;
    let spec = chip.spec();
    let mut random = Random(1);
    let mut avr = Avr::new(chip, 16_000_000, &vec![0; spec.flash]).unwrap();
    for byte in &mut avr.flash {
        *byte = random.next() as u8;
    }
    for byte in &mut avr.data[usize::from(spec.ram_start)..=usize::from(spec.ram_end)] {
        *byte = random.next() as u8;
    }
    let cases: Vec<Case> = (0..CASES).map(|_| Case::new(&mut random, spec)).collect();
    let mut child =
        oracle(chip, &["step"]).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().expect("the oracle starts");
    let input: Vec<u8> = cases.iter().flat_map(Case::bytes).collect();
    let mut stdin = child.stdin.take().unwrap();
    let writer = thread::spawn(move || stdin.write_all(&input));
    let mut output = Vec::new();
    child.stdout.take().unwrap().read_to_end(&mut output).unwrap();
    writer.join().unwrap().unwrap();
    assert!(child.wait().unwrap().success());
    assert_eq!(output.len(), CASES * RECORD);
    let mut kinds = std::collections::BTreeSet::new();
    let mask = spec.flash as u32 / 2 - 1;
    for (i, (case, expected)) in cases.iter().zip(output.chunks(RECORD)).enumerate() {
        let actual = case.run(&mut avr);
        let mut expected = expected.to_vec();
        // A return address from random memory may lie outside flash. The chip has no such bits.
        let pc = u32::from_le_bytes(expected[..4].try_into().unwrap()) & mask;
        expected[..4].copy_from_slice(&pc.to_le_bytes());
        let show = |b: &[u8]| {
            format!(
                "pc {:02x?} cycles {:?} ram {:02x?} sp {:02x?} registers {:02x?} sreg {:08b} {:?}",
                &b[..4],
                b[4],
                &b[8..12],
                &b[12..14],
                &b[14..46],
                b[46],
                &b[47..]
            )
        };
        assert!(actual == expected, "case {i}: {case:?}\n ours   {}\n simavr {}", show(&actual), show(&expected));
        let op = format!("{:?}", decode(case.code[0], case.code[1], case.pc, mask));
        kinds.insert(op.split([' ', '{']).next().unwrap().to_owned());
    }
    println!("{} instruction kinds: {kinds:?}", kinds.len());
}

#[test]
#[ignore = "oracle"]
fn instructions_328p() {
    instructions(Chip::Atmega328p);
}

#[test]
#[ignore = "oracle"]
fn instructions_1280() {
    instructions(Chip::Atmega1280);
}

#[test]
#[ignore = "oracle"]
fn instructions_2560() {
    instructions(Chip::Atmega2560);
}

/// Pin changes of a port without the bits in `ignore`, as (cycle, levels, outputs).
fn changes(log: &[(u64, char, u8, u8)], port: char, ignore: u8) -> Vec<(u64, u8, u8)> {
    let mut changes: Vec<(u64, u8, u8)> = Vec::new();
    for &(cycle, p, levels, outputs) in log.iter().filter(|c| c.1 == port) {
        let (levels, outputs) = (levels & !ignore, outputs & !ignore);
        let last = changes.last().map_or((0, 0), |c| (c.1, c.2));
        if p == port && last != (levels, outputs) {
            changes.push((cycle, levels, outputs));
        }
    }
    changes
}

/// A sketch run for one second by both simulators.
struct Pair {
    ours: Log,
    theirs: Log,
    /// The TX pin, whose waveform simavr does not show.
    tx: Pin,
}

impl Pair {
    fn run(chip: Chip, sketch: &str) -> Self {
        let folder = std::env::var("AVR_PROGRAMS").expect("run python3 tests/avr.py");
        let file = format!("{folder}/{}-{sketch}.bin", chip.name());
        let mut avr = Avr::new(chip, HZ, &std::fs::read(&file).unwrap()).unwrap();
        let mut ours = Log { millivolts: vec![2500.0; 16], ..Log::default() };
        avr.run(&mut ours, u64::from(HZ)).unwrap();
        let output = oracle(chip, &["trace", &file, "16000000", "16000000", "2500"]).output().unwrap();
        assert!(output.status.success(), "{output:?}");
        let mut theirs = Log::default();
        for line in String::from_utf8(output.stdout).unwrap().lines() {
            let words: Vec<&str> = line.split(' ').collect();
            let number = |i: usize| words[i].parse::<u64>().unwrap();
            match words[0] {
                "pins" => {
                    theirs.pins.push((
                        number(1),
                        words[2].chars().next().unwrap(),
                        number(3) as u8,
                        number(4) as u8,
                    ));
                }
                "serial" => theirs.serial.push((number(1), number(3) as u8)),
                // simavr explains itself on stdout.
                _ => {}
            }
        }
        Self { ours, theirs, tx: chip.spec().uarts[0].tx }
    }

    fn text(&self) -> (Vec<u8>, Vec<u8>) {
        let text = |log: &Log| log.serial.iter().map(|s| s.1).collect();
        (text(&self.ours), text(&self.theirs))
    }

    /// The same levels in the same order, at nearly the same time.
    fn assert_pins(&self, tolerance: u64) {
        let mut compared = 0;
        for port in self.theirs.pins.iter().map(|p| p.1).collect::<std::collections::BTreeSet<_>>() {
            let ignore = if port == self.tx.port { self.tx.mask() } else { 0 };
            let (ours, theirs) =
                (changes(&self.ours.pins, port, ignore), changes(&self.theirs.pins, port, ignore));
            assert_eq!(ours.len(), theirs.len(), "port {port}");
            for (a, b) in ours.iter().zip(&theirs) {
                assert_eq!((a.1, a.2), (b.1, b.2), "port {port} at {} and {}", a.0, b.0);
                assert!(a.0.abs_diff(b.0) <= tolerance, "port {port}: {a:?} and {b:?}");
                compared += 1;
            }
        }
        assert!(compared > 2);
    }
}

fn sketches(chip: Chip) {
    // Blink through delay(), and three contacts with output over serial.
    Pair::run(chip, "gpio-led").assert_pins(128);
    let pair = Pair::run(chip, "multi");
    pair.assert_pins(128);
    let (ours, theirs) = pair.text();
    assert_eq!(ours, theirs);
    // Integers, floats, strings and recursion. simavr sends slower, so it gets less far.
    let (ours, theirs) = Pair::run(chip, "compute").text();
    assert!(theirs.len() > 800 && ours.starts_with(&theirs), "{chip:?}");
    let (ours, theirs) = Pair::run(chip, "serial").text();
    assert_eq!(ours[..200], theirs[..200]);
    assert!(ours.len().abs_diff(theirs.len()) < 20);
    // EEPROM, SPI and I2C without devices, then readings that differ by the last bit.
    let (ours, theirs) = Pair::run(chip, "storage").text();
    assert_eq!(ours[..40], theirs[..40]);
    assert!(ours[40..].starts_with(b"512\r\n512\r\n") && theirs[40..].starts_with(b"511\r\n511\r\n"));
}

#[test]
#[ignore = "oracle"]
fn sketches_328p() {
    sketches(Chip::Atmega328p);
}

#[test]
#[ignore = "oracle"]
fn sketches_2560() {
    sketches(Chip::Atmega2560);
}

#[test]
#[ignore = "oracle"]
fn sketches_32u4() {
    sketches(Chip::Atmega32u4);
}
