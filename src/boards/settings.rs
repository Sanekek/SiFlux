//! What a module can have more or less of: memory, flash, and where its Serial goes. Arduino calls them
//! menus of a board. SiFlux only knows the values below and those in the files of added boards, so nothing
//! else reaches a build.
use super::{Board, Family, Pins, added, find};
use serde::{Deserialize, Serialize};
use std::fmt;

/// In the order that people see them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Setting {
    Psram,
    FlashSize,
    FlashMode,
    AppSpace,
    Serial,
    /// One of an added board.
    Menu(&'static Menu),
}

/// A setting as the files of an added board describe it.
#[derive(Debug, PartialEq, Eq)]
pub struct Menu {
    /// Its place among those of the board.
    pub(super) slot: usize,
    /// As Arduino writes it.
    pub(super) id: String,
    pub(super) name: String,
    pub(super) choices: Vec<Choice>,
}

/// One value of a setting.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Choice {
    /// As Arduino writes it.
    pub id: &'static str,
    pub label: &'static str,
    /// How to tell that it is the right one.
    pub hint: &'static str,
}

/// The place of each value among those that its board has. Zero is what Arduino builds without settings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Settings([u8; Settings::SLOTS]);

impl Settings {
    /// Boards that others made have up to 23 menus.
    pub const SLOTS: usize = 32;
    pub const STANDARD: Self = Self([0; Self::SLOTS]);
}

/// How flash is divided. The program always starts at 0x10000.
pub(crate) struct Space {
    id: &'static str,
    label: &'static str,
    /// Below `tools/partitions` in the ESP32 core.
    pub file: &'static str,
    pub sha256: &'static str,
    /// Room for the program in bytes.
    pub app: u64,
    /// Megabytes of flash that it needs.
    pub flash: u64,
}

const fn space(
    id: &'static str,
    label: &'static str,
    file: &'static str,
    sha256: &'static str,
    app: u64,
    flash: u64,
) -> Space {
    Space { id, label, file, sha256, app, flash }
}

#[rustfmt::skip]
const SPACES: &[Space] = &[
    space("default", "1.2 MB ×2 · 1.4 MB files", "default.csv", "2683fd26b661bc909dcb8a9f05723d36c4000f9396995941a278fda409b753f7", 0x14_0000, 4),
    space("min_spiffs", "1.9 MB ×2 · 128 KB files", "min_spiffs.csv", "fe66cdf53d5216316f59ec446e68820b32de1de31d751799d48a8df2452f72fa", 0x1e_0000, 4),
    space("no_fs", "1.9 MB ×2 · no files", "no_fs.csv", "187d1c3770f98d45a04cadb14501c4088fb68002ae6374ff3183f728ffe95873", 0x1f_0000, 4),
    space("no_ota", "2 MB · 1.9 MB files", "no_ota.csv", "1dd549d5aa065beb4303f4d477053a958acf1bae11625cd3349a0c478dd7e06d", 0x20_0000, 4),
    space("huge_app", "3 MB · 0.9 MB files", "huge_app.csv", "46c75a0243c80cae6a1a95cc28b47a29ff6c8239d370986c39332596758c17de", 0x30_0000, 4),
    space("noota_3g", "1 MB · 2.9 MB files", "noota_3g.csv", "e90b698ebf78fabaa163c31369c556063f7bd1f85c45659e93f3071091f2f038", 0x10_0000, 4),
    space("default_8MB", "3.2 MB ×2 · 1.5 MB files", "default_8MB.csv", "ab2f33c14eb855054613fd3a4ba85457ae281c6f371c25931ccc763bc79cb0e2", 0x33_0000, 8),
    space("app3M_fat9M_16MB", "3 MB ×2 · 9.9 MB FAT", "app3M_fat9M_16MB.csv", "7e9c47a69c32d377ea06ce01c26293aa92b1b244d3e16cce3b5bc4da9e28cbe7", 0x30_0000, 16),
    space("app3M_fat9M_fact512k_16MB", "3 MB ×2 · 9.4 MB FAT", "app3M_fat9M_fact512k_16MB.csv", "d9a17acf0e43d3093c44539482fe2735fc6eee7bad991a6e2fab164fead5baf1", 0x30_0000, 16),
    space("fatflash", "2 MB ×2 · 11.9 MB FAT", "ffat.csv", "4eda1865024fb715bf5ba51ff4c193f13acdb5ec2aebab7ba03d45c0c517faf8", 0x20_0000, 16),
    space("app5M_little24M_32MB", "4.5 MB ×2 · 22.9 MB files", "large_littlefs_32MB.csv", "8a683063895668ce889504835c73d75cf0a2eda8507e8bf9fe6b30546e8b4257", 0x48_0000, 32),
    space("app13M_data7M_32MB", "12.5 MB ×2 · 6.7 MB files", "default_32MB.csv", "99430a0cc1c6b51e2eb361baac8f3cbce408a9a3af8b7997caaf4da0883fbf0c", 0xc8_0000, 32),
];

