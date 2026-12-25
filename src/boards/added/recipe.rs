//! How a program reaches an added AVR board: what its `boards.txt` says about the chip and its bootloader. Only
//! values that SiFlux knows count. The commands that the makers wrote for their uploads never run.
use super::{super::Choice, Added, Board, Pins, Setting};
use crate::live::firmware::{Start, UploadSpec};
use std::collections::HashMap;

/// Chips that AVRDUDE writes through a serial bootloader, and how many kilobytes of flash they have.
#[rustfmt::skip]
const CHIPS: &[(&str, u64)] = &[
    ("atmega8", 8), ("atmega8a", 8), ("atmega88", 8), ("atmega88a", 8), ("atmega88p", 8), ("atmega88pa", 8),
    ("atmega88pb", 8), ("atmega8515", 8), ("atmega8535", 8),
    ("atmega16", 16), ("atmega16a", 16), ("atmega162", 16), ("atmega164a", 16), ("atmega164p", 16),
    ("atmega164pa", 16), ("atmega168", 16), ("atmega168a", 16), ("atmega168p", 16), ("atmega168pa", 16),
    ("atmega168pb", 16), ("atmega16u4", 16),
    ("atmega32", 32), ("atmega32a", 32), ("atmega324a", 32), ("atmega324p", 32), ("atmega324pa", 32),
    ("atmega324pb", 32), ("atmega328", 32), ("atmega328p", 32), ("atmega328pb", 32), ("atmega32u4", 32),
    ("atmega64", 64), ("atmega64a", 64), ("atmega640", 64), ("atmega644", 64), ("atmega644a", 64),
    ("atmega644p", 64), ("atmega644pa", 64),
    ("atmega128", 128), ("atmega128a", 128), ("atmega1280", 128), ("atmega1281", 128), ("atmega1284", 128),
    ("atmega1284p", 128),
    ("atmega2560", 256), ("atmega2561", 256),
];

/// Each with how its bootloader starts.
const PROTOCOLS: [(&str, Start); 4] = [
    ("arduino", Start::LongPulse),
    ("urclock", Start::LongPulse),
    ("wiring", Start::ShortPulse),
    ("avr109", Start::Touch),
];

/// Every system can set these.
pub(crate) const SPEEDS: [u32; 10] =
    [4800, 9600, 19200, 38400, 57600, 115_200, 230_400, 460_800, 500_000, 1_000_000];

/// Enough for every board file, and an end for those that name themselves.
const MAX_LOOKUPS: usize = 32;
/// Longer than any value that counts here.
const MAX_VALUE: usize = 256;

/// The vendor and product number of a USB device.
type Usb = (u16, u16);

/// A property that only counts with one choice of a menu.
#[derive(Debug, PartialEq, Eq)]
struct Extra {
    menu: String,
    choice: String,
    key: String,
    value: String,
}

/// What `boards.txt` says about uploads to one board.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Recipe {
    base: Vec<(String, String)>,
    extras: Vec<Extra>,
    /// Every menu with the choice that Arduino takes by itself, also those that SiFlux cannot offer.
    menus: Vec<(String, String)>,
}

fn matters(key: &str) -> bool {
    key == "build.mcu"
        || ["upload.", "upload_port.", "vid.", "pid.", "build.vid", "build.pid"]
            .iter()
            .any(|start| key.starts_with(start))
}

impl Recipe {
    pub fn add(&mut self, key: &str, value: &str) {
        if matters(key) {
            self.base.push((key.into(), value.into()));
        }
    }

    pub fn add_for(&mut self, menu: &str, choice: &str, key: &str, value: &str) {
        if matters(key) {
            self.extras.push(Extra {
                menu: menu.into(),
                choice: choice.into(),
                key: key.into(),
                value: value.into(),
            });
        }
    }

    /// With the menus of the board in their order. Boards for other tools need none of this.
    pub fn finish<'a>(mut self, menus: impl Iterator<Item = (&'a str, &'a str)>) -> Self {
        let base = self.base.iter().map(|(key, value)| (key, value));
        let mut all = base.chain(self.extras.iter().map(|extra| (&extra.key, &extra.value)));
        if !all.any(|(key, value)| key.starts_with("upload.tool") && is_avrdude(value)) {
            return Self::default();
        }
        self.menus = menus.map(|(menu, choice)| (menu.into(), choice.into())).collect();
        self
    }
}

/// The name may start with that of another package.
fn is_avrdude(tool: &str) -> bool {
    tool.rsplit(':').next() == Some("avrdude")
}

fn number(text: &str) -> Option<u16> {
    let digits = text.strip_prefix("0x").or_else(|| text.strip_prefix("0X"))?;
    u16::from_str_radix(digits, 16).ok()
}

/// The properties of a board with its settings.
struct Properties<'a>(HashMap<&'a str, &'a str>);

