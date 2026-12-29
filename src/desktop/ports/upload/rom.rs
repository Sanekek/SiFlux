//! A few requests to the ROM of an ESP chip, before esptool takes over.
//!
//! esptool 3.0 only warns about a chip that it does not know, so SiFlux checks for an ESP8266 itself.
//!
//! On an ESP32 chip, a reset over built-in USB leaves the watchdogs of the last sketch running. One of them could restart
//! the chip in the middle of a write. esptool stops them when it sees built-in USB, but here it only
//! sees a relay.
use crate::{
    Result,
    boards::{Board, Carrier, Header, Pins},
};
use std::{
    io::{ErrorKind, Read, Write},
    thread,
    time::{Duration, Instant},
};

const SYNC: u8 = 0x08;
const WRITE_REGISTER: u8 = 0x09;
const READ_REGISTER: u8 = 0x0a;
const SECURITY_INFO: u8 = 0x14;

const END: u8 = 0xc0;
const ESCAPE: u8 = 0xdb;

/// Longer than any answer to these requests.
const INPUT_LIMIT: usize = 4096;
const SYNC_ATTEMPTS: usize = 20;
const SYNC_WAIT: Duration = Duration::from_millis(100);
const REPLY_WAIT: Duration = Duration::from_secs(1);

const BUTTONS: &str = "Hold BOOT, press RESET and release BOOT";

/// How someone switches an ESP32 board to upload mode.
pub(super) fn by_hand(board: Board) -> &'static str {
    match board.pins {
        // It has no button for GPIO0. Arduino describes this for its repair.
        Pins::Esp32(_, Header::NanoEsp32) => "Connect B1 to GND, press RST and disconnect B1 again",
        _ => BUTTONS,
    }
}

const RTC_KEY: u32 = 0x50d8_3aa1;

/// Register addresses from Espressif's soc headers in the pinned ESP32 core.
struct Watchdogs {
    lock: u32,
    config: u32,
    super_lock: u32,
    super_key: u32,
    super_config: u32,
    /// Makes the super watchdog reset itself.
    super_feed: u32,
}

const fn watchdogs(chip: u16) -> Option<Watchdogs> {
    match chip {
        5 => Some(Watchdogs {
            lock: 0x6000_80a8,
            config: 0x6000_8090,
            super_lock: 0x6000_80b0,
            super_key: 0x8f1d_312a,
            super_config: 0x6000_80ac,
            super_feed: 1 << 31,
        }),
        9 => Some(Watchdogs {
            lock: 0x6000_80b0,
            config: 0x6000_8098,
            super_lock: 0x6000_80b8,
            super_key: 0x8f1d_312a,
            super_config: 0x6000_80b4,
            super_feed: 1 << 31,
        }),
        13 => Some(Watchdogs {
            lock: 0x600b_1c18,
            config: 0x600b_1c00,
            super_lock: 0x600b_1c20,
            super_key: RTC_KEY,
            super_config: 0x600b_1c1c,
            super_feed: 1 << 18,
        }),
        _ => None,
    }
}

fn label(chip: u32) -> &'static str {
    match chip {
        5 => "ESP32-C3",
        9 => "ESP32-S3",
        13 => "ESP32-C6",
        16 => "ESP32-H2",
        _ => "other ESP32 chip",
    }
}

/// Every ESP chip has a value here that tells its type.
const CHIP_TYPE: u32 = 0x4000_1000;

/// Make sure that the ROM of an ESP8266 listens.
pub(super) fn check_esp8266(
    mut port: impl Read + Write,
    carrier: Carrier,
    authorize: impl Fn() -> Result<()>,
) -> Result<()> {
    let no_answer = match carrier {
        Carrier::NodeMcu => {
            "The ESP8266 did not answer. Hold FLASH, upload again and release it when the upload says Flashing."
        }
        Carrier::D1Mini => {
            "The ESP8266 did not answer. Connect D3 to GND, press RESET and upload again. Then remove the wire."
        }
        Carrier::Bare => "The ESP8266 did not answer. Connect GPIO0 to GND, restart the module and upload again.",
    };
    let mut rom = Rom { port: &mut port, input: Vec::new(), authorize, status: 2, no_answer: no_answer.into() };
    rom.sync()?;
    let found = match rom.read(CHIP_TYPE)? {
        0xfff0_c101 => return Ok(()),
        0x00f0_1d83 => "an ESP32",
        0x0000_07c6 => "an ESP32-S2",
        _ => "another chip",
    };
    Err(format!("The board has {found}, not an ESP8266. Choose a board with that chip.").into())
}

/// Make sure that the ROM of the right ESP32 chip listens, then stop its watchdogs.
pub(super) fn prepare(
    mut port: impl Read + Write,
    chip: u16,
    by_hand: &str,
    authorize: impl Fn() -> Result<()>,
) -> Result<()> {
    let registers = watchdogs(chip).ok_or("Unsupported ESP32 chip ID")?;
    let no_answer = format!("The chip did not answer in upload mode. {by_hand}. Then upload again.");
    let mut rom = Rom { port: &mut port, input: Vec::new(), authorize, status: 4, no_answer };
    rom.sync()?;
    // Every chip with this kind of USB answers.
    let info = rom.request(SECURITY_INFO, &[])?.data;
    let found = info.get(12..16).ok_or("The chip did not tell its type")?;
    let found = u32::from_le_bytes(found.try_into()?);
    if found != u32::from(chip) {
        return Err(format!(
            "The board has an {}, not an {}. Choose a board with that chip.",
            label(found),
            label(chip.into())
        )
        .into());
    }
    let secure_download = info[0] & 4 != 0;
    if secure_download {
        return Ok(());
    }
    rom.write(registers.lock, RTC_KEY)?;
    rom.write(registers.config, 0)?;
    rom.write(registers.lock, 0)?;
    rom.write(registers.super_lock, registers.super_key)?;
    let config = rom.read(registers.super_config)?;
    rom.write(registers.super_config, config | registers.super_feed)?;
    rom.write(registers.super_lock, 0)
}

