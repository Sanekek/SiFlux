use super::*;

/// Both sides of a pseudoterminal have the same.
pub fn speed(file: &File) -> (u32, u32) {
    let mut settings = std::mem::MaybeUninit::<libc::termios2>::uninit();
    // SAFETY: a successful TCGETS2 initializes the settings.
    unsafe {
        check(libc::ioctl(file.as_raw_fd(), libc::TCGETS2, settings.as_mut_ptr())).unwrap();
        let settings = settings.assume_init();
        (settings.c_ispeed, settings.c_ospeed)
    }
}

#[test]
fn relay_preserves_partial_writes_and_propagates_disconnects() -> io::Result<()> {
    let mut pending = Pending::default();
    let mut first = [0; 2];
    pending.transfer(&b"abcd"[..], &mut first[..])?;
    assert_eq!(&first, b"ab");
    let mut next = &b"ef"[..];
    let (mut blocked, _peer) = std::os::unix::net::UnixStream::pair()?;
    blocked.set_nonblocking(true)?;
    let full = (0..4096).try_for_each(|_| blocked.write_all(&[0; 4096]));
    assert_eq!(full.unwrap_err().kind(), io::ErrorKind::WouldBlock);
    pending.transfer(&mut next, &mut blocked)?;
    assert_eq!(next, b"ef");
    let mut out = Vec::new();
    pending.transfer(&mut next, &mut out)?;
    pending.transfer(&mut next, &mut out)?;
    assert_eq!(out, b"cdef");
    assert!(pending.transfer(&mut next, &mut out).is_err());
    assert_eq!(pending.transfer(&b"x"[..], &mut [][..]).unwrap_err().kind(), io::ErrorKind::WriteZero);
    Ok(())
}

#[test]
fn unlocked_holder_and_racing_open_are_rejected() -> Result<()> {
    if isolated_test_parent()? {
        return Ok(());
    }
    let (_master, holder, node) = pseudo()?;
    let rdev = holder.metadata()?.rdev();
    assert!(check_holders(rdev, None).unwrap_err().to_string().contains("in use"));
    let racing = tty(Path::new(&node))?;
    let err = claim_tty(&racing, rdev, || panic!("holder missed")).unwrap_err();
    assert!(err.to_string().contains("in use"));
    drop(racing);
    // Refusal must not leave the original holder under TIOCEXCL.
    drop(tty(Path::new(&node))?);
    drop(holder);
    let fresh = tty(Path::new(&node))?;
    claim_tty(&fresh, rdev, || Ok(()))?;
    assert_eq!(tty(Path::new(&node)).unwrap_err().raw_os_error(), Some(libc::EBUSY));
    Ok(())
}

#[test]
fn exclusive_and_bidirectional_without_reopening() -> Result<()> {
    if isolated_test_parent()? {
        return Ok(());
    }
    let (mut board, physical, node) = pseudo()?;
    exclusive(&physical)?;
    assert_eq!(tty(Path::new(&node)).unwrap_err().raw_os_error(), Some(libc::EBUSY));
    let mut relay = Relay::simulated(physical, None)?;
    let mut tool = tty(Path::new(&relay.name))?;
    for byte in [0, 0x11, 0x13, 0xff, b'\n'] {
        tool.write_all(&[byte])?;
        relay.pump()?;
        let mut got = [0];
        board.read_exact(&mut got)?;
        assert_eq!(got, [byte]);
        board.write_all(&[byte])?;
        relay.pump()?;
        tool.read_exact(&mut got)?;
        assert_eq!(got, [byte]);
    }
    board.write_all(b"SiFlux Mega 2560 D13 v1\r\n")?;
    assert!(relay.mega_marker(|| Ok(()))?);
    drop(board);
    assert!(relay.pump().is_err());
    Ok(())
}

#[test]
fn drain_reset_burst_consumes_boot_output_and_stops_when_quiet() -> Result<()> {
    let (mut board, physical, _) = pseudo()?;
    let relay = Relay::simulated(physical, None)?;
    board.write_all(b"entry 0x400805b4\r\nESP32 ready\r\n")?;
    let started = Instant::now();
    let seen = relay.drain_reset_burst(Duration::from_millis(500), Duration::from_millis(40));
    assert_eq!(seen, b"entry 0x400805b4\r\nESP32 ready\r\n");
    assert!(started.elapsed() < Duration::from_millis(400), "should exit once the burst settles");
    let mut leftover = [0u8; 64];
    assert_eq!((&relay.physical).read(&mut leftover).unwrap_err().kind(), io::ErrorKind::WouldBlock);
    Ok(())
}

#[test]
fn what_a_chip_said_before_its_restart_does_not_count() -> Result<()> {
    let (mut board, physical, _) = pseudo()?;
    let (lines, changes) = std::sync::mpsc::channel();
    let relay = Relay::simulated(physical, Some(lines))?;
    board.write_all(b"boot mode:(1,6)")?;
    let chip = std::thread::spawn(move || {
        let released = |change: &(libc::c_int, bool)| *change == (libc::TIOCM_RTS, false);
        assert!(changes.iter().any(|change| released(&change)));
        board.write_all(b"boot mode:(3,6)").unwrap();
        board
    });
    assert_eq!(relay.hard_reset(true)?, b"boot mode:(3,6)");
    chip.join().unwrap();
    Ok(())
}

#[test]
fn a_port_takes_every_speed_and_passes_bytes_unchanged() -> Result<()> {
    let (mut board, port, _) = pseudo()?;
    for &baud in BAUD_RATES {
        raw_at(&port, baud)?;
        assert_eq!((speed(&port), speed(&board)), ((baud, baud), (baud, baud)));
    }
    for constant in [libc::B9600, libc::B115200] {
        assert!(raw_at(&port, constant).is_err());
    }
    let every: Vec<u8> = (0..=255).collect();
    let mut got = [0; 256];
    board.write_all(&every)?;
    (&port).read_exact(&mut got)?;
    assert_eq!(got, *every);
    (&port).write_all(&every)?;
    board.read_exact(&mut got)?;
    assert_eq!(got, *every);
    Ok(())
}

#[test]
fn built_in_usb_resets_once_into_the_right_mode() {
    // How the USB-Serial/JTAG controller reads the lines, from the technical reference manual.
    let resets = |steps: &[Step], (mut dtr, mut rts): (bool, bool)| {
        let (mut upload, mut resets) = (false, Vec::new());
        for (at, &(line, asserted, _)) in steps.iter().enumerate() {
            if line == libc::TIOCM_DTR {
                dtr = asserted
            } else {
                rts = asserted
            }
            match (rts, dtr) {
                (false, false) => upload = false,
                (false, true) => upload = true,
                (true, false) => resets.push((at, upload)),
                (true, true) => (),
            }
        }
        assert_eq!((dtr, rts), (false, false), "a serial monitor finds both lines at rest");
        resets
    };
    // Linux asserts both lines when it opens the port.
    assert_eq!(resets(&UPLOAD_MODE, (true, true)), [(RESET, true)]);
    assert_eq!(resets(&PROGRAM, (false, false)), [(1, false)]);
}
