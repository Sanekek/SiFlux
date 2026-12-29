use super::*;

#[test]
fn clear_tracks_the_stream_across_tail_rotation() {
    let mut view = SerialView { cleared: 6, ..Default::default() };
    assert_eq!(view.output(b"abc", 0, 9600).text, "");
    assert_eq!(view.output(b"cdefnew\r\n", 2, 9600).text, "new\r\n");
    assert_eq!(view.output(b"new\xff", 9, 9600).text, "new�");
    view.options.timestamps = true;
    view.query = "µs".into();
    assert_eq!(view.output("abc\r\n10 µS".as_bytes(), 7, 300).text, "[~0.400 s] 10 µS");
}

#[test]
fn sent_messages_stand_where_they_went_out() {
    let mut view = SerialView::default();
    view.sent(0, b"start\r\n");
    view.sent(4, b"\n");
    view.sent(6, "5 \u{b5}s".as_bytes());
    let text = |view: &SerialView, bytes: &[u8]| {
        let out = view.output(bytes, 0, 9600);
        (out.text, out.sent.into_iter().collect::<Vec<_>>())
    };
    // A message in the middle of a line comes after it, also while the line is not complete.
    let start = "› start\na:1\n› (empty line)\n";
    assert_eq!(text(&view, b"a:1\na:2"), (format!("{start}a:2\n› 5 \u{b5}s\n"), vec![0, 2, 4]));
    assert_eq!(text(&view, b"a:1\na:22\nok\n"), (format!("{start}a:22\n› 5 \u{b5}s\nok\n"), vec![0, 2, 4]));
    view.query = "\u{b5}S".into();
    assert_eq!(text(&view, b"a:1\na:22\nok\n"), ("› 5 \u{b5}s\n".into(), vec![0]));
    view.query.clear();
    view.clear(12);
    view.sent(12, b"again");
    assert_eq!(text(&view, b"a:1\na:22\nok\n"), ("› again\n".into(), vec![0]));
}

#[test]
fn a_new_run_keeps_the_message_but_not_what_was_sent() {
    let mut monitor = Monitor::initial(false);
    monitor.composer.message = "speed 5".into();
    monitor.serial.sent(0, b"speed 4");
    monitor.replay(true).unwrap();
    monitor.tab = 2;
    assert_eq!(monitor.composer.message, "speed 5");
    assert!(!monitor.serial.output(b"a:1\n", 0, 9600).text.contains("speed"));
}

#[test]
fn toolbar_fits_minimum_window() {
    let ctx = Context::default();
    crate::theme::setup(&ctx);
    let mut monitor = Monitor::preview_serial("test".into());
    monitor.result = json!({"measurement": {}});
    monitor.serial.query = "test".into();
    let input =
        RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(840., 197.))), ..Default::default() };
    let output = ctx.run(input, |ctx| {
        CentralPanel::default().frame(Frame::NONE).show(ctx, |ui| monitor.output(ui, false, false));
    });
    for s in output.shapes {
        if let Shape::Text(t) = s.shape {
            // Right-aligned text grows to the left of its position.
            let rect = t.galley.rect.translate(t.pos.to_vec2());
            assert!(s.clip_rect.contains_rect(rect), "{} {rect:?} {:?}", t.galley.text(), s.clip_rect);
        }
    }
}

#[test]
#[ignore = "benchmark: release mode"]
fn serial_render_benchmark() {
    let ctx = Context::default();
    crate::theme::setup(&ctx);
    let mut monitor = Monitor::preview_serial(String::new());
    let data = (0..9216).map(|i| format!("SF {i:04} {i:0110}\r\n")).collect::<String>();
    for size in [65536, 524288, 1048576] {
        let mut samples = vec![];
        for i in 0..24 {
            let end = size + i * 240;
            monitor.uart = (end as u64, data.as_bytes()[end - size..end].to_vec());
            let input = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(780., 400.))),
                events: vec![Event::PointerMoved(pos2(120. + i as f32, 180.))],
                ..Default::default()
            };
            let start = Instant::now();
            let out = ctx.run(input, |ctx| {
                CentralPanel::default().show(ctx, |ui| monitor.serial(ui, false));
            });
            std::hint::black_box(ctx.tessellate(out.shapes, out.pixels_per_point));
            if i >= 4 {
                samples.push(start.elapsed().as_micros());
            }
        }
        samples.sort_unstable();
        eprintln!("{size} bytes median {} µs p95 {} µs", samples[9], samples[18]);
    }
}

