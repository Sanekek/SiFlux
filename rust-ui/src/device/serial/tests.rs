use super::*;

fn port() -> Port {
    Port {
        tty: "ttyUSB0".into(),
        vendor: 0x1a86,
        product: 0x7523,
        driver: Some("ch341".into()),
        serial: None,
        connection: None,
    }
}

fn frame(ctx: &Context, click: Option<Pos2>, mut draw: impl FnMut(&mut Ui)) -> Vec<(String, Rect)> {
    let events = click.map(|pos| crate::tests::click_events(pos).to_vec()).unwrap_or_default();
    let output = ctx.run(
        RawInput {
            events,
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(840., 550.))),
            ..Default::default()
        },
        |ctx| {
            CentralPanel::default().show(ctx, |ui| {
                ui.set_width(510.);
                draw(ui);
            });
        },
    );
    output
        .shapes
        .into_iter()
        .filter_map(|s| match s.shape {
            Shape::Text(t) if !t.galley.elided => {
                Some((t.galley.text().into(), Rect::from_min_size(t.pos, t.galley.size())))
            }
            _ => None,
        })
        .collect()
}

#[test]
fn pending_send_blocks_another_even_after_worker_takes_payload() {
    let (tx, rx) = mpsc::sync_channel(1);
    let mut shared = Shared::new(Status::Opening, 115200);
    assert!(!shared.queue(&tx, b"early"));
    shared.status = Status::Connected;
    assert!(shared.queue(&tx, b"one"));
    assert_eq!(rx.try_recv().unwrap(), b"one");
    assert!(!shared.queue(&tx, b"two"));
    shared.tx_pending = false;
    shared.status = Status::Disconnected("closed".into());
    assert!(!shared.queue(&tx, b"late"));
    assert!(rx.try_recv().is_err());
    drop(rx);
    shared.status = Status::Connected;
    assert!(!shared.queue(&tx, b"lost"));
    assert!(!shared.tx_pending);
}

#[test]
fn a_lost_board_leaves_the_status_bar_and_the_selection() {
    let (_fixture, mut app, _) = crate::tests::desktop();
    let own_serial = port();
    let shared_chip = Port { connection: Some("3-1:14".into()), ..port() };
    let path = port_path("ttyUSB0");
    let closed_msg = format!("Serial monitor closed {path}. Port busy");
    for (port, unplugged, kept, notice) in [
        (&shared_chip, true, false, "was disconnected. Connect it and choose its port again."),
        (&own_serial, true, true, "was disconnected."),
        (&shared_chip, false, true, closed_msg.as_str()),
    ] {
        let mut shared = Shared::new(Status::Connected, 115200);
        shared.end("Port busy".into(), unplugged);
        app.selected_port = Some(port.clone());
        app.notice = format!("Connected to {path}");
        app.monitor.physical = Some(Physical::pretend(shared));
        app.poll_serial_end();
        assert_eq!(app.selected_port.is_some(), kept, "{notice}");
        assert!(app.notice.ends_with(notice), "{}", app.notice);
        // Said once. A later message stays.
        app.notice = "Later".into();
        app.poll_serial_end();
        assert_eq!(app.notice, "Later");
    }
}

#[test]
fn rx_burst_is_session_local_and_never_filters_repeated_records() {
    let mut shared = Shared::new(Status::Connected, 115200);
    let record = b"SF 00000017 0000011528\r\n";
    for _ in 0..10 {
        shared.receive(&record.repeat(170), 115200, Duration::from_millis(150));
    }
    assert!(shared.rx_burst);
    shared.receive(record, 115200, Duration::from_secs(10));
    assert!(shared.rx_burst);
    assert_eq!(shared.bytes, record.repeat(1701));
    assert_eq!(shared.total, 1701 * 24);
    assert!(!Shared::new(Status::Opening, 115200).rx_burst);
}

