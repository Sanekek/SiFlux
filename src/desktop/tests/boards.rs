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
    fn board(&self) -> &'static crate::boards::Board {
        crate::boards::BOARDS.iter().find(|board| board.id == self.id).unwrap()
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
    let avr = crate::boards::BOARDS.iter().filter(|board| !matches!(board.pins, crate::boards::Pins::Esp32(_)));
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
    let (pin, uart) = match cpu {
        "1280" | "2560" => ("B7", 0),
        "32U4" => ("C7", 1),
        _ => ("B5", 0),
    };
    let mut fixture = include_str!("../../../fixtures/2hz.ino").replace("B5", pin);
    if cpu == "32U4" {
        fixture = fixture
            .replace("DDRB", "DDRC")
            .replace("PORTB", "PORTC")
            .replace("int main() {", "int main() {\n  Serial1.begin(9600);\n  Serial1.write('U');");
    }
    let source = format!(
        "#include <Arduino.h>\n#if !defined(__AVR_ATmega{cpu}__) || F_CPU != {hz}L || LED_BUILTIN != 13\n#error Wrong target\n#endif\n{}",
        fixture
    );
    let data = json!({"board":profile.id,"source":source,"tabs":{},"simulate":true});
    let result = request(&Control::default(), &serde_json::to_vec(&data).unwrap()).unwrap();
    assert_eq!(result["board"], profile.fqbn);
    assert_eq!(result["measurement"]["verdict"], "pass", "{result}");
    let path = std::path::PathBuf::from(std::env::var_os("SIFLUX_TOOLS").unwrap())
        .join("runs")
        .join(result["run"].as_str().unwrap())
        .join("manifest.json");
    let manifest: Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    let mcu = format!("atmega{}", cpu.to_ascii_lowercase());
    assert_eq!(manifest["observation"]["direction"], format!("driver of {pin}"));
    assert_eq!(manifest["observation"]["level"], format!("level of {pin}"));
    assert_eq!(result["measurement"]["pin"], format!("D13/P{pin}"));
    assert_eq!(manifest["observation"]["uart"], format!("UART{uart}, bytes when sent"));
    if cpu == "32U4" {
        assert_eq!(result["measurement"]["uart_port"], "Serial1");
        assert_eq!(result["measurement"]["uart"], json!(b"U"));
    }
    assert!(result["measurement"]["not_simulated"].is_null(), "{result}");
    assert_eq!(manifest["mcu"], mcu);
    assert_eq!(manifest["flags"]["mcu"], mcu);
    assert_eq!(result["measurement"]["backend"], format!("SiFlux AVR {} ({mcu})", siflux_avr::VERSION));
    assert_eq!(result["measurement"]["clock_hz"], hz);
    assert_eq!(result["measurement"]["end_exclusive"], 4 * hz);
    assert_eq!(manifest["flags"]["F_CPU"], format!("{hz}L"));
    assert_eq!(manifest["observation"]["score_from_cycle"], hz / 2);
    assert_eq!(manifest["summary"]["measured"], result["measurement"]["measured"]);
    assert_eq!(manifest["board"], profile.fqbn);
    assert_eq!(manifest["build_args"], result["build_args"]);
}