#[test]
#[ignore = "benchmark: 60 s, release mode"]
fn serial_replay_1mbps_60s() {
    const RING_LIMIT: usize = 1_048_576;
    const TARGET_BYTES: u64 = 60_000_000;
    const DURATION_SECS: u64 = 60;
    const FPS: u64 = 60;
    const TOTAL_FRAMES: u64 = DURATION_SECS * FPS;

    let ctx = Context::default();
    crate::theme::setup(&ctx);
    let mut monitor = Monitor::preview_serial(String::new());

    let mut ring: Vec<u8> = Vec::with_capacity(RING_LIMIT);
    let mut total: u64 = 0;
    let mut seq: u64 = 0;
    let mut frame_us: Vec<u128> = Vec::with_capacity(TOTAL_FRAMES as usize);
    let mut saw_omitted_label = false;

    let start = Instant::now();
    for frame in 1..=TOTAL_FRAMES {
        let target = TARGET_BYTES * frame / TOTAL_FRAMES;
        let mut chunk = Vec::with_capacity((target - total) as usize + 128);
        while total + chunk.len() as u64 + 120 <= target {
            use std::io::Write;
            let _ = write!(&mut chunk, "SF {seq:08} {:0106}\r\n", seq);
            seq += 1;
        }
        if total + (chunk.len() as u64) < target {
            let rem = (target - total - chunk.len() as u64) as usize;
            chunk.extend(std::iter::repeat_n(b'X', rem));
        }
        total += chunk.len() as u64;
        if chunk.len() >= RING_LIMIT {
            ring.clear();
            ring.extend_from_slice(&chunk[chunk.len() - RING_LIMIT..]);
        } else {
            let overflow = (ring.len() + chunk.len()).saturating_sub(RING_LIMIT);
            if overflow > 0 {
                ring.drain(..overflow);
            }
            ring.extend_from_slice(&chunk);
        }
        monitor.uart = (total, ring.clone());

        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(780., 400.))),
            ..Default::default()
        };
        let t0 = Instant::now();
        let out = ctx.run(input, |ctx| {
            CentralPanel::default().show(ctx, |ui| {
                monitor.serial_controls(ui);
                monitor.serial(ui, false);
            });
        });
        let omitted = total.saturating_sub(ring.len() as u64);
        if frame == TOTAL_FRAMES {
            let expected = format!("{total} bytes · {omitted} omitted");
            saw_omitted_label = out
                .shapes
                .iter()
                .any(|s| matches!(&s.shape, epaint::Shape::Text(t) if t.galley.text().contains(&expected)));
        }
        std::hint::black_box(ctx.tessellate(out.shapes, out.pixels_per_point));
        frame_us.push(t0.elapsed().as_micros());

        if (frame % (10 * FPS) == 0 || frame == 5 * FPS)
            && let Ok(text) = std::fs::read_to_string("/proc/self/smaps_rollup")
        {
            let kib = |field: &str| {
                let line = text.lines().find_map(|line| line.strip_prefix(field));
                line.and_then(|v| v.split_whitespace().next()?.parse::<u64>().ok()).unwrap_or(0)
            };
            eprintln!(
                "t={:2}s total={total} retained={} omitted={omitted} rss={} KiB priv={} KiB",
                frame / FPS,
                ring.len(),
                kib("Rss:"),
                kib("Private_Dirty:")
            );
        }

        let due = Duration::from_nanos(frame * 1_000_000_000 / FPS);
        if let Some(rem) = due.checked_sub(start.elapsed()) {
            std::thread::sleep(rem);
        }
    }

    let elapsed = start.elapsed().as_secs_f64();
    assert_eq!(total, TARGET_BYTES);
    assert_eq!(ring.len(), RING_LIMIT);
    assert!(saw_omitted_label, "expected visible omitted count label in final frame");
    frame_us.sort_unstable();
    let median = frame_us[frame_us.len() / 2];
    let p95 = frame_us[(frame_us.len() * 95) / 100];
    let max = *frame_us.last().unwrap();
    eprintln!(
        "DONE elapsed={elapsed:.2}s total={total} retained={} omitted={} frame_median={median}us p95={p95}us max={max}us",
        ring.len(),
        total - ring.len() as u64
    );
}
