//! Timing and corner cases that a random comparison does not reach.
use super::*;

#[test]
fn a_pin_reads_back_one_cycle_after_it_was_written() {
    let first = ldi(16, 0x20);
    let (avr, log) = run(&[sbi(0x24, 5), first, out(0x25, 16), input(17, 0x23), input(18, 0x23), HALT], 100);
    assert_eq!((avr.registers()[17], avr.registers()[18]), (0, 0x20));
    // DDRB at cycle 2, PORTB at 4, exactly when the instructions end.
    assert_eq!(log.pins, [(2, 'B', 0, 0x20), (4, 'B', 0x20, 0x20)]);
}

#[test]
fn writing_pin_toggles_only_the_written_bits() {
    let (avr, _) = run(&[ldi(16, 0xf0), out(0x25, 16), ldi(16, 0x18), out(0x23, 16), sbi(0x23, 0), HALT], 100);
    assert_eq!(avr.ports[1].port, 0xe9);
}

#[test]
fn counting_loops_take_the_same_time_as_one_round_after_another() {
    // Each program ends by raising pin B0. A nop inside the second one keeps it from being skipped.
    type Loop<'a> = (&'a [u16], &'a [u16], u64, u64);
    let loops: [Loop; 3] = [
        (&[ldi(24, 0)], &[dec(24), brne(-2)], 256, 3),
        (&[ldi(24, 0), ldi(25, 0)], &[sbiw_r24(1), brne(-2)], 65536, 4),
        (&[ldi(18, 0x40), ldi(24, 0x42), ldi(25, 0x0f)], &[0x5021, 0x4080, 0x4090, brne(-4)], 0x0f4240, 5),
    ];
    for (start, body, rounds, cycles) in loops {
        let program = [&[sbi(0x24, 0)], start, body, &[sbi(0x25, 0), HALT]].concat();
        let end = 2 + start.len() as u64 + rounds * cycles - 1 + 2;
        let (whole, log) = run(&program, end + 10);
        assert_eq!(log.edges(Pin::new('B', 0)), [(end, true)], "{body:x?}");
        // Stopping anywhere inside gives the state of a chip that ran every round.
        let mut stepped = load(Chip::Atmega328p, &program);
        for op in &mut stepped.code {
            *op = match *op {
                Op::SpinDec { d } => Op::Dec { d },
                Op::SpinSbiw { d } => Op::Sbiw { d, k: 1 },
                Op::SpinSubi { d, .. } => Op::Subi { d, k: 1 },
                op => op,
            };
        }
        let mut skipping = load(Chip::Atmega328p, &program);
        for until in (0..end + 10).step_by(977) {
            stepped.run(&mut (), until).unwrap();
            skipping.run(&mut (), until).unwrap();
            let state = |avr: &Avr| (avr.cycle, avr.pc, avr.sreg, *avr.registers());
            assert_eq!(state(&stepped), state(&skipping), "{body:x?} at {until}");
        }
        assert_eq!(whole.fault, None);
    }
}

#[test]
fn an_interrupt_waits_for_one_instruction_after_sei_and_reti() {
    // The compare flag is pending from the start. The handler counts in r20 and leaves a mark.
    let main = [set(&[(0x45, 1), (0x6e, 2)]), vec![NOP; 4], vec![SEI, inc(21), inc(22), inc(23), HALT]].concat();
    // Copy the interrupted counters, then clear the enable so that it runs once.
    let handler = [vec![0x2f45, 0x2f56], set(&[(0x6e, 0)]), vec![RETI]].concat();
    let (avr, _) = run(&with_vectors(&main, &[(14, &handler)]), 200);
    // r20 = r21 and r21... the first instruction ran, the second did not.
    assert_eq!(avr.registers()[20], 1);
    assert_eq!(avr.registers()[22], 1);
}

#[test]
fn interrupt_entry_takes_four_cycles_or_five_with_a_long_program_counter() {
    for (chip, compare_a, expected) in
        [(Chip::Atmega328p, 14, 4), (Chip::Atmega1280, 21, 4), (Chip::Atmega2560, 21, 5)]
    {
        let main = [set(&[(0x45, 1), (0x6e, 2)]), vec![NOP; 4], vec![SEI, HALT]].concat();
        let mut avr = load(chip, &with_vectors(&main, &[(compare_a, &[HALT])]));
        while avr.pc != u32::from(compare_a) * 2 {
            let before = avr.cycle;
            avr.run(&mut (), before + 1).unwrap();
            if avr.pc == u32::from(compare_a) * 2 {
                // The last instruction before it is a two-cycle jump to itself.
                assert!((expected..=expected + 2).contains(&(avr.cycle - before)), "{chip:?}");
            }
            assert!(avr.cycle < 1000, "no interrupt on {chip:?}");
        }
    }
}

#[test]
fn faults_say_what_happened_and_where() {
    let run = |words: &[u16]| load(Chip::Atmega328p, words).run(&mut (), 10_000).unwrap_err();
    assert_eq!(run(&[NOP, 0xff08]), Error::Instruction { at: 2 });
    assert_eq!(run(&[NOP, NOP]), Error::Lost { at: 4 });
    assert_eq!(run(&[NOP, sts(0x900, 0)[0], 0x900]), Error::Memory { at: 2, address: 0x900 });
    assert_eq!(run(&[lds(0, 0xffff)[0], 0xffff]), Error::Memory { at: 0, address: 0xffff });
    assert_eq!(run(&[rcall(-1)]), Error::Stack { at: 0, sp: 0xff });
    assert_eq!(run(&[RET]), Error::Stack { at: 0, sp: 0x900 });
    assert_eq!(run(&[0x95e8]), Error::SelfProgramming { at: 0 });
    // ELPM and EIJMP exist only on chips with enough flash.
    assert_eq!(run(&[0x95d8]), Error::Instruction { at: 0 });
    assert_eq!(run(&[0x9419]), Error::Instruction { at: 0 });
    // A fault stays.
    let mut avr = load(Chip::Atmega328p, &[0xff08]);
    assert_eq!(avr.run(&mut (), 5), avr.run(&mut (), 500));
}

#[test]
fn programs_that_cannot_be_loaded_are_rejected() {
    let new = |hz, bytes: &[u8]| Avr::new(Chip::Atmega168, hz, bytes).err();
    assert_eq!(new(HZ, &[]), Some(Error::Program));
    assert_eq!(new(HZ, &[0]), Some(Error::Program));
    assert_eq!(new(HZ, &[0; 0x4002]), Some(Error::Program));
    assert_eq!(new(0, &[0, 0]), Some(Error::Clock));
    assert_eq!(new(HZ, &[0; 0x4000]), None);
}

#[test]
fn running_in_pieces_changes_nothing() {
    let program = [
        set(&[(0x24, 0xff), (0x80, 0xa1), (0x81, 0x01), (0x88, 77), (0x8a, 200), (0x45, 2), (0x6e, 7)]),
        vec![SEI, inc(20), sbi(0x23, 5), rjmp(-3)],
    ]
    .concat();
    let program = with_vectors(&program, &[(14, &[inc(1), RETI]), (15, &[inc(2), RETI]), (16, &[inc(3), RETI])]);
    let (whole, log) = run(&program, 50_000);
    let (mut pieces, mut parts) = (load(Chip::Atmega328p, &program), Log::default());
    let mut until = 0;
    while until < 50_000 {
        until = (until + 1 + until % 13).min(50_000);
        pieces.run(&mut parts, until).unwrap();
    }
    assert_eq!((whole.cycle, whole.registers()), (pieces.cycle, pieces.registers()));
    assert_eq!(log.pins, parts.pins);
}