struct Rom<'a, P, F> {
    port: &'a mut P,
    input: Vec<u8>,
    authorize: F,
    /// How many bytes at the end of an answer are its status.
    status: usize,
    no_answer: String,
}

struct Reply {
    value: u32,
    /// Ends with the status.
    data: Vec<u8>,
}

impl<P: Read + Write, F: Fn() -> Result<()>> Rom<'_, P, F> {
    fn sync(&mut self) -> Result<()> {
        let mut data = vec![0x07, 0x07, 0x12, 0x20];
        data.resize(36, 0x55);
        for _ in 0..SYNC_ATTEMPTS {
            self.send(SYNC, &data)?;
            if self.reply(SYNC, SYNC_WAIT)?.is_some() {
                // The ROM answers eight times.
                while self.reply(SYNC, SYNC_WAIT / 2)?.is_some() {}
                return Ok(());
            }
        }
        Err(self.no_answer.clone().into())
    }

    fn read(&mut self, address: u32) -> Result<u32> {
        Ok(self.request(READ_REGISTER, &address.to_le_bytes())?.value)
    }

    fn write(&mut self, address: u32, value: u32) -> Result<()> {
        let data: Vec<u8> = [address, value, u32::MAX, 0].iter().flat_map(|word| word.to_le_bytes()).collect();
        self.request(WRITE_REGISTER, &data)?;
        Ok(())
    }

    fn request(&mut self, operation: u8, data: &[u8]) -> Result<Reply> {
        self.send(operation, data)?;
        let reply = self.reply(operation, REPLY_WAIT)?.ok_or("The chip stopped answering before the upload")?;
        // The first byte of the status is zero after a success.
        let status = reply.data.len().checked_sub(self.status).map(|at| reply.data[at]);
        if status != Some(0) {
            return Err(format!("The chip refused request {operation:#04x} before the upload").into());
        }
        Ok(reply)
    }

    fn send(&mut self, operation: u8, data: &[u8]) -> Result<()> {
        (self.authorize)()?;
        let length = u16::try_from(data.len())?.to_le_bytes();
        let mut packet = vec![0, operation, length[0], length[1], 0, 0, 0, 0];
        packet.extend_from_slice(data);
        let frame = pack(&packet);
        let deadline = Instant::now() + REPLY_WAIT;
        let mut rest = &frame[..];
        while !rest.is_empty() {
            match self.port.write(rest) {
                Ok(0) => return Err("The board disconnected".into()),
                Ok(sent) => rest = &rest[sent..],
                Err(e) if e.kind() == ErrorKind::WouldBlock && Instant::now() < deadline => {
                    thread::sleep(Duration::from_millis(1));
                }
                // Linux keeps only a few unread frames.
                Err(e) if e.kind() == ErrorKind::WouldBlock => return Err(self.no_answer.clone().into()),
                Err(e) => return Err(e.into()),
            }
        }
        Ok(())
    }

    /// The next answer to this kind of request. Anything else on the line is skipped.
    fn reply(&mut self, operation: u8, wait: Duration) -> Result<Option<Reply>> {
        let deadline = Instant::now() + wait;
        let mut buffer = [0; 512];
        loop {
            while let Some(frame) = unpack(&mut self.input) {
                if let [1, kind, _, _, a, b, c, d, data @ ..] = &frame[..]
                    && *kind == operation
                {
                    let value = u32::from_le_bytes([*a, *b, *c, *d]);
                    return Ok(Some(Reply { value, data: data.to_vec() }));
                }
            }
            match self.port.read(&mut buffer) {
                Ok(0) => return Err("The board disconnected".into()),
                Ok(count) if self.input.len() + count > INPUT_LIMIT => {
                    return Err("The board sends other data instead of answers".into());
                }
                Ok(count) => self.input.extend_from_slice(&buffer[..count]),
                Err(e) if e.kind() == ErrorKind::WouldBlock => {
                    if Instant::now() >= deadline {
                        return Ok(None);
                    }
                    thread::sleep(Duration::from_millis(1));
                }
                Err(e) => return Err(e.into()),
            }
        }
    }
}

/// Puts a packet into a frame.
pub(super) fn pack(packet: &[u8]) -> Vec<u8> {
    let mut frame = vec![END];
    for byte in packet {
        match *byte {
            END => frame.extend([ESCAPE, 0xdc]),
            ESCAPE => frame.extend([ESCAPE, 0xdd]),
            byte => frame.push(byte),
        }
    }
    frame.push(END);
    frame
}

/// Takes the packet of the next complete frame out of the input.
fn unpack(input: &mut Vec<u8>) -> Option<Vec<u8>> {
    loop {
        let Some(start) = input.iter().position(|byte| *byte == END) else {
            input.clear();
            return None;
        };
        input.drain(..start);
        let end = 1 + input[1..].iter().position(|byte| *byte == END)?;
        if end == 1 {
            // The end of a frame that began before, then the start of the next one.
            input.remove(0);
            continue;
        }
        let mut packet = Vec::with_capacity(end);
        let mut bytes = input[1..end].iter();
        while let Some(byte) = bytes.next() {
            packet.push(match byte {
                &ESCAPE if bytes.next() == Some(&0xdc) => END,
                byte => *byte,
            });
        }
        input.drain(..=end);
        return Some(packet);
    }
}

#[cfg(all(test, target_os = "linux"))]
pub(super) mod tests;