impl<'a> Properties<'a> {
    fn new(added: &'static Added, board: Board) -> Self {
        let recipe = &added.recipe;
        let mut all: HashMap<&str, &str> =
            recipe.base.iter().map(|(key, value)| (key.as_str(), value.as_str())).collect();
        for (menu, standard) in &recipe.menus {
            let setting = added.menus.iter().find(|known| known.id == *menu).map(Setting::Menu);
            let choice = setting
                .and_then(|setting| board.chosen(setting))
                .map_or(standard.as_str(), |Choice { id, .. }| id);
            let extras = recipe.extras.iter().filter(|extra| extra.menu == *menu && extra.choice == choice);
            all.extend(extras.map(|extra| (extra.key.as_str(), extra.value.as_str())));
        }
        Self(all)
    }

    /// None if it is not there or needs something that SiFlux does not know.
    fn get(&self, key: &str) -> Option<String> {
        let mut lookups = MAX_LOOKUPS;
        self.expand(key, &mut lookups)
    }

    fn expand(&self, key: &str, lookups: &mut usize) -> Option<String> {
        *lookups = lookups.checked_sub(1)?;
        let mut rest = *self.0.get(key).filter(|value| value.len() <= MAX_VALUE)?;
        let mut text = String::new();
        while let Some((before, after)) = rest.split_once('{') {
            let (name, after) = after.split_once('}')?;
            text = text + before + &self.expand(name, lookups)?;
            rest = after;
        }
        Some(text + rest)
    }

    fn usb(&self, vendor: &str, product: &str) -> Option<Usb> {
        let vendor = self.get(vendor).or_else(|| self.get("build.vid"))?;
        Some((number(&vendor)?, number(&self.get(product)?)?))
    }

    /// Every USB device that the board can be.
    fn listed(&self) -> Vec<Usb> {
        let pair = |key: &&str| {
            if let Some(n) = key.strip_prefix("pid.") {
                self.usb(&format!("vid.{n}"), key)
            } else if let Some(n) = key.strip_prefix("build.pid.") {
                self.usb(&format!("build.vid.{n}"), key)
            } else {
                let port = key.strip_prefix("upload_port.")?.strip_suffix(".pid")?;
                self.usb(&format!("upload_port.{port}.vid"), key)
            }
        };
        let mut all: Vec<_> = self.0.keys().filter_map(pair).collect();
        all.sort_unstable();
        all.dedup();
        all
    }
}

/// The USB devices of a board whose chip answers itself.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Ports {
    pub sketches: Vec<Usb>,
    pub bootloaders: Vec<Usb>,
}

/// What Arduino adds to the product number of a bootloader for the sketch.
const SKETCH: u16 = 0x8000;

impl Ports {
    fn read(properties: &Properties) -> Option<Self> {
        let own = properties.usb("build.vid", "build.pid")?;
        let listed = properties.listed();
        let is_sketch = |(vendor, product): &Usb| {
            *product == own.1 || product & SKETCH != 0 && listed.contains(&(*vendor, product & !SKETCH))
        };
        let (mut sketches, mut bootloaders): (Vec<_>, Vec<_>) = listed.iter().copied().partition(is_sketch);
        if !sketches.contains(&own) {
            sketches.push(own);
        }
        // Some only name the sketch and keep to the numbers that Arduino uses. On others both look the same.
        if bootloaders.is_empty() {
            bootloaders.push((own.0, own.1 & !SKETCH));
        }
        Some(Self { sketches, bootloaders })
    }
}

fn properties(board: Board) -> Option<Properties<'static>> {
    match board.pins {
        Pins::Added(added) if !added.recipe.base.is_empty() => Some(Properties::new(added, board)),
        _ => None,
    }
}

/// None if the board needs another tool, or anything that SiFlux does not know.
pub(crate) fn upload_spec(board: Board) -> Option<UploadSpec> {
    let properties = properties(board)?;
    let get = |key| properties.get(key);
    get("upload.tool.default").or_else(|| get("upload.tool")).filter(|tool| is_avrdude(tool))?;
    let protocol = get("upload.protocol")?;
    let (protocol, start) = PROTOCOLS.into_iter().find(|(name, _)| *name == protocol)?;
    let touch = get("upload.use_1200bps_touch").as_deref() == Some("true");
    if touch != (start == Start::Touch) || touch && Ports::read(&properties).is_none() {
        return None;
    }
    let baud = get("upload.speed")?.parse().ok().filter(|baud| SPEEDS.contains(baud))?;
    let chip = get("build.mcu")?.to_ascii_lowercase();
    let (mcu, flash) = CHIPS.iter().find(|(name, _)| *name == chip)?;
    // The rest of the flash has the bootloader.
    let room = get("upload.maximum_size")?.parse().ok().filter(|room| (1..flash * 1024).contains(room))?;
    Some(UploadSpec { mcu, protocol, baud, start, room })
}

/// The USB devices of a board whose chip answers itself. None for boards with a USB-UART chip.
pub(crate) fn ports(board: Board) -> Option<Ports> {
    upload_spec(board).filter(|spec| spec.start == Start::Touch)?;
    Ports::read(&properties(board)?)
}

#[cfg(test)]
mod tests;
