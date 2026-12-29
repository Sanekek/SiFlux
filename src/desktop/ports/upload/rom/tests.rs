use super::*;
use crate::desktop::ports::upload::serial::{isolated_test_parent, pseudo};
use std::{collections::BTreeMap, fs::File};

/// An answer to a request, in its frame.
pub fn frame(operation: u8, value: u32, data: &[u8]) -> Vec<u8> {
    let length = (data.len() as u16).to_le_bytes();
    let mut packet = vec![1, operation, length[0], length[1]];
    packet.extend(value.to_le_bytes());
    packet.extend(data);
    pack(&packet)
}

/// Passes the kind, the checksum and the data of each request on and sends the answers, until the other
/// side closes its port. `more` can send something without a request.
pub fn requests(
    mut port: File,
    mut more: impl FnMut(&File) -> Vec<u8>,
    mut answer: impl FnMut(u8, u32, &[u8]) -> Vec<u8>,
) {
    let mut input = Vec::new();
    let mut buffer = [0; 4096];
    loop {
        let _ = port.write_all(&more(&port));
        match port.read(&mut buffer) {
            Ok(count) => input.extend_from_slice(&buffer[..count]),
            Err(e) if e.kind() == ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(1));
                continue;
            }
            Err(_) => return,
        }
        while let Some(packet) = unpack(&mut input) {
            let (head, data) = packet.split_at(8);
            assert_eq!(usize::from(u16::from_le_bytes([head[2], head[3]])), data.len());
            let sum = u32::from_le_bytes(head[4..].try_into().unwrap());
            if port.write_all(&answer(head[1], sum, data)).is_err() {
                return;
            }
        }
    }
}

/// Answers like the ROM of an ESP32 chip and returns the registers that were written, in order.
pub fn chip(mut port: File, id: Option<u32>, flags: u8, noise: &'static [u8]) -> Vec<(u32, u32)> {
    port.write_all(noise).unwrap();
    // A value with both special bytes, so that they have to survive the way back.
    let mut registers = BTreeMap::from([(0x6000_80b4, 0x00c0_db01)]);
    let mut written = Vec::new();
    let nothing = |_: &File| Vec::new();
    requests(port, nothing, |operation, _, data| {
        let word = |at: usize| u32::from_le_bytes(data[4 * at..4 * at + 4].try_into().unwrap());
        match operation {
            SYNC => frame(SYNC, 0x2012_0707, &[0; 4]).repeat(8),
            SECURITY_INFO => match id {
                Some(id) => {
                    let mut data = vec![flags, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
                    data.extend(id.to_le_bytes());
                    data.extend([0; 8]);
                    frame(SECURITY_INFO, 0, &data)
                }
                None => frame(SECURITY_INFO, 0, &[1, 5, 0, 0]),
            },
            READ_REGISTER => frame(READ_REGISTER, registers.get(&word(0)).copied().unwrap_or(0), &[0; 4]),
            WRITE_REGISTER => {
                assert_eq!((word(2), word(3)), (u32::MAX, 0));
                registers.insert(word(0), word(1));
                written.push((word(0), word(1)));
                frame(WRITE_REGISTER, 0, &[0; 4])
            }
            other => panic!("unexpected request {other:#x}"),
        }
    });
    written
}

fn run(expected: u16, id: Option<u32>, flags: u8, noise: &'static [u8]) -> (Result<()>, Vec<(u32, u32)>) {
    let (board, physical, _) = pseudo().unwrap();
    let worker = thread::spawn(move || chip(board, id, flags, noise));
    let result = prepare(&physical, expected, BUTTONS, || Ok(()));
    drop(physical);
    (result, worker.join().unwrap())
}

#[test]
fn watchdogs_stop_only_on_the_right_chip() -> Result<()> {
    if isolated_test_parent()? {
        return Ok(());
    }
    // Boot messages and half a frame come before the first answer.
    let (result, written) = run(9, Some(9), 0, b"ESP-ROM:esp32s3\r\nwaiting for download\r\n\xc0\x01\x08");
    result?;
    assert_eq!(
        written,
        [
            (0x6000_80b0, 0x50d8_3aa1),
            (0x6000_8098, 0),
            (0x6000_80b0, 0),
            (0x6000_80b8, 0x8f1d_312a),
            (0x6000_80b4, 0x80c0_db01),
            (0x6000_80b8, 0),
        ]
    );
    for (id, lock, feed) in [(5, 0x6000_80a8, (0x6000_80ac, 1 << 31)), (13, 0x600b_1c18, (0x600b_1c1c, 1 << 18))] {
        let (result, written) = run(id, Some(id.into()), 0, b"");
        result?;
        assert_eq!(written[0], (lock, 0x50d8_3aa1));
        assert_eq!(written[4], feed);
        assert_eq!(written.len(), 6);
    }
    let (result, written) = run(9, Some(5), 0, b"");
    let error = result.unwrap_err().to_string();
    assert!(error.contains("has an ESP32-C3, not an ESP32-S3"), "{error}");
    assert!(written.is_empty());
    let (result, written) = run(9, None, 0, b"");
    assert!(result.unwrap_err().to_string().contains("refused request 0x14"));
    assert!(written.is_empty());
    // A chip that locks its registers.
    let (result, written) = run(9, Some(9), 4, b"");
    result?;
    assert!(written.is_empty());
    Ok(())
}

#[test]
fn a_silent_chattering_or_missing_chip_stops_before_esptool() -> Result<()> {
    if isolated_test_parent()? {
        return Ok(());
    }
    let (board, physical, _) = pseudo()?;
    let error = prepare(&physical, 9, BUTTONS, || Ok(())).unwrap_err().to_string();
    assert!(error.contains("Hold BOOT"), "{error}");
    assert!(
        prepare(&physical, 9, BUTTONS, || Err("cancelled".into())).unwrap_err().to_string().contains("cancelled")
    );
    assert!(prepare(&physical, 0, BUTTONS, || Ok(())).is_err());
    drop(board);
    assert!(prepare(&physical, 9, BUTTONS, || Ok(())).is_err());

    // A sketch that never reads its port.
    let (_board, physical, _) = pseudo()?;
    while (&physical).write(&[b'x'; 256]).is_ok() {}
    let error = prepare(&physical, 9, BUTTONS, || Ok(())).unwrap_err().to_string();
    assert!(error.contains("Hold BOOT"), "{error}");

    let (mut board, physical, _) = pseudo()?;
    let chatter = thread::spawn(move || {
        // An unfinished frame without an end.
        let mut data = vec![b'x'; 1024];
        data[0] = END;
        for _ in 0..1000 {
            match board.write(&data) {
                Ok(_) => data[0] = b'x',
                Err(e) if e.kind() == ErrorKind::WouldBlock => thread::sleep(Duration::from_millis(1)),
                Err(_) => break,
            }
        }
    });
    let error = prepare(&physical, 9, BUTTONS, || Ok(())).unwrap_err().to_string();
    assert!(error.contains("other data"), "{error}");
    drop(physical);
    chatter.join().unwrap();
    Ok(())
}
