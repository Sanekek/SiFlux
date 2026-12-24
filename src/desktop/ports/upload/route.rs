//! How a program reaches the board: through a USB-UART chip, or over the USB of the chip itself.
use super::Payload;
use crate::{
    Result,
    boards::Board,
    desktop::ports::Port,
    live::firmware::{Start, upload_spec},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Route {
    /// The USB-UART chip stays connected while it resets the board.
    Bridge,
    /// Leonardo and Micro. A running sketch has to restart into the bootloader, which is another
    /// USB device.
    Caterina { running: bool },
    /// The USB of an ESP32-S3, C3 or C6. It normally stays connected during a reset.
    UsbJtag,
}

const ARDUINO: [u16; 2] = [0x2341, 0x2a03];
/// What a sketch adds to the product number of its bootloader.
const SKETCH: u16 = 0x8000;
const ESPRESSIF: u16 = 0x303a;
const USB_JTAG: u16 = 0x1001;
/// Espressif's own USB-UART chip.
const ESP_USB_BRIDGE: u16 = 0x1002;

/// The product numbers in boards.txt of Arduino AVR 1.8.8.
fn bootloaders(board: &str) -> &'static [u16] {
    match board {
        "leonardo" => &[0x0036],
        "micro" => &[0x0037, 0x0237],
        _ => &[],
    }
}

/// Whether the bootloader of this board waits for a program on the port.
pub(super) fn bootloader(board: Board, port: &Port) -> bool {
    ARDUINO.contains(&port.vendor) && bootloaders(board.id).contains(&port.product)
}

pub(super) fn usb_jtag(port: &Port) -> bool {
    (port.vendor, port.product) == (ESPRESSIF, USB_JTAG)
}

pub(super) fn find(board: Board, payload: &Payload, port: &Port) -> Result<Route> {
    // The sketch on a Micro may have been built for a Leonardo. The bootloader tells them apart.
    let caterina = ARDUINO.contains(&port.vendor)
        && ["leonardo", "micro"].iter().any(|id| bootloaders(id).contains(&(port.product & !SKETCH)));
    let sketch = port.product & SKETCH != 0;
    let espressif = port.vendor == ESPRESSIF && port.product != ESP_USB_BRIDGE;
    let touch = upload_spec(board.id).is_some_and(|spec| spec.start == Start::Touch);
    match payload {
        Payload::Avr { .. } if touch && caterina && (sketch || bootloader(board, port)) => {
            Ok(Route::Caterina { running: sketch })
        }
        Payload::Avr { .. } if touch && caterina => {
            Err("This board has another bootloader. Choose Arduino Leonardo or Arduino Micro to match it.".into())
        }
        Payload::Avr { .. } if touch => {
            Err("This is not the USB port of an Arduino Leonardo or Micro. Choose another port.".into())
        }
        Payload::Esp32 { chip: 5 | 9 | 13, .. } if usb_jtag(port) => Ok(Route::UsbJtag),
        Payload::Esp32 { chip: 5 | 9 | 13, .. } if espressif => {
            Err("The sketch on the board provides this USB port. Hold BOOT, press RESET and release BOOT. Then choose the port again.".into())
        }
        Payload::Esp32 { chip: 2, .. } if espressif => {
            Err("SiFlux cannot upload over the built-in USB of an ESP32-S2. Use the port of its USB-UART chip.".into())
        }
        _ if espressif => Err("This is the built-in USB of an ESP32 chip. Choose its board, or another port.".into()),
        _ if caterina => {
            Err("This is the USB port of an Arduino Leonardo or Micro. Choose that board, or another port.".into())
        }
        _ => Ok(Route::Bridge),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::boards;

    #[test]
    fn ports_only_take_programs_for_the_chip_behind_them() {
        let port = |vendor, product| Port {
            tty: "ttyACM0".into(),
            vendor,
            product,
            driver: Some("cdc_acm".into()),
            serial: None,
        };
        let payload = |board: &str, chip: Option<u16>| match chip {
            _ if ["nodemcu", "d1-mini", "esp8266"].contains(&board) => Payload::Esp8266 { image: vec![] },
            Some(chip) => Payload::Esp32 { chip, boot: vec![], partitions: vec![], ota: vec![], app: vec![] },
            None => Payload::Avr { hex: vec![], flash: vec![] },
        };
        let route = |board: &str, chip, vendor, product| {
            find(boards::find(board).unwrap(), &payload(board, chip), &port(vendor, product))
                .map_err(|e| e.to_string())
        };
        let running = Ok(Route::Caterina { running: true });
        let waiting = Ok(Route::Caterina { running: false });
        for (board, vendor, product, expected) in [
            ("leonardo", 0x2341, 0x8036, &running),
            ("leonardo", 0x2a03, 0x8036, &running),
            ("leonardo", 0x2341, 0x8037, &running),
            ("leonardo", 0x2341, 0x0036, &waiting),
            ("micro", 0x2341, 0x8037, &running),
            ("micro", 0x2341, 0x8237, &running),
            ("micro", 0x2341, 0x0237, &waiting),
            ("uno", 0x2341, 0x0043, &Ok(Route::Bridge)),
            ("mega2560", 0x1a86, 0x7523, &Ok(Route::Bridge)),
            ("nodemcu", 0x10c4, 0xea60, &Ok(Route::Bridge)),
            ("d1-mini", 0x1a86, 0x7523, &Ok(Route::Bridge)),
            ("esp8266", 0x303a, 0x1002, &Ok(Route::Bridge)),
        ] {
            assert_eq!(&route(board, None, vendor, product), expected, "{board} {vendor:04x}:{product:04x}");
        }
        for (board, chip) in [("esp32s3", 9), ("esp32c3", 5), ("esp32c6", 13)] {
            assert_eq!(route(board, Some(chip), 0x303a, 0x1001), Ok(Route::UsbJtag));
            assert_eq!(route(board, Some(chip), 0x303a, 0x1002), Ok(Route::Bridge));
            assert_eq!(route(board, Some(chip), 0x10c4, 0xea60), Ok(Route::Bridge));
            assert!(route(board, Some(chip), 0x303a, 0x4001).unwrap_err().contains("Hold BOOT"));
        }
        for (board, chip, vendor, product, reason) in [
            ("leonardo", None, 0x2341, 0x0037, "another bootloader"),
            ("leonardo", None, 0x2341, 0x0043, "not the USB port"),
            ("leonardo", None, 0x1234, 0x0036, "not the USB port"),
            ("micro", None, 0x303a, 0x1001, "not the USB port"),
            ("uno", None, 0x2341, 0x8036, "Leonardo or Micro"),
            ("uno", None, 0x303a, 0x1001, "ESP32 chip"),
            ("esp32", Some(0), 0x303a, 0x1001, "ESP32 chip"),
            ("esp32", Some(0), 0x2341, 0x0036, "Leonardo or Micro"),
            ("esp32s2", Some(2), 0x303a, 0x0002, "ESP32-S2"),
            ("nodemcu", None, 0x303a, 0x1001, "ESP32 chip"),
            ("d1-mini", None, 0x2341, 0x8036, "Leonardo or Micro"),
        ] {
            let error = route(board, chip, vendor, product).unwrap_err();
            assert!(error.contains(reason), "{board} {vendor:04x}:{product:04x}: {error}");
        }
    }
}