/// The simulator has the least flash that a board can have. With 4 MB, this leaves the most room for a program.
const LARGEST_IN_4_MB: &str = "huge_app";

impl Setting {
    pub const ALL: [Self; 5] = [Self::Psram, Self::FlashSize, Self::FlashMode, Self::AppSpace, Self::Serial];

    fn slot(self) -> usize {
        match self {
            Self::Psram => 0,
            Self::FlashSize => 1,
            Self::FlashMode => 2,
            Self::AppSpace => 3,
            Self::Serial => 4,
            Self::Menu(menu) => menu.slot,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Psram => "PSRAM",
            Self::FlashSize => "Flash size",
            Self::FlashMode => "Flash mode",
            Self::AppSpace => "App space",
            Self::Serial => "Serial",
            Self::Menu(menu) => &menu.name,
        }
    }

    /// How to find the right value. Empty if nobody wrote it down.
    pub fn help(self) -> &'static str {
        match self {
            Self::Menu(_) => "",
            Self::Psram => {
                "Extra memory in the module. N16R8 on its cover means 16 MB of flash and 8 MB of PSRAM."
            }
            Self::FlashSize => "Memory for programs and files. N16R8 on the module means 16 MB.",
            Self::FlashMode => "How the chip reads its flash. Try DIO if the board does not start.",
            Self::AppSpace => {
                "Room for the program, and for files.\n×2 keeps a second copy for updates over Wi-Fi. FAT needs the FFat library."
            }
            Self::Serial => "Where Serial prints. Choose Built-in USB if the cable goes straight to the chip.",
        }
    }

    /// What Arduino calls it.
    fn menu(self) -> &'static str {
        match self {
            Self::Psram => "PSRAM",
            Self::FlashSize => "FlashSize",
            Self::FlashMode => "FlashMode",
            Self::AppSpace => "PartitionScheme",
            Self::Serial => "CDCOnBoot",
            Self::Menu(menu) => &menu.id,
        }
    }

    /// Every value that a board has, the standard one first.
    fn values(self, board: &str) -> impl Iterator<Item = &'static str> {
        let menu: &[Choice] = if let Self::Menu(menu) = self { &menu.choices } else { &[] };
        self.known(board).iter().copied().chain(menu.iter().map(|choice| choice.id))
    }

    fn known(self, board: &str) -> &'static [&'static str] {
        match (self, board) {
            (Self::Psram, "esp32" | "esp32s2") => &["disabled", "enabled"],
            (Self::Psram, "esp32s3") => &["disabled", "enabled", "opi"],
            (Self::Psram, "xiao-s3") => &["disabled", "opi"],
            (Self::FlashSize, "esp32" | "esp32s2" | "esp32c3" | "esp32c6") => &["4M", "8M", "16M"],
            (Self::FlashSize, "esp32s3") => &["4M", "8M", "16M", "32M"],
            (Self::FlashMode, "esp32" | "esp32cam" | "esp32s2" | "esp32c3" | "esp32c6" | "c6-supermini") => {
                &["qio", "dio"]
            }
            (Self::FlashMode, "esp32s3") => &["qio", "dio", "opi"],
            (Self::AppSpace, "esp32" | "esp32s2" | "esp32c3" | "esp32c6") => &[
                "default",
                "min_spiffs",
                "no_fs",
                "no_ota",
                "huge_app",
                "noota_3g",
                "default_8MB",
                "app3M_fat9M_16MB",
                "fatflash",
            ],
            (Self::AppSpace, "esp32s3") => &[
                "default",
                "min_spiffs",
                "no_fs",
                "no_ota",
                "huge_app",
                "noota_3g",
                "default_8MB",
                "app3M_fat9M_16MB",
                "fatflash",
                "app5M_little24M_32MB",
                "app13M_data7M_32MB",
            ],
            // Not `default`: Arduino takes a program of 3 MB for it, but only 1.2 MB fit.
            (Self::AppSpace, "esp32cam") => &["huge_app", "min_spiffs", "no_ota", "noota_3g"],
            (Self::AppSpace, "lolin32") => &["default", "min_spiffs", "no_ota"],
            (Self::AppSpace, "c3-supermini" | "c6-supermini" | "xiao-c3") => {
                &["default", "min_spiffs", "no_ota", "huge_app", "noota_3g"]
            }
            (Self::AppSpace, "xiao-c6") => &["default", "no_ota", "huge_app", "noota_3g"],
            (Self::Serial, "esp32s2" | "esp32s3" | "esp32c3" | "esp32c6") => &["default", "cdc"],
            _ => &[],
        }
    }

    fn choice(self, board: &str, id: &'static str) -> Choice {
        let (label, hint) = match (self, id) {
            (Self::Menu(menu), id) => {
                let known = menu.choices.iter().find(|choice| choice.id == id);
                (known.map_or(id, |choice| choice.label), "")
            }
            (Self::Psram, "disabled") => ("Off", ""),
            (Self::Psram, "enabled") if board == "esp32s3" => ("QSPI", "module ends in R2"),
            (Self::Psram, "enabled") => ("On", ""),
            (Self::Psram, _) if board == "xiao-s3" => ("On", ""),
            (Self::Psram, _) => ("OPI", "module ends in R8, R16"),
            (Self::FlashSize, "4M") => ("4 MB", ""),
            (Self::FlashSize, "8M") => ("8 MB", ""),
            (Self::FlashSize, "16M") => ("16 MB", ""),
            (Self::FlashSize, _) => ("32 MB", "WROOM-2: OPI flash"),
            (Self::FlashMode, "qio") => ("QIO", ""),
            (Self::FlashMode, "dio") => ("DIO", "if QIO does not start"),
            (Self::FlashMode, _) => ("OPI", "WROOM-2 modules"),
            (Self::AppSpace, id) => (SPACES.iter().find(|space| space.id == id).map_or(id, |s| s.label), ""),
            (Self::Serial, "default") => ("USB-UART chip", ""),
            (Self::Serial, _) => ("Built-in USB", ""),
        };
        Choice { id, label, hint }
    }
}

