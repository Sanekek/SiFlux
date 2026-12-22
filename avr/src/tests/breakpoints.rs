use super::*;
use std::collections::BTreeSet;

type State = (u64, u32, u16, u8, [u8; 32]);

fn state(avr: &Avr) -> State {
    (avr.cycle(), avr.pc(), avr.sp(), avr.sreg(), *avr.registers())
}

/// Run a program with breakpoints until `end`. Returns the cycle and address of every stop, after
/// checking that the program did exactly what it does without them.
fn stops(program: &[u16], at: &[u32], end: u64) -> Vec<(u64, u32)> {
    let mut plain = load(Chip::Atmega328p, program);
    let mut avr = load(Chip::Atmega328p, program);
    avr.set_breakpoints(&at.iter().copied().collect());
    let (mut expected, mut log, mut stops) = (Log::default(), Log::default(), vec![]);
    // Blocks of an odd length end in the middle of everything.
    for until in (7..=end).step_by(7) {
        plain.run(&mut expected, until).unwrap();
        while avr.run(&mut log, until).unwrap() == Stop::Breakpoint {
            stops.push((avr.cycle(), avr.pc()));
        }
        assert_eq!(state(&avr), state(&plain));
    }
    assert_eq!(log.pins, expected.pins);
    avr.set_breakpoints(&BTreeSet::new());
    assert_eq!(avr.code, plain.code, "removing them restores the program");
    stops
}

#[test]
fn a_program_stops_before_the_instruction_and_goes_on_unchanged() {
    // ldi, then inc and rjmp back to it: three cycles per round.
    let program = [ldi(16, 0), inc(16), rjmp(-2)];
    assert_eq!(stops(&program, &[2], 14), [(1, 2), (4, 2), (7, 2), (10, 2), (13, 2)]);
    assert_eq!(stops(&program, &[0, 2, 4], 7), [(0, 0), (1, 2), (2, 4), (4, 2), (5, 4)]);
    // Neither past the program nor between its words.
    assert_eq!(stops(&program, &[6, 0x7ffe], 50), []);
}

#[test]
fn a_breakpoint_inside_a_delay_loop_sees_every_round() {
    for (program, inside) in [
        (vec![ldi(24, 5), dec(24), brne(-2), HALT], 4),
        (vec![ldi(24, 5), dec(24), brne(-2), HALT], 2),
        (vec![ldi(24, 5), ldi(25, 0), sbiw_r24(1), brne(-2), HALT], 6),
        (vec![ldi(18, 5), ldi(24, 0), ldi(25, 0), 0x5021, 0x4080, 0x4090, brne(-4), HALT], 10),
    ] {
        assert_eq!(stops(&program, &[inside], 100).len(), 5, "{program:x?}");
    }
}

#[test]
fn a_skip_still_jumps_over_a_long_instruction_with_a_breakpoint() {
    // sbrs r1, 0 does not skip, sbrc r1, 0 skips the two words of sts.
    let [a, b] = sts(0x100, 16);
    let skips = [0xfc10, a, b, inc(16), HALT];
    assert_eq!(stops(&skips, &[2, 6], 20), [(3, 6)]);
    let runs = [0xfe10, a, b, inc(16), HALT];
    assert_eq!(stops(&runs, &[2, 6], 20), [(1, 2), (3, 6)]);
}

#[test]
fn an_interrupt_between_stop_and_continue_does_not_stop_twice() {
    // INT0 on any change. The handler counts in r20.
    let main = [set(&[(0x69, 1), (0x3d, 1)]), vec![SEI, NOP, inc(21), inc(22), HALT]].concat();
    let handler = [inc(20), RETI];
    let program = with_vectors(&main, &[(1, &handler)]);
    let mut avr = load(Chip::Atmega328p, &program);
    let at = 2 * (program.iter().position(|&w| w == inc(21)).unwrap() as u32);
    avr.set_breakpoints(&BTreeSet::from([at]));
    assert_eq!(avr.run(&mut (), 1000), Ok(Stop::Breakpoint));
    avr.drive(Pin::new('D', 2), Some(true));
    assert_eq!(avr.run(&mut (), 1000), Ok(Stop::Time));
    assert_eq!((avr.registers()[20], avr.registers()[21], avr.registers()[22]), (1, 1, 1));
}

#[test]
fn memory_can_be_read_without_side_effects() {
    let program = [set(&[(0x100, 7), (0x8ff, 9)]), vec![HALT]].concat();
    let (avr, _) = run(&program, 50);
    assert_eq!([0x10, 0xff, 0x100, 0x8ff, 0x900].map(|a| avr.peek(a)), [Some(9), None, Some(7), Some(9), None]);
    assert_eq!(avr.flash()[..2], program[0].to_le_bytes());
    assert_eq!((avr.return_size(), load(Chip::Atmega2560, &program).return_size()), (2, 3));
}

#[test]
fn instructions_name_what_they_change() {
    let [a, b] = lds(20, 0x100);
    let program = [a, b, sbiw_r24(1), 0x900d, brne(-4), 0x9f01, 0x940e, 2, 0x2f45];
    let avr = load(Chip::Atmega328p, &program);
    let at = |word: u32| avr.instruction(2 * word).map(|i| (i.size, i.writes, i.jump)).unwrap();
    // ld r0, X+ and mul r16, r17 and mov r20, r21.
    let pairs = [0, 2, 3, 4, 5, 6, 8].map(at);
    assert_eq!(
        pairs,
        [
            (4, 1 << 20, None),
            (2, 3 << 24, None),
            (2, 3 << 26 | 1, None),
            (2, 0, Some(2)),
            (2, 3, None),
            (4, 0, None),
            (2, 1 << 20, None)
        ]
    );
    assert_eq!(avr.instruction(0x8000), None);
}
