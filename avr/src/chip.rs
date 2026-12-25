//! What differs between the supported chips: memory sizes, pins and interrupt numbers. Register
//! addresses follow the datasheets, where a peripheral with the same number has the same address.

use std::fmt;

/// A supported microcontroller.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Chip {
    Atmega168,
    Atmega328p,
    Atmega1280,
    Atmega2560,
    Atmega32u4,
}

impl Chip {
    pub const ALL: [Self; 5] =
        [Self::Atmega168, Self::Atmega328p, Self::Atmega1280, Self::Atmega2560, Self::Atmega32u4];

    /// The name avr-gcc uses for `-mmcu`.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Atmega168 => "atmega168",
            Self::Atmega328p => "atmega328p",
            Self::Atmega1280 => "atmega1280",
            Self::Atmega2560 => "atmega2560",
            Self::Atmega32u4 => "atmega32u4",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|chip| chip.name() == name)
    }

    /// The pins on which the SPI controller sends: data, then clock.
    pub const fn spi_outputs(self) -> [Pin; 2] {
        self.spec().spi_outputs
    }

    pub(crate) const fn spec(self) -> &'static Spec {
        match self {
            Self::Atmega168 => &MEGA168,
            Self::Atmega328p => &MEGA328,
            Self::Atmega1280 => &MEGA1280,
            Self::Atmega2560 => &MEGA2560,
            Self::Atmega32u4 => &MEGA32U4,
        }
    }
}

/// A pin as the datasheet names it: port letter and bit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pin {
    pub port: char,
    pub bit: u8,
}

impl Pin {
    pub const fn new(port: char, bit: u8) -> Self {
        assert!(matches!(port, 'A'..='H' | 'J'..='L') && bit < 8);
        Self { port, bit }
    }

    /// Every pin in `names`, such as `B5C0`.
    pub fn list(names: &str) -> impl Iterator<Item = Self> {
        names.as_bytes().as_chunks().0.iter().map(|&[port, bit]| Self::new(port.into(), bit - b'0'))
    }

    pub(crate) const fn mask(self) -> u8 {
        1 << self.bit
    }

    pub(crate) const fn index(self) -> usize {
        port_index(self.port)
    }
}

impl fmt::Display for Pin {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}{}", self.port, self.bit)
    }
}

pub(crate) const PORTS: usize = 11;
const LETTERS: [char; PORTS] = ['A', 'B', 'C', 'D', 'E', 'F', 'G', 'H', 'J', 'K', 'L'];

/// There is no port I.
pub(crate) const fn port_index(letter: char) -> usize {
    (letter as usize) - ('A' as usize) - (letter > 'I') as usize
}

pub(crate) const fn port_letter(index: usize) -> char {
    LETTERS[index]
}

/// Address of PINx. DDRx and PORTx follow it.
pub(crate) const fn port_address(index: usize) -> u16 {
    if index < 7 { 0x20 + 3 * index as u16 } else { 0x100 + 3 * (index as u16 - 7) }
}

pub(crate) struct Spec {
    pub flash: usize,
    pub ram_start: u16,
    pub ram_end: u16,
    pub eeprom: usize,
    /// The program counter needs three bytes on the stack.
    pub long_pc: bool,
    /// Flash beyond 64 KiB is read with ELPM and RAMPZ.
    pub extended_flash: bool,
    pub ports: &'static [char],
    pub timers: &'static [TimerSpec],
    /// Pins with outputs of two timers.
    pub shared: &'static [Pin],
    pub uarts: &'static [UartSpec],
    /// External interrupt pins, by INT number. The vector is the number plus one.
    pub external: &'static [Option<Pin>],
    /// Pin-change groups: first vector, then the pin of each PCMSK bit.
    pub change_vector: u8,
    pub change: &'static [[Option<Pin>; 8]],
    pub watchdog: u8,
    pub spi: u8,
    pub adc: u8,
    pub eeprom_ready: u8,
    pub twi: u8,
    pub slave_select: Pin,
    /// MISO, where the SPI controller listens.
    pub spi_input: Pin,
    /// MOSI and SCK, where it sends.
    pub spi_outputs: [Pin; 2],
}

