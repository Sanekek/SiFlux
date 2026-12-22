//! UART and input exchange with the interactive worker through its shared file.
use crate::{desktop::UartInput, process};
use std::{fs, os::unix::fs::FileExt};

// Follows the ADC block in tools/interactive.c. Ready stays zero while a run cannot receive.
const RX_READY: u64 = 4116 + 1200;

pub(super) fn poll_input(file: &fs::File, control: &process::Control) -> std::io::Result<()> {
    let mut header = [0; 2];
    file.read_exact_at(&mut header, RX_READY)?;
    let mut slot = control.uart_input.lock().map_err(|_| std::io::Error::other("UART input unavailable"))?;
    match header {
        [1, 0] => {
            if let UartInput::Queued(bytes) = &*slot {
                // Publish length last. Wait for the worker to clear it before reuse.
                file.write_all_at(bytes, RX_READY + 2)?;
                file.write_all_at(&[bytes.len() as u8], RX_READY + 1)?;
                *slot = UartInput::Pending;
            } else {
                *slot = UartInput::Ready;
            }
        }
        [0, 0] if !matches!(*slot, UartInput::Queued(_)) => *slot = UartInput::Closed,
        [0 | 1, _] => (),
        _ => return Err(std::io::Error::other("invalid UART receiver status")),
    }
    Ok(())
}

pub(super) fn poll_uart(file: &fs::File, control: &process::Control) -> std::io::Result<()> {
    let count = || {
        let mut bytes = [0; 8];
        file.read_exact_at(&mut bytes, 10)?;
        Ok::<_, std::io::Error>(u64::from_le_bytes(bytes))
    };
    let total = count()?;
    let mut snapshot = control.uart.lock().map_err(|_| std::io::Error::other("UART unavailable"))?;
    if total == u64::MAX || total == snapshot.0 {
        return Ok(());
    }
    if total < snapshot.0 || total > i64::MAX as u64 {
        return Err(std::io::Error::other("invalid UART byte count"));
    }
    let mut tail = vec![0; total.min(4096) as usize];
    file.read_exact_at(&mut tail, 18)?;
    if count()? == total {
        if total > 4096 {
            tail.rotate_left((total % 4096) as usize);
        }
        *snapshot = (total, tail);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Result, live::new_id};
    use std::env;

    #[test]
    fn uart_input_waits_for_acknowledgement() -> Result<()> {
        let path = env::temp_dir().join(new_id("uart input µ")?);
        let file = fs::File::options().create_new(true).read(true).write(true).open(&path)?;
        fs::remove_file(path)?;
        let control = process::Control::default();
        assert!(poll_input(&file, &control).is_err());
        file.write_all_at(&[1, 0], RX_READY)?;
        poll_input(&file, &control)?;
        assert!(matches!(*control.uart_input.lock().unwrap(), UartInput::Ready));
        *control.uart_input.lock().unwrap() = UartInput::Queued(b"abc".to_vec());
        poll_input(&file, &control)?;
        poll_input(&file, &control)?;
        let mut data = [0; 5];
        file.read_exact_at(&mut data, RX_READY)?;
        assert_eq!(&data, b"\x01\x03abc");
        assert!(matches!(*control.uart_input.lock().unwrap(), UartInput::Pending));
        file.write_all_at(&[0], RX_READY + 1)?;
        poll_input(&file, &control)?;
        assert!(matches!(*control.uart_input.lock().unwrap(), UartInput::Ready));
        file.write_all_at(&[2], RX_READY)?;
        assert!(poll_input(&file, &control).is_err());
        Ok(())
    }

    #[test]
    fn uart_tail_wrap_and_partial_publication() -> Result<()> {
        let path = env::temp_dir().join(new_id("uart µ")?);
        let file = fs::File::options().create_new(true).read(true).write(true).open(&path)?;
        fs::remove_file(path)?;
        let control = process::Control::default();
        let publish = |total: u64| file.write_all_at(&total.to_le_bytes(), 10);
        publish(3)?;
        assert!(poll_uart(&file, &control).is_err());
        file.write_all_at(b"A\r\n", 18)?;
        poll_uart(&file, &control)?;
        publish(u64::MAX)?;
        file.write_all_at(&[0; 4096], 18)?;
        file.write_all_at(b"endstart", 18)?;
        poll_uart(&file, &control)?;
        assert_eq!(control.uart.lock().unwrap().1, b"A\r\n");
        publish(8195)?;
        poll_uart(&file, &control)?;
        {
            let snapshot = control.uart.lock().unwrap();
            assert_eq!(snapshot.0, 8195);
            assert_eq!(snapshot.1.len(), 4096);
            assert!(snapshot.1.starts_with(b"start") && snapshot.1.ends_with(b"end"));
        }
        publish(1)?;
        assert!(poll_uart(&file, &control).is_err());
        Ok(())
    }
}
