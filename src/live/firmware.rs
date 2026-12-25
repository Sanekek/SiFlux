//! AVR application images for the bootloaders of Arduino. The enclosing build record supplies
//! run, source, tool and board identities. No device authority is issued here.
use super::{Board, Result, Value, json, sha};
use crate::boards::{Family, added};

/// What makes the bootloader listen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Start {
    /// The USB-UART chip holds the reset line for 250 ms.
    LongPulse,
    /// The same for 50 ms.
    ShortPulse,
    /// The chip is the USB device itself. A sketch restarts it when its port closes at 1200 baud.
    Touch,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct UploadSpec {
    pub mcu: &'static str,
    pub protocol: &'static str,
    pub baud: u32,
    pub start: Start,
    /// How many bytes the bootloader leaves for the program.
    pub room: u64,
}

/// Fixed boards are verified against Arduino AVR 1.8.8 boards.txt. Others have what their own says.
pub(crate) fn upload_spec(board: Board) -> Option<UploadSpec> {
    if board.family() == Family::Added {
        return added::upload_spec(board);
    }
    let (mcu, protocol, baud, start) = match board.id {
        "uno" | "nano" | "mini" => ("atmega328p", "arduino", 115200, Start::LongPulse),
        "nano-old" | "pro" | "pro328-8" | "diecimila" | "lilypad" | "fio" => {
            ("atmega328p", "arduino", 57600, Start::LongPulse)
        }
        "nano168" | "pro168" | "pro168-8" | "mini168" | "diecimila168" | "lilypad168" => {
            ("atmega168", "arduino", 19200, Start::LongPulse)
        }
        "mega2560" => ("atmega2560", "wiring", 115200, Start::ShortPulse),
        "mega1280" => ("atmega1280", "arduino", 57600, Start::LongPulse),
        "leonardo" | "micro" => ("atmega32u4", "avr109", 57600, Start::Touch),
        _ => return None,
    };
    Some(UploadSpec { mcu, protocol, baud, start, room: board.flash_limit() })
}

/// The program in a HEX file. Fails unless it starts at zero, has no holes and fits below the bootloader.
pub(crate) fn image(spec: &UploadSpec, hex: &[u8]) -> Result<Vec<u8>> {
    if hex.len() as u64 > 4 * spec.room || !hex.is_ascii() {
        return Err("Invalid or oversized AVR HEX file".into());
    }

    // Accept only contiguous data starting at zero, followed by exactly one
    // EOF. Binary conversion alone can hide rebasing, holes and overlaps.
    let mut base = 0;
    let mut extended = false;
    let mut flash = vec![];
    let mut eof = false;
    for line in std::str::from_utf8(hex)?.lines() {
        if eof {
            return Err("Unexpected record after HEX end of file".into());
        }
        let body = line.strip_prefix(':').ok_or("Missing HEX record prefix")?;
        if !(10..=520).contains(&body.len())
            || !body.len().is_multiple_of(2)
            || !body.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return Err("Malformed HEX record".into());
        }
        let mut record = [0u8; 260];
        let bytes = &mut record[..body.len() / 2];
        for (i, byte) in bytes.iter_mut().enumerate() {
            *byte = u8::from_str_radix(&body[i * 2..i * 2 + 2], 16)?;
        }
        if usize::from(bytes[0]) + 5 != bytes.len() || bytes.iter().copied().fold(0u8, u8::wrapping_add) != 0 {
            return Err("Incorrect HEX record length or checksum".into());
        }
        let address = usize::from(u16::from_be_bytes([bytes[1], bytes[2]]));
        let data = &bytes[4..bytes.len() - 1];
        match bytes[3] {
            0 if base + address == flash.len() && !data.is_empty() && address + data.len() <= 65536 => {
                extended = false;
                flash.extend_from_slice(data);
            }
            1 if address == 0 && data.is_empty() && !extended => eof = true,
            // AVR objcopy can use segment or linear addresses above 64 KiB.
            2 | 4 if spec.room > 1 << 16 && address == 0 && data.len() == 2 && !extended => {
                let shift = if bytes[3] == 2 { 4 } else { 16 };
                base = usize::from(u16::from_be_bytes([data[0], data[1]])) << shift;
                if base != flash.len() || base == 0 || !base.is_multiple_of(65536) {
                    return Err("Unexpected Mega HEX address extension".into());
                }
                extended = true;
            }
            _ => return Err("Unsupported HEX record or noncontiguous AVR application".into()),
        }
    }
    if !eof {
        return Err("Incomplete AVR HEX application".into());
    }
    if flash.is_empty() || !flash.len().is_multiple_of(2) || flash.len() as u64 > spec.room {
        return Err("AVR application must fit below the bootloader and contain whole words".into());
    }
    Ok(flash)
}