pub(crate) struct TimerSpec {
    pub index: usize,
    /// Interrupt vector per flag: overflow, compare A, B, C, unused, capture.
    pub vectors: [u8; 6],
    pub outputs: &'static [Option<Pin>],
    pub clock: Option<Pin>,
    pub capture: Option<Pin>,
}

pub(crate) struct UartSpec {
    pub index: usize,
    /// First of the three vectors: receive complete, data register empty, transmit complete.
    pub vector: u8,
    pub tx: Pin,
}

const fn pin(port: char, bit: u8) -> Option<Pin> {
    Some(Pin::new(port, bit))
}

const fn whole(port: char) -> [Option<Pin>; 8] {
    [
        pin(port, 0),
        pin(port, 1),
        pin(port, 2),
        pin(port, 3),
        pin(port, 4),
        pin(port, 5),
        pin(port, 6),
        pin(port, 7),
    ]
}

const SMALL_TIMERS: &[TimerSpec] = &[
    TimerSpec {
        index: 0,
        vectors: [16, 14, 15, 0, 0, 0],
        outputs: &[pin('D', 6), pin('D', 5)],
        clock: pin('D', 4),
        capture: None,
    },
    TimerSpec {
        index: 1,
        vectors: [13, 11, 12, 0, 0, 10],
        outputs: &[pin('B', 1), pin('B', 2)],
        clock: pin('D', 5),
        capture: pin('B', 0),
    },
    TimerSpec {
        index: 2,
        vectors: [9, 7, 8, 0, 0, 0],
        outputs: &[pin('B', 3), pin('D', 3)],
        clock: None,
        capture: None,
    },
];

const MEGA328: Spec = Spec {
    flash: 0x8000,
    ram_start: 0x100,
    ram_end: 0x8ff,
    eeprom: 1024,
    long_pc: false,
    extended_flash: false,
    ports: &['B', 'C', 'D'],
    timers: SMALL_TIMERS,
    shared: &[],
    uarts: &[UartSpec { index: 0, vector: 18, tx: Pin::new('D', 1) }],
    external: &[pin('D', 2), pin('D', 3)],
    change_vector: 3,
    change: &[whole('B'), whole('C'), whole('D')],
    watchdog: 6,
    spi: 17,
    adc: 21,
    eeprom_ready: 22,
    twi: 24,
    slave_select: Pin::new('B', 2),
    spi_input: Pin::new('B', 4),
    spi_outputs: [Pin::new('B', 3), Pin::new('B', 5)],
};

const MEGA168: Spec = Spec { flash: 0x4000, ram_end: 0x4ff, eeprom: 512, ..MEGA328 };

const BIG_TIMERS: &[TimerSpec] = &[
    TimerSpec {
        index: 0,
        vectors: [23, 21, 22, 0, 0, 0],
        outputs: &[pin('B', 7), pin('G', 5)],
        clock: pin('D', 7),
        capture: None,
    },
    TimerSpec {
        index: 1,
        vectors: [20, 17, 18, 19, 0, 16],
        outputs: &[pin('B', 5), pin('B', 6), pin('B', 7)],
        clock: pin('D', 6),
        capture: pin('D', 4),
    },
    TimerSpec {
        index: 2,
        vectors: [15, 13, 14, 0, 0, 0],
        outputs: &[pin('B', 4), pin('H', 6)],
        clock: None,
        capture: None,
    },
    TimerSpec {
        index: 3,
        vectors: [35, 32, 33, 34, 0, 31],
        outputs: &[pin('E', 3), pin('E', 4), pin('E', 5)],
        clock: pin('E', 6),
        capture: pin('E', 7),
    },
    TimerSpec {
        index: 4,
        vectors: [45, 42, 43, 44, 0, 41],
        outputs: &[pin('H', 3), pin('H', 4), pin('H', 5)],
        clock: pin('H', 7),
        capture: pin('L', 0),
    },
    TimerSpec {
        index: 5,
        vectors: [50, 47, 48, 49, 0, 46],
        outputs: &[pin('L', 3), pin('L', 4), pin('L', 5)],
        clock: pin('L', 2),
        capture: pin('L', 1),
    },
];

