//! How a program reaches the board: through a USB-UART chip, or over the USB of the chip itself.
use super::{Payload, rom};
use crate::{
    Result,
    boards::{Board, added},
    desktop::ports::Port,
    live::firmware::{Start, upload_spec},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Route {
    /// The USB-UART chip stays connected while it resets the board.
    Bridge,
    /// Leonardo, Micro and boards like them. A running sketch has to restart into the bootloader, which is another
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
/// Sketches from other programs can provide the port themselves. Then it has the numbers of the board, from
/// boards.txt and the variants of Arduino-ESP32 3.3.12.
const NANO_ESP32: (u16, u16) = (0x2341, 0x0070);
/// Also of the XIAO ESP32-S3 Plus.
const SEEED: u16 = 0x2886;
const XIAO_S3: [u16; 4] = [0x0056, 0x8056, 0x0063, 0x8063];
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
    if let Some(ports) = added::ports(board) {
        return ports.bootloaders.contains(&(port.vendor, port.product));
    }
    ARDUINO.contains(&port.vendor) && bootloaders(board.id).contains(&port.product)
}

/// Whether the port may belong to a sketch on this board. One on a Micro may have been built for a Leonardo.
pub(super) fn sketch(board: Board, port: &Port) -> bool {
    if let Some(ports) = added::ports(board) {
        return ports.sketches.contains(&(port.vendor, port.product));
    }
    !bootloaders(board.id).is_empty()
        && ARDUINO.contains(&port.vendor)
        && port.product & SKETCH != 0
        && ["leonardo", "micro"].iter().any(|id| bootloaders(id).contains(&(port.product & !SKETCH)))
}

pub(super) fn usb_jtag(port: &Port) -> bool {
    (port.vendor, port.product) == (ESPRESSIF, USB_JTAG)
}

pub(super) fn find(board: Board, payload: &Payload, port: &Port) -> Result<Route> {
    // The sketch on a Micro may have been built for a Leonardo. The bootloader tells them apart.
    let caterina = ARDUINO.contains(&port.vendor)
        && ["leonardo", "micro"].iter().any(|id| bootloaders(id).contains(&(port.product & !SKETCH)));
    let sketch = port.product & SKETCH != 0;
    let usb = (port.vendor, port.product);
    let xiao = port.vendor == SEEED && XIAO_S3.contains(&port.product);
    let native = port.vendor == ESPRESSIF && port.product != ESP_USB_BRIDGE || xiao || usb == NANO_ESP32;
    let touch = upload_spec(board).is_some_and(|spec| spec.start == Start::Touch);
    if let Some(ports) = added::ports(board) {
        // Those that look the same get the request to restart. Only then SiFlux knows that the bootloader waits.
        return match (ports.sketches.contains(&usb), bootloader(board, port)) {
            (true, _) => Ok(Route::Caterina { running: true }),
            (_, true) => Ok(Route::Caterina { running: false }),
            _ => Err(format!(
                "This is not the USB port of a {}. Choose another port. If the board runs a sketch for another \
                 one, press RESET twice, choose the port of its bootloader and upload within 8 seconds.",
                board.name
            )
            .into()),
        };
    }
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
        Payload::Esp32 { .. } if usb == NANO_ESP32 && board.id != "nano-esp32" => {
            Err("This is the USB port of an Arduino Nano ESP32. Choose that board, or another port.".into())
        }
        Payload::Esp32 { chip, .. } if xiao && *chip != 9 => {
            Err("This is the USB port of a Seeed XIAO ESP32-S3. Choose that board, or another port.".into())
        }
        Payload::Esp32 { chip: 5 | 9 | 13, .. } if native => Err(format!(
            "The sketch on the board provides this USB port. {}. Then choose the port again.",
            rom::by_hand(board)
        )
        .into()),
        Payload::Esp32 { chip: 2, .. } if native => {
            Err("SiFlux cannot upload over the built-in USB of an ESP32-S2. Use the port of its USB-UART chip."
                .into())
        }
        _ if native => Err("This is the built-in USB of an ESP32 chip. Choose its board, or another port.".into()),
        _ if caterina => {
            Err("This is the USB port of an Arduino Leonardo or Micro. Choose that board, or another port.".into())
        }
        _ => Ok(Route::Bridge),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::boards::{self, added::tests::Tools};

    #[test]
    fn ports_only_take_programs_for_the_chip_behind_them() {
        let port = |vendor, product| Port {
            tty: "ttyACM0".into(),
            vendor,
            product,
            driver: Some("cdc_acm".into()),
            serial: None,
            connection: None,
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
        for board in ["xiao-s3", "nano-esp32"] {
            assert_eq!(route(board, Some(9), 0x303a, 0x1001), Ok(Route::UsbJtag));
        }
        // What a new board runs provides the port itself.
        for product in XIAO_S3 {
            assert!(route("xiao-s3", Some(9), SEEED, product).unwrap_err().contains("Hold BOOT"));
        }
        let nano = route("nano-esp32", Some(9), 0x2341, 0x0070).unwrap_err();
        assert!(nano.contains("Connect B1 to GND") && !nano.contains("BOOT"), "{nano}");
        let tools = Tools::new("route");
        let text = "pro.name=Pro µ\npro.upload.tool=avrdude\npro.upload.protocol=avr109\npro.upload.speed=57600\n\
            pro.upload.maximum_size=28672\npro.upload.use_1200bps_touch=true\npro.build.mcu=atmega32u4\n\
            pro.build.vid=0x1B4F\npro.menu.cpu.16=16\npro.menu.cpu.16.build.pid=0x9206\n\
            pro.menu.cpu.16.build.pid.0=0x9205\n\
            same.name=Same\nsame.upload.tool=avrdude\nsame.upload.protocol=avr109\nsame.upload.speed=57600\n\
            same.upload.maximum_size=28672\nsame.upload.use_1200bps_touch=true\nsame.build.mcu=atmega32u4\n\
            same.build.vid=0x1B4F\nsame.build.pid=0x0110\n\
            red.name=Red\nred.upload.tool=avrdude\nred.upload.protocol=arduino\nred.upload.speed=115200\n\
            red.upload.maximum_size=32256\nred.build.mcu=atmega328p\n";
        tools.add("maker", "1", &[("boards.txt", text)]).unwrap();
        added::load(&tools.root);
        assert_eq!(route("maker:avr:pro", None, 0x1b4f, 0x9206), running);
        assert_eq!(route("maker:avr:pro", None, 0x1b4f, 0x9205), waiting);
        assert_eq!(route("maker:avr:same", None, 0x1b4f, 0x0110), running);
        assert_eq!(route("maker:avr:red", None, 0x1a86, 0x7523), Ok(Route::Bridge));
        for (board, chip, vendor, product, reason) in [
            ("maker:avr:pro", None, 0x2341, 0x8036, "not the USB port of a Pro µ"),
            ("maker:avr:pro", None, 0x1b4f, 0x9204, "not the USB port of a Pro µ"),
            ("maker:avr:pro", None, 0x1a86, 0x7523, "not the USB port of a Pro µ"),
            ("maker:avr:red", None, 0x2341, 0x8036, "Leonardo or Micro"),
            ("maker:avr:red", None, 0x303a, 0x1001, "ESP32 chip"),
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
            ("uno", None, 0x2341, 0x0070, "ESP32 chip"),
            ("esp32s3", Some(9), 0x2341, 0x0070, "Arduino Nano ESP32"),
            ("esp32", Some(0), 0x2886, 0x0056, "XIAO ESP32-S3"),
            ("xiao-c3", Some(5), 0x2886, 0x0056, "XIAO ESP32-S3"),
            ("d1-mini", None, 0x2341, 0x8036, "Leonardo or Micro"),
        ] {
            let error = route(board, chip, vendor, product).unwrap_err();
            assert!(error.contains(reason), "{board} {vendor:04x}:{product:04x}: {error}");
        }
    }
}