impl Board {
    fn value(self, setting: Setting) -> Option<&'static str> {
        setting.values(self.id).nth(self.settings.0[setting.slot()].into())
    }

    /// Whether a module can have all of this at once, and Arduino a build for it.
    fn fits(self) -> bool {
        let opi = |setting| self.value(setting) == Some("opi");
        self.space().is_none_or(|space| space.flash <= self.flash_megabytes())
            && (!opi(Setting::FlashMode) || opi(Setting::Psram))
    }

    /// What the module has. Few boards without this setting have more than 4 MB.
    pub(crate) fn flash_megabytes(self) -> u64 {
        let size = self.value(Setting::FlashSize).and_then(|size| size.strip_suffix('M')?.parse().ok());
        size.unwrap_or(match self.id {
            "xiao-s3" => 8,
            "nano-esp32" => 16,
            _ => 4,
        })
    }

    /// The settings that this board has.
    pub fn settings(self) -> impl Iterator<Item = Setting> {
        let menus: &[Menu] = if let Pins::Added(added) = self.pins { &added.menus } else { &[] };
        let known = Setting::ALL.into_iter().filter(move |setting| !setting.known(self.id).is_empty());
        known.chain(menus.iter().map(Setting::Menu))
    }

    /// The values that can be picked now, the standard one first.
    pub fn choices(self, setting: Setting) -> impl Iterator<Item = Choice> {
        setting
            .values(self.id)
            .filter(move |id| self.with(setting, id).is_some())
            .map(move |id| setting.choice(self.id, id))
    }

    pub fn chosen(self, setting: Setting) -> Option<Choice> {
        self.value(setting).map(|id| setting.choice(self.id, id))
    }

    /// What differs from the standard settings.
    pub fn changed(self) -> impl Iterator<Item = (Setting, Choice)> {
        let changed = self.settings().filter(move |setting| self.settings.0[setting.slot()] != 0);
        changed.filter_map(move |setting| Some((setting, self.chosen(setting)?)))
    }

    /// The changed settings in one line.
    pub fn summary(self) -> Option<String> {
        let parts: Vec<_> = self.changed().map(|(s, choice)| format!("{} {}", s.name(), choice.label)).collect();
        (!parts.is_empty()).then(|| parts.join(", "))
    }

    fn set(mut self, setting: Setting, id: &str) -> Option<Self> {
        let place = setting.values(self.id).position(|value| value == id)?;
        self.settings.0[setting.slot()] = place.try_into().ok()?;
        Some(self)
    }

    /// Change one setting. Others that no longer go with it become standard again.
    pub fn with(self, setting: Setting, id: &str) -> Option<Self> {
        let next = self.set(setting, id)?;
        let reset = |other: Setting| {
            let mut next = next;
            next.settings.0[other.slot()] = 0;
            next
        };
        let others = [Setting::FlashMode, Setting::AppSpace].into_iter().filter(|other| *other != setting);
        std::iter::once(next).chain(others.map(reset)).find(|board| board.fits())
    }

    /// The board with settings as Arduino writes them.
    pub(super) fn with_all(mut self, settings: Option<&str>) -> Option<Self> {
        for part in settings.iter().flat_map(|settings| settings.split(',')) {
            let (menu, value) = part.split_once('=')?;
            self = self.set(self.settings().find(|setting| setting.menu() == menu)?, value)?;
        }
        self.fits().then_some(self)
    }

    /// The same board without changed settings.
    pub fn standard(mut self) -> Self {
        self.settings = Settings::STANDARD;
        self
    }

    /// What the simulator can take: standard flash, and PSRAM only if every such board has it. Programs keep
    /// their room as far as that flash has it.
    pub fn simulated(self) -> Self {
        let standard = self.standard();
        let Some(id) = self.value(Setting::AppSpace) else { return standard };
        let same = standard.set(Setting::AppSpace, id).filter(|board| board.fits());
        same.or_else(|| standard.set(Setting::AppSpace, LARGEST_IN_4_MB)).unwrap_or(standard)
    }

    /// The pins that PSRAM takes away.
    pub fn taken(self) -> Option<&'static str> {
        match (self.id, self.value(Setting::Psram)?) {
            (_, "disabled") => None,
            ("esp32s3", "opi") => Some("OPI PSRAM uses GPIO33 to GPIO37. Leave them free."),
            // Its pins are not on the header.
            ("xiao-s3", _) => None,
            ("esp32", _) => Some("PSRAM uses GPIO16 and GPIO17 on WROVER modules. Leave them free."),
            _ => Some("PSRAM uses GPIO26. Leave it free."),
        }
    }

    pub(crate) fn space(self) -> Option<&'static Space> {
        match self.family() {
            Family::Avr | Family::Esp8266 | Family::Added => None,
            Family::Esp32 => {
                let id = self.value(Setting::AppSpace).unwrap_or(match self.id {
                    "esp32cam" => "huge_app",
                    "xiao-s3" => "default_8MB",
                    "nano-esp32" => "app3M_fat9M_fact512k_16MB",
                    _ => "default",
                });
                SPACES.iter().find(|space| space.id == id)
            }
        }
    }

    /// Room for the program in bytes.
    pub fn flash_limit(self) -> u64 {
        self.space().map_or(self.flash, |space| space.app)
    }

    /// What Arduino CLI calls this board with these settings.
    pub(crate) fn fqbn(self) -> String {
        self.written(self.arduino)
    }

    fn written(self, name: &str) -> String {
        let mut text = name.to_owned();
        for (setting, choice) in self.changed() {
            // Some boards already have an option in their Arduino name.
            text += if text.contains('=') { "," } else { ":" };
            text = text + setting.menu() + "=" + choice.id;
        }
        text
    }
}

/// The ID and what differs from the standard settings, such as `esp32s3:PSRAM=opi,FlashSize=16M`. Project
/// files, preferences and builds have it like this.
impl fmt::Display for Board {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.written(self.id))
    }
}

impl std::str::FromStr for Board {
    type Err = &'static str;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let known = || {
            let (id, settings) = text.split_once(':').map_or((text, None), |(id, s)| (id, Some(s)));
            find(id)?.with_all(settings)
        };
        let board = if added::is_id(text) { added::parse(text) } else { known() };
        board.ok_or("SiFlux does not know this board or one of its settings.")
    }
}

impl Serialize for Board {
    fn serialize<S: serde::Serializer>(&self, output: S) -> Result<S::Ok, S::Error> {
        output.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for Board {
    fn deserialize<D: serde::Deserializer<'de>>(input: D) -> Result<Self, D::Error> {
        String::deserialize(input)?.parse().map_err(serde::de::Error::custom)
    }
}

#[cfg(test)]
mod tests;