const MEGA2560: Spec = Spec {
    flash: 0x40000,
    ram_start: 0x200,
    ram_end: 0x21ff,
    eeprom: 4096,
    long_pc: true,
    extended_flash: true,
    ports: &LETTERS,
    timers: BIG_TIMERS,
    shared: &[Pin::new('B', 7)],
    uarts: &[
        UartSpec { index: 0, vector: 25, tx: Pin::new('E', 1) },
        UartSpec { index: 1, vector: 36, tx: Pin::new('D', 3) },
        UartSpec { index: 2, vector: 51, tx: Pin::new('H', 1) },
        UartSpec { index: 3, vector: 54, tx: Pin::new('J', 1) },
    ],
    external: &[
        pin('D', 0),
        pin('D', 1),
        pin('D', 2),
        pin('D', 3),
        pin('E', 4),
        pin('E', 5),
        pin('E', 6),
        pin('E', 7),
    ],
    change_vector: 9,
    change: &[
        whole('B'),
        [pin('E', 0), pin('J', 0), pin('J', 1), pin('J', 2), pin('J', 3), pin('J', 4), pin('J', 5), pin('J', 6)],
        whole('K'),
    ],
    watchdog: 12,
    spi: 24,
    adc: 29,
    eeprom_ready: 30,
    twi: 39,
    slave_select: Pin::new('B', 0),
    spi_input: Pin::new('B', 3),
    spi_outputs: [Pin::new('B', 2), Pin::new('B', 1)],
};

const MEGA1280: Spec = Spec { flash: 0x20000, long_pc: false, ..MEGA2560 };

const MEGA32U4: Spec = Spec {
    flash: 0x8000,
    ram_start: 0x100,
    ram_end: 0xaff,
    eeprom: 1024,
    long_pc: false,
    extended_flash: false,
    ports: &['B', 'C', 'D', 'E', 'F'],
    timers: &[
        TimerSpec {
            index: 0,
            vectors: [23, 21, 22, 0, 0, 0],
            outputs: &[pin('B', 7), pin('D', 0)],
            clock: pin('D', 7),
            capture: None,
        },
        TimerSpec {
            index: 1,
            vectors: [20, 17, 18, 19, 0, 16],
            outputs: &[pin('B', 5), pin('B', 6), pin('B', 7)],
            clock: pin('D', 6),
            capture: pin('D', 4),
        },
        TimerSpec {
            index: 3,
            vectors: [35, 32, 33, 34, 0, 31],
            outputs: &[pin('C', 6)],
            clock: None,
            capture: pin('C', 7),
        },
        TimerSpec {
            index: 4,
            vectors: [41, 38, 39, 40, 0, 0],
            outputs: &[pin('C', 7), pin('B', 6), pin('D', 7), pin('C', 6), pin('B', 5), pin('D', 6)],
            clock: None,
            capture: None,
        },
    ],
    shared: &[Pin::new('B', 5), Pin::new('B', 6), Pin::new('B', 7), Pin::new('C', 6)],
    uarts: &[UartSpec { index: 1, vector: 25, tx: Pin::new('D', 3) }],
    external: &[pin('D', 0), pin('D', 1), pin('D', 2), pin('D', 3), None, None, pin('E', 6)],
    change_vector: 9,
    change: &[whole('B')],
    watchdog: 12,
    spi: 24,
    adc: 29,
    eeprom_ready: 30,
    twi: 36,
    slave_select: Pin::new('B', 0),
    spi_input: Pin::new('B', 3),
    spi_outputs: [Pin::new('B', 2), Pin::new('B', 1)],
};
