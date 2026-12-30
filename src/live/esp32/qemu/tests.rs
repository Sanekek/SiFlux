use super::*;

#[test]
fn panel_requires_its_own_verified_worker() -> Result<()> {
    let root = env::temp_dir().canonicalize()?.join(new_id("panel")?);
    let dir = root.join(SIM_FOLDER);
    assert!(preflight(&root, "esp32c3").unwrap_err().to_string().contains("Compiler setup"));
    fs::create_dir_all(dir.join("lib"))?;
    let mut pins = json!({"patch":sha(PATCH),"sources":{"qemu":QEMU_SHA256}});
    for name in files("esp32c3") {
        fs::write(dir.join(name), name)?;
        pins[*name] = json!(sha(name.as_bytes()));
    }
    fs::write(dir.join("lib/libglib.dylib"), b"dylib")?;
    pins["libs"] = json!({"lib/libglib.dylib": sha(b"dylib")});
    write_json(&dir, "ready.json", &pins)?;
    assert!(preflight(&root, "esp32c3").is_err());
    pins["panel"] = json!(sha(PANEL));
    write_json(&dir, "ready.json", &pins)?;
    preflight(&root, "esp32c3")?;
    fs::write(dir.join("lib/libglib.dylib"), b"tampered")?;
    assert!(preflight(&root, "esp32c3").is_err());
    fs::write(dir.join("lib/libglib.dylib"), b"dylib")?;
    for bad in ["../escape", "/abs/lib.dylib", "", "./lib/libglib.dylib"] {
        assert!(!safe_rel_path(bad), "{bad}");
    }
    pins["libs"] = json!(["not-an-object"]);
    write_json(&dir, "ready.json", &pins)?;
    assert!(preflight(&root, "esp32c3").is_err());
    pins["libs"] = json!({"lib/libglib.dylib": sha(b"dylib")});
    write_json(&dir, "ready.json", &pins)?;
    fs::write(dir.join(files("esp32c3")[0]), "changed")?;
    assert!(preflight(&root, "esp32c3").is_err());
    fs::remove_dir_all(root)?;
    Ok(())
}

#[test]
fn uart_tail_streams_incrementally_and_rotates() {
    let control = process::Control::default();
    push_uart_tail(&control, b"", Duration::from_secs(1));
    assert_eq!(*control.uart.lock().unwrap(), (0, vec![]));
    push_uart_tail(&control, b"boot\r\n", Duration::from_secs(1));
    push_uart_tail(&control, b"READY\r\n", Duration::from_secs(1));
    assert_eq!(*control.uart.lock().unwrap(), (13, b"boot\r\nREADY\r\n".to_vec()));
    assert_eq!(control.line_ends.lock().unwrap().take(), [(6, 1_000_000), (13, 1_000_000)]);
    let filler = vec![b'A'; ESP_UART_TAIL_LIMIT - 4];
    push_uart_tail(&control, &filler, Duration::from_secs(1));
    {
        let slot = control.uart.lock().unwrap();
        assert_eq!(slot.0, 13 + (ESP_UART_TAIL_LIMIT - 4) as u64);
        assert_eq!(slot.1.len(), ESP_UART_TAIL_LIMIT);
        assert!(slot.1.starts_with(b"DY\r\n"));
        assert!(slot.1.ends_with(b"AAAA"));
    }
    let giant = [vec![b'B'; ESP_UART_TAIL_LIMIT], b"TAIL".to_vec()].concat();
    push_uart_tail(&control, &giant, Duration::from_secs(1));
    {
        let slot = control.uart.lock().unwrap();
        assert_eq!(slot.1.len(), ESP_UART_TAIL_LIMIT);
        assert!(slot.1.ends_with(b"TAIL"));
        assert!(slot.1.starts_with(b"BBBB"));
    }
}

#[test]
fn uart_tx_pump_handles_boot_partial_writes_pause_and_broken_pipe() -> Result<()> {
    use crate::desktop::UartInput;
    use std::io::{self, Write};
    struct FlakyPipe {
        written: Vec<u8>,
        actions: std::collections::VecDeque<io::Result<usize>>,
    }
    impl Write for FlakyPipe {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            match self.actions.pop_front().unwrap_or(Ok(buf.len())) {
                Ok(n) => {
                    let take = n.min(buf.len());
                    self.written.extend_from_slice(&buf[..take]);
                    Ok(take)
                }
                Err(e) => Err(e),
            }
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    let control = process::Control::default();
    let mut pump = UartTxPump::default();
    let mut pipe = FlakyPipe {
        written: vec![],
        actions: std::collections::VecDeque::from([
            Err(io::Error::from(io::ErrorKind::Interrupted)),
            Ok(2),
            Err(io::Error::from(io::ErrorKind::WouldBlock)),
            Ok(10),
        ]),
    };
    // Stays closed until QEMU boots and publishes sample.ready.
    pump.poll(&control, false, 0, Some(&mut pipe))?;
    assert!(matches!(*control.uart_input.lock().unwrap(), UartInput::Closed));
    // Transitions to Ready once booted.
    pump.poll(&control, true, 0, Some(&mut pipe))?;
    assert!(matches!(*control.uart_input.lock().unwrap(), UartInput::Ready));
    // Queue message: partial write (2 bytes) then WouldBlock keeps Pending.
    *control.uart_input.lock().unwrap() = UartInput::Queued(b"hello\n".to_vec());
    pump.poll(&control, true, 0, Some(&mut pipe))?;
    assert_eq!(pipe.written, b"he");
    assert!(matches!(*control.uart_input.lock().unwrap(), UartInput::Pending));
    // Pause does not write remaining bytes.
    pump.poll(&control, true, 2, Some(&mut pipe))?;
    assert_eq!(pipe.written, b"he");
    // Resume finishes remaining bytes and returns to Ready.
    pump.poll(&control, true, 0, Some(&mut pipe))?;
    assert_eq!(pipe.written, b"hello\n");
    assert!(matches!(*control.uart_input.lock().unwrap(), UartInput::Ready));
    // BrokenPipe closes receiver cleanly without erroring the tick loop.
    pipe.actions.push_back(Err(io::Error::from(io::ErrorKind::BrokenPipe)));
    *control.uart_input.lock().unwrap() = UartInput::Queued(b"x".to_vec());
    pump.poll(&control, true, 0, Some(&mut pipe))?;
    assert!(matches!(*control.uart_input.lock().unwrap(), UartInput::Closed));
    // Subsequent ticks stay closed.
    pump.poll(&control, true, 0, Some(&mut pipe))?;
    assert!(matches!(*control.uart_input.lock().unwrap(), UartInput::Closed));
    Ok(())
}
