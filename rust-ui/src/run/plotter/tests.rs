use super::*;

/// Values of a line as text, or `text`.
fn read(line: &str) -> String {
    values(line).map_or("text".into(), |values| {
        let one = |v: &Value| format!("{}={}/{}", v.name.unwrap_or("-"), v.number, v.decimals);
        values.iter().map(one).collect::<Vec<_>>().join(" ")
    })
}

#[test]
fn only_lines_of_numbers_are_data() {
    for (line, expected) in [
        ("23.50\r\n", "-=23.5/2"),
        ("1,2;3\t4 5", "-=1/0 -=2/0 -=3/0 -=4/0 -=5/0"),
        ("temp:23.5,light:-410", "temp=23.5/1 light=-410/0"),
        ("temp: 23.5 light: 410", "temp=23.5/1 light=410/0"),
        ("Sensor 1: 5.0, Sensor 2: 1e3", "Sensor 1=5/1 Sensor 2=1000/0"),
        ("Größe:1,", "Größe=1/0"),
        ("a:nan,b:ovf", "a=inf/0 b=inf/0"),
    ] {
        assert_eq!(read(line), expected, "{line}");
    }
    for line in [
        "",
        "\r\n",
        ",",
        "hello",
        "heater on",
        "temp:",
        "temp:high",
        "12:30",
        "12:30:45",
        "10:32 temp:5",
        "temp:23.5 C",
        "WiFi: 192.168.1.1",
        "a:b:5",
        "5 volts",
        "SiFlux 1.0",
        "0x10",
    ] {
        assert_eq!(read(line), "text", "{line}");
    }
}

/// Feeds text whose lines end every 100 ms.
fn feed(plotter: &mut Plotter, all: &str, from: usize) {
    let ends = all.bytes().enumerate().filter(|(_, b)| *b == b'\n').enumerate();
    let ends = ends.map(|(n, (at, _))| (at as u64 + 1, 100_000 * (n as u64 + 1)));
    let seen = if plotter.seen > all.len() as u64 { 0 } else { plotter.seen };
    plotter.feed(all.len() as u64, &all.as_bytes()[from..], ends.filter(|(at, _)| *at > seen).collect());
}

fn column(plotter: &Plotter, curve: usize) -> Vec<f64> {
    plotter.samples.iter().map(|s| s.values[curve]).collect()
}

#[test]
fn lines_arrive_in_pieces_and_keep_their_times() {
    let mut plotter = Plotter::default();
    for text in ["a:1\na:", "a:1\na:2\nready\n", "a:1\na:2\nready\n", "a:1\na:2\nready\nb:5.25\na:3,b:6"] {
        feed(&mut plotter, text, 0);
    }
    assert_eq!(plotter.samples.iter().map(|s| s.at).collect::<Vec<_>>(), [0.1, 0.2, 0.4]);
    assert_eq!(plotter.notes.iter().map(|n| (n.at, n.text.as_str())).collect::<Vec<_>>(), [(0.3, "ready")]);
    assert_eq!(plotter.csv(), "seconds,\"a\",\"b\"\n0.100000,1,\n0.200000,2,\n0.400000,,5.25\n");
    assert_eq!(plotter.curves[1].decimals, 2);
    feed(&mut plotter, "a:1\n", 0);
    assert_eq!(column(&plotter, 0), [1.], "a shorter stream is a new one");
}

#[test]
fn lost_lines_interrupt_the_curve_and_drop_a_cut_line() {
    let mut plotter = Plotter::default();
    feed(&mut plotter, "10\n20\n", 0);
    // Only `5\n60\n` is left of `45\n60\n`.
    feed(&mut plotter, "10\n20\n30\n45\n60\n", 10);
    assert_eq!(column(&plotter, 0), [10., 20., BREAK, 60.]);
    assert!(!plotter.csv().contains("inf"));
}

#[test]
fn clear_keeps_the_stream_and_a_new_run_keeps_the_choices() {
    let mut plotter = Plotter::default();
    plotter.hidden.insert("a".into());
    feed(&mut plotter, "a:1\nold:2\n", 0);
    plotter.clear();
    feed(&mut plotter, "a:1\nold:2\na:3\n", 0);
    assert_eq!((plotter.curves.len(), column(&plotter, 0)), (1, vec![3.]));
    plotter.restart();
    feed(&mut plotter, "a:7\n", 0);
    assert_eq!(column(&plotter, 0), [7.]);
    assert!(plotter.hidden.contains("a"));
}

#[test]
fn saved_text_without_times_is_not_drawn() {
    let mut plotter = Plotter::default();
    plotter.feed(5, b"PASS\n", vec![]);
    assert!(!plotter.untimed);
    plotter.feed(9, b"PASS\na:1\n", vec![]);
    assert!(plotter.untimed && plotter.curves.is_empty());
}

#[test]
fn memory_stays_bounded() {
    let mut plotter = Plotter::default();
    let line = (0..12).map(|n| format!("v{n}:1")).collect::<Vec<_>>().join(",");
    plotter.line(&line, 0.);
    for n in 0..MAX_SAMPLES + 10 {
        plotter.push(n as f64, [1.; MAX_CURVES]);
    }
    for n in 0..MAX_NOTES + 10 {
        plotter.line("some text", (MAX_SAMPLES + n) as f64);
    }
    assert_eq!((plotter.samples.len(), plotter.notes.len()), (MAX_SAMPLES, MAX_NOTES));
    assert!(plotter.too_many && plotter.curves.len() == MAX_CURVES);
}