#[test]
fn rx_budget_allows_queue_and_rate_margin_at_selected_baud() {
    let mut shared = Shared::new(Status::Connected, 115200);
    shared.receive(&[0; 4096], 9600, Duration::ZERO);
    shared.receive(&[0; 1008], 9600, Duration::from_secs(1));
    assert!(!shared.rx_burst);
    shared.receive(b"x", 9600, Duration::from_secs(1));
    assert!(shared.rx_burst);
    let mut fast = Shared::new(Status::Connected, 115200);
    fast.receive(&[0; 8192], 115200, Duration::from_secs(1));
    assert!(!fast.rx_burst);
}

#[test]
fn numbered_replies_retain_exact_tail_across_partial_reads() {
    let payload = "a".repeat(249);
    let mut replies = Vec::new();
    for i in 0..4000 {
        replies.extend_from_slice(format!("ESP32 #{} [254] s{i:04}{payload}\r\n", 2380 + i).as_bytes());
    }
    let mut shared = Shared::new(Status::Connected, 115200);
    for (index, chunk) in replies.chunks(173).enumerate() {
        shared.receive(chunk, 115200, Duration::from_millis(16 * index as u64));
    }
    assert!(!shared.rx_burst);
    assert_eq!(shared.total, 1_096_000);
    assert_eq!(shared.total - shared.bytes.len() as u64, 47_424);
    assert_eq!(shared.bytes, replies[47_424..]);
}

#[test]
fn shared_ring_bounds_memory_and_tracks_total() {
    let mut shared = Shared::new(Status::Connected, 115200);
    let first = vec![b'a'; RING_LIMIT];
    shared.push(&first);
    assert_eq!(shared.total, RING_LIMIT as u64);
    assert_eq!(shared.bytes.len(), RING_LIMIT);
    shared.push(b"hello");
    assert_eq!(shared.total, RING_LIMIT as u64 + 5);
    assert_eq!(shared.bytes.len(), RING_LIMIT);
    assert!(shared.bytes.ends_with(b"hello"));
    let huge = vec![b'z'; RING_LIMIT + 10];
    shared.push(&huge);
    assert_eq!(shared.bytes.len(), RING_LIMIT);
    assert!(shared.bytes.iter().all(|&b| b == b'z'));
}

#[test]
fn confirmation_warns_about_reset_and_needs_separate_click() {
    let ctx = Context::default();
    theme::setup(&ctx);
    let mut checked = false;
    let mut allow_tx = false;
    let mut draw = |click| {
        let mut choice = Choice::Wait;
        let labels = frame(&ctx, click, |ui| {
            ui.heading("Connect serial monitor");
            choice = confirmation(
                ui,
                MODAL_WIDTH,
                Board::default(),
                &port(),
                "3-2",
                115200,
                &mut checked,
                &mut allow_tx,
            );
        });
        (choice, labels, allow_tx)
    };
    draw(None);
    let (_, labels, _) = draw(None);
    let pos = |label: &str| {
        labels
            .iter()
            .find(|(s, _)| s.contains(label))
            .unwrap_or_else(|| panic!("{label} missing in {labels:?}"))
            .1
            .center()
    };
    for label in ["ttyUSB0", "1a86:7523", "USB 3-2", "115200 baud", "Read-only", "reset"] {
        assert!(pos(label).y < 520.);
    }
    let connect = labels.iter().find(|(s, _)| s == "Connect").unwrap().1.center();
    assert_eq!(draw(Some(connect)).0, Choice::Wait);
    let (choice, _, tx_enabled) = draw(Some(pos("Confirmed")));
    assert_eq!(choice, Choice::Wait);
    assert!(!tx_enabled);
    let (choice, _, tx_enabled) = draw(Some(pos("Allow sending")));
    assert_eq!(choice, Choice::Wait);
    assert!(tx_enabled);
    assert_eq!(draw(Some(connect)).0, Choice::Approve);
}