pub(crate) fn prepare(board: Board, hex: &[u8], flash: &[u8]) -> Result<Value> {
    let spec = upload_spec(board).ok_or("Unsupported upload profile")?;
    if image(&spec, hex)? != flash {
        return Err("AVR HEX data differs from the simulation image".into());
    }
    Ok(json!({
        "schema": 1, "board": board.fqbn(), "mcu": spec.mcu, "protocol": spec.protocol, "baud": spec.baud,
        "hex_sha256": sha(hex), "chip_erase": false,
        "regions": [{"memory": "flash", "role": "application",
            "bytes_half_open": [0, flash.len()], "sha256": sha(flash)}]
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::boards::{self, UNO};

    fn prepare(hex: &[u8], flash: &[u8]) -> Result<Value> {
        super::prepare(UNO, hex, flash)
    }

    #[test]
    fn mega_banks_and_bootloader_boundary() {
        let mega = boards::find("mega2560").unwrap();
        let mut hex = String::new();
        for offset in (0..253952usize).step_by(16) {
            if offset > 0 && offset.is_multiple_of(65536) {
                let bank = (offset >> 16) as u8;
                hex.push_str(&format!(":0200000400{bank:02X}{:02X}\n", (6 + bank).wrapping_neg()));
            }
            let address = offset as u16;
            let [hi, lo] = address.to_be_bytes();
            let sum = 16u8.wrapping_add(hi).wrapping_add(lo);
            hex.push_str(&format!(":10{address:04X}00{:032X}{:02X}\n", 0, sum.wrapping_neg()));
        }
        hex.push_str(":00000001FF\n");
        let image = vec![0; 253952];
        let manifest = super::prepare(mega, hex.as_bytes(), &image).unwrap();
        assert_eq!(manifest["mcu"], "atmega2560");
        assert_eq!(manifest["board"], "arduino:avr:mega:cpu=atmega2560");
        let segment = hex.replace(":020000040001F9", ":020000021000EC");
        assert!(super::prepare(mega, segment.as_bytes(), &image).is_ok());
        let gap = hex.replace(":020000040001F9", ":020000040002F8");
        assert!(super::prepare(mega, gap.as_bytes(), &image).is_err());
        let oversized = hex.replace(":00000001FF", ":02E0000000001E\n:00000001FF");
        assert!(super::prepare(mega, oversized.as_bytes(), &vec![0; 253954]).is_err());
    }

    const HEX: &str = ":020000000102FB\r\n:020002000304F5\r\n:00000001FF\r\n";
    const IMAGE: &[u8] = &[1, 2, 3, 4];

    #[test]
    fn binds_original_file_and_exact_application_range() {
        let manifest = prepare(HEX.as_bytes(), IMAGE).unwrap();
        assert_eq!(
            manifest,
            json!({
                "schema":1, "board":"arduino:avr:uno", "mcu":"atmega328p", "protocol":"arduino", "baud":115200,
                "hex_sha256":sha(HEX.as_bytes()), "chip_erase":false,
                "regions":[{"memory":"flash","role":"application","bytes_half_open":[0,4],"sha256":sha(IMAGE)}]
            })
        );
        let lf = prepare(HEX.replace('\r', "").as_bytes(), IMAGE).unwrap();
        assert_eq!(lf["regions"], manifest["regions"]);
        assert_ne!(lf["hex_sha256"], manifest["hex_sha256"]);
    }

    #[test]
    fn rejects_ambiguous_addresses_and_corrupt_records() {
        for invalid in [
            HEX.replace("0002000304F5", "0000000304F7"), // overlap
            HEX.replace("0002000304F5", "0004000304F3"), // hole
            HEX.replace("0000000102FB", "0002000102F9"), // rebased
            HEX.replace("0102FB", "0102FA"),
            HEX.replace("020000000102FB", "010000000102FC"),
            HEX.replace("0102FB", "+102FB"),
            HEX.replace("0102FB", "é02FB"),
            HEX.replace(":00000001FF", ""),
            HEX.replace(":00000001FF", ":00000101FE"),
            format!("{HEX}:00000001FF"),
            format!(":020000040001F9\n{HEX}"),
            format!(":{}\n{HEX}", "0".repeat(522)),
        ] {
            assert!(prepare(invalid.as_bytes(), IMAGE).is_err(), "{invalid}");
        }
    }

    #[test]
    fn rejects_swapped_truncated_and_oversized_images() {
        for image in [&[][..], &[1, 2, 3], &[1, 2], &[1, 2, 3, 5], &[1, 2, 3, 4, 5, 6]] {
            assert!(prepare(HEX.as_bytes(), image).is_err());
        }
        let mut hex = String::new();
        for address in (0..0x7e00u16).step_by(16) {
            let [hi, lo] = address.to_be_bytes();
            let sum = 16u8.wrapping_add(hi).wrapping_add(lo);
            hex.push_str(&format!(":10{address:04X}00{:032X}{:02X}\n", 0, sum.wrapping_neg()));
        }
        let image = vec![0; 0x7e00];
        assert!(prepare(format!("{hex}:00000001FF").as_bytes(), &image).is_ok());
        hex.push_str(":027E0000000080\n:00000001FF\n");
        assert!(prepare(hex.as_bytes(), &vec![0; 0x7e02]).is_err());
    }
}
