//! Real builds and simulations for every AVR board. `tests/simulator.py` runs all tests of a board
//! in the same tool folder, so they share its compiled core.
use super::*;

/// What the compiler has to say about a board.
struct Target {
    id: &'static str,
    /// The end of `ARDUINO_AVR_…`.
    name: &'static str,
    /// The end of `__AVR_ATmega…__`.
    cpu: &'static str,
    mhz: u64,
    analog: u8,
}

impl Target {
    fn board(&self) -> crate::boards::Board {
        crate::boards::find(self.id).unwrap()
    }
}

macro_rules! boards {
    ($($module:ident: $id:literal $name:literal $cpu:literal $mhz:literal $analog:literal;)*) => {
        const TARGETS: &[Target] = &[$($module::TARGET),*];
        $(mod $module {
            use super::*;

            pub const TARGET: Target = Target { id: $id, name: $name, cpu: $cpu, mhz: $mhz, analog: $analog };

            #[test]
            #[ignore = "simulator avr: build for the right chip"]
            fn board_target() {
                check_target(&TARGET);
            }

            #[test]
            #[ignore = "simulator avr: scored sketch"]
            fn board_sketch() {
                check_sketch(&TARGET);
            }

            #[test]
            #[ignore = "simulator avr: wiring and conflicts"]
            fn board_wiring() -> Result<()> {
                wiring::check_wiring(TARGET.board())
            }

            #[test]
            #[ignore = "simulator avr: every analog input"]
            fn board_adc() -> Result<()> {
                inputs::firmware_avr_adc(TARGET.board())
            }

            #[test]
            #[ignore = "simulator avr: input modes and pulls"]
            fn board_input_modes() -> Result<()> {
                inputs::firmware_input_modes(TARGET.board())
            }
        })*
    };
}

boards! {
    uno: "uno" "UNO" "328P" 16 6;
    nano: "nano" "NANO" "328P" 16 8;
    nano_old: "nano-old" "NANO" "328P" 16 8;
    nano168: "nano168" "NANO" "168" 16 8;
    mega2560: "mega2560" "MEGA2560" "2560" 16 16;
    mega1280: "mega1280" "MEGA" "1280" 16 16;
    leonardo: "leonardo" "LEONARDO" "32U4" 16 12;
    micro: "micro" "MICRO" "32U4" 16 12;
    pro: "pro" "PRO" "328P" 16 8;
    pro328_8: "pro328-8" "PRO" "328P" 8 8;
    pro168: "pro168" "PRO" "168" 16 8;
    pro168_8: "pro168-8" "PRO" "168" 8 8;
    mini: "mini" "MINI" "328P" 16 8;
    mini168: "mini168" "MINI" "168" 16 8;
    diecimila: "diecimila" "DUEMILANOVE" "328P" 16 6;
    diecimila168: "diecimila168" "DUEMILANOVE" "168" 16 6;
    lilypad: "lilypad" "LILYPAD" "328P" 8 6;
    lilypad168: "lilypad168" "LILYPAD" "168" 8 6;
    fio: "fio" "FIO" "328P" 8 8;
}

#[test]
fn every_avr_board_is_built_and_simulated() {
    let avr = crate::boards::all().filter(|board| board.family() == Family::Avr);
    assert_eq!(TARGETS.iter().map(|t| t.id).collect::<Vec<_>>(), avr.map(|board| board.id).collect::<Vec<_>>());
}

fn check_target(target: &Target) {
    let Target { id, name, cpu, mhz, analog } = target;
    let source = format!(
        "#include <Arduino.h>\n#if !defined(ARDUINO_AVR_{name}) || !defined(__AVR_ATmega{cpu}__) || F_CPU != {mhz}000000L || NUM_ANALOG_INPUTS != {analog}\n#error Wrong target\n#endif\nvoid setup() {{ pinMode(LED_BUILTIN, OUTPUT); }}\nvoid loop() {{}}\n"
    );
    let data = json!({"board":id,"source":source,"tabs":{},"simulate":false});
    let result = request(&Control::default(), &serde_json::to_vec(&data).unwrap()).unwrap();
    assert_eq!(result["board"], result["build_args"][6]);
    assert!(result["flash_bytes"].as_u64().unwrap() > 0);
    assert!(result.get("measurement").is_none());
}

fn check_sketch(target: &Target) {
    let (cpu, hz, profile) = (target.cpu, target.mhz * 1_000_000, target.board());
    let serial = if cpu == "32U4" { "Serial1.begin(9600); Serial1.write('U');" } else { "" };
    let source = format!(
        "#include <Arduino.h>\n\
         #if !defined(__AVR_ATmega{cpu}__) || F_CPU != {hz}L || LED_BUILTIN != 13\n\
         #error Wrong target\n\
         #endif\n\
         void setup() {{ {serial} pinMode(13, OUTPUT); }}\n\
         void loop() {{ digitalWrite(13, HIGH); delay(20); digitalWrite(13, LOW); delay(20); }}\n"
    );
    let data = json!({"board":profile.id,"source":source,"tabs":{},"simulate":true});
    let op = Operation::default();
    let result = std::thread::scope(|scope| {
        let job = scope.spawn(|| request(&op.0, &serde_json::to_vec(&data).unwrap()).map_err(|e| e.to_string()));
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
        let (mut saw_high, mut saw_low) = (false, false);
        let (mut serial_seen, mut serial_buf) = (0u64, Vec::new());
        while std::time::Instant::now() < deadline && !job.is_finished() {
            let sample = op.panel(0);
            if sample.ready && (sample.outputs & (1 << 13)) != 0 {
                if (sample.levels & (1 << 13)) != 0 {
                    saw_high = true;
                } else if saw_high {
                    saw_low = true;
                }
            }
            if let Some((n, bytes)) = op.uart(serial_seen) {
                serial_seen = n;
                serial_buf.extend_from_slice(&bytes);
            }
            let serial_ok = cpu != "32U4" || serial_buf.contains(&b'U');
            if saw_high && saw_low && serial_ok {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        op.panel(1);
        let result = job.join().unwrap().unwrap();
        assert!(saw_high && saw_low, "D13 did not toggle on {}", profile.id);
        if cpu == "32U4" {
            assert!(serial_buf.contains(&b'U'), "missing Serial1 byte on {}", profile.id);
        }
        result
    });
    assert_eq!(result["board"], profile.fqbn());
    assert!(result["interactive"]["not_simulated"].is_null(), "{result}");
}
