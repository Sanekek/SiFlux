use super::*;
use crate::desktop::ports::upload::{
    rom::{
        pack,
        tests::{frame, requests},
    },
    serial::tests::speed,
    tests::Fake,
};
use std::{
    fs::File, io::Write as _, os::unix::fs::PermissionsExt, process::Command, sync::mpsc::Receiver, time::Duration,
};

#[derive(Clone, Copy, Debug)]
pub enum Fault {
    /// Another chip type.
    Chip(u32),
    Silence,
    /// One wrong byte after a write.
    Flash,
    /// Something holds GPIO0 low.
    Held,
}

fn md5(bytes: &[u8]) -> Vec<u8> {
    let mut tool = Command::new("md5sum")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    tool.stdin.take().unwrap().write_all(bytes).unwrap();
    let output = tool.wait_with_output().unwrap().stdout;
    let text = std::str::from_utf8(&output[..32]).unwrap();
    (0..32).step_by(2).map(|at| u8::from_str_radix(&text[at..at + 2], 16).unwrap()).collect()
}

/// Answers like the ROM of an ESP8266, and like the program that esptool loads into its memory. When the
/// port closes, returns its flash and how often the lines restarted it.
pub fn chip(port: File, lines: &Receiver<(libc::c_int, bool)>, fault: Option<Fault>) -> (Vec<u8>, usize) {
    let boot = |mode| format!("\r\n ets Jan  8 2013,rst cause:2, boot mode:({mode},6)\r\n\r\n").into_bytes();
    let mut resets = 0;
    let mut held = false;
    let restart = |port: &File| {
        let mut said = Vec::new();
        for (_, asserted) in lines.try_iter().filter(|(line, _)| *line == libc::TIOCM_RTS) {
            if std::mem::replace(&mut held, asserted) && !asserted {
                resets += 1;
                let mode = if matches!(fault, Some(Fault::Held)) { 1 } else { 3 };
                // Only one speed shows the text.
                said = if speed(port).1 == 74_880 { boot(mode) } else { vec![0xfe, 0x80, 0x1c] };
            }
        }
        said
    };
    let mut flash = vec![0xff; 4 << 20];
    let (mut stub, mut memory) = (false, 0);
    // The offset, the length, the number of blocks and the compressed bytes so far.
    let mut write = (0, 0, 0, Vec::new());
    requests(port, restart, |operation, sum, data| {
        let word = |at: usize| u32::from_le_bytes(data[4 * at..4 * at + 4].try_into().unwrap());
        let block = || {
            let bytes = &data[16..];
            assert_eq!(word(0) as usize, bytes.len());
            assert_eq!(sum, bytes.iter().fold(0xef, |sum, byte| sum ^ u32::from(*byte)));
            bytes
        };
        // An ESP32 ends its answers with four bytes.
        let status = if matches!(fault, Some(Fault::Chip(_))) { 4 } else { 2 };
        let done = || frame(operation, 0, &vec![0; status]);
        match operation {
            _ if matches!(fault, Some(Fault::Silence)) => Vec::new(),
            0x08 if !stub => done().repeat(8),
            0x0a => {
                let value = match (word(0), fault) {
                    (0x4000_1000, Some(Fault::Chip(id))) => id,
                    (0x4000_1000, _) => 0xfff0_c101,
                    // The divider for 115200 baud from a crystal with 26 MHz.
                    (0x6000_0014, _) => 451,
                    _ => 0,
                };
                frame(operation, value, &vec![0; status])
            }
            0x05 if !stub => {
                memory += word(0) as usize;
                done()
            }
            0x07 if !stub => {
                memory -= block().len();
                done()
            }
            0x06 if !stub => {
                assert_eq!((memory, word(0)), (0, 0), "the whole program arrived, and it starts");
                stub = true;
                // The way back can take a while.
                std::thread::sleep(Duration::from_millis(100));
                [done(), pack(b"OHAI")].concat()
            }
            0x10 if stub => {
                write = (word(3) as usize, word(0) as usize, word(1), Vec::new());
                done()
            }
            0x11 if stub => {
                write.3.extend_from_slice(block());
                if word(1) + 1 == write.2 {
                    let mut bytes = Vec::new();
                    flate2::write::ZlibDecoder::new(&mut bytes).write_all(&write.3).unwrap();
                    assert_eq!(bytes.len(), write.1);
                    flash[write.0..write.0 + write.1].copy_from_slice(&bytes);
                    if matches!(fault, Some(Fault::Flash)) {
                        flash[write.0 + write.1 / 2] ^= 1;
                    }
                }
                done()
            }
            0x13 if stub => {
                let start = word(0) as usize;
                let sum = md5(&flash[start..start + word(1) as usize]);
                frame(operation, 0, &[&sum[..], &[0, 0]].concat())
            }
            // The end of a write, without one before it.
            0x02 if stub => {
                assert_eq!((word(0), word(1)), (0, 0));
                done()
            }
            0x12 if stub => {
                assert_eq!(word(0), 1, "stays in upload mode");
                done()
            }
            // Back to the ROM.
            0x04 if stub => {
                stub = word(0) != 0;
                [done(), boot(1)].concat()
            }
            other => panic!("unexpected request {other:#x}"),
        }
    });
    (flash, resets)
}

#[test]
fn missing_tools_or_another_python_stop_the_upload() -> Result<()> {
    let sys = Fake::new()?;
    let root = &sys.0;
    std::fs::set_permissions(root, PermissionsExt::from_mode(0o700))?;
    let work = Stage::create(root)?;
    let control = process::Control::default();
    let deadline = Instant::now() + Duration::from_secs(20);
    let error = stage(&control, root, &work, deadline).unwrap_err().to_string();
    assert!(error.contains("esptool.py is missing or not the original"), "{error}");
    let path = root.join(TOOLS).join("esptool/esptool.py");
    std::fs::create_dir_all(path.parent().unwrap())?;
    std::fs::write(&path, "print('esptool.py v3.0')")?;
    drop(work);
    let work = Stage::create(root)?;
    assert!(stage(&control, root, &work, deadline).is_err());
    for (at, (script, good)) in [
        ("#!/bin/sh\ntest $1 = version && echo esptool.py v3.0", true),
        ("#!/bin/sh\necho esptool.py v3.0; exit 1", false),
        ("#!/bin/sh\necho esptool.py v5.0", false),
        ("#!/usr/bin/env -S no-such-python", false),
    ]
    .into_iter()
    .enumerate()
    {
        let folder = root.join(at.to_string());
        std::fs::create_dir(&folder)?;
        std::fs::write(folder.join("esptool"), script)?;
        std::fs::set_permissions(folder.join("esptool"), PermissionsExt::from_mode(0o500))?;
        let result = check(&control, root, &folder, deadline).map_err(|e| e.to_string());
        assert_eq!(result.is_ok(), good, "{script}");
        assert!(good || result.unwrap_err().contains("reinstall python3"));
    }
    control.cancelled.store(true, std::sync::atomic::Ordering::Relaxed);
    assert!(check(&control, root, &root.join("0"), deadline).unwrap_err().to_string().contains("cancelled"));
    Ok(())
}
