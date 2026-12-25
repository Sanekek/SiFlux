//! This test program also plays a clangd that fails. What it does then is written beside its home.
use super::*;
use std::io::Write;

const SOON: Duration = Duration::from_secs(10);

fn files(all: &[(&str, &str)]) -> Files {
    all.iter().map(|(name, text)| ((*name).into(), Arc::new((*text).into()))).collect()
}

struct Lab {
    helper: Helper,
    project: Project,
    problems: BTreeMap<String, Vec<Problem>>,
    states: Vec<State>,
    asked: u64,
}

impl Lab {
    fn new(helper: Helper, board: &str, all: &[(&str, &str)]) -> Self {
        let project = Project {
            version: 1,
            board: board.parse().ok(),
            main: "Main.ino".into(),
            files: files(all),
            libraries: BTreeMap::new(),
            shown: Some("Main.ino".into()),
        };
        Self { helper, project, problems: BTreeMap::new(), states: Vec::new(), asked: 0 }
    }
    fn show(&mut self) {
        self.project.version += 1;
        self.helper.show(self.project.clone());
    }
    fn write(&mut self, name: &str, text: &str) {
        self.project.files.insert(name.into(), Arc::new(text.into()));
        self.show();
    }
    /// Read news until something is there.
    fn until<T>(&mut self, what: &str, mut found: impl FnMut(&Self, &News) -> Option<T>) -> T {
        let end = Instant::now() + SOON;
        loop {
            let left = end.saturating_duration_since(Instant::now());
            let Ok(news) = self.helper.news.recv_timeout(left) else {
                panic!("{what}: {:?} {:?}", self.states, self.problems)
            };
            match &news {
                News::State(state) => self.states.push(state.clone()),
                News::Problems { version, file, text, problems } if *version == self.project.version => {
                    assert!(self.project.files.get(file).is_none_or(|now| now == text), "{file}");
                    self.problems.insert(file.clone(), problems.clone());
                }
                _ => {}
            }
            if let Some(found) = found(self, &news) {
                return found;
            }
        }
    }
    /// What is wrong with a file once it was read.
    fn check(&mut self, file: &str) -> Vec<String> {
        let version = self.project.version;
        self.until(file, |lab, news| {
            matches!(news, News::Problems { version: v, file: f, .. } if *v == version && f == file)
                .then(|| lab.problems[file].iter().map(|problem| problem.message.clone()).collect())
        })
    }
    /// Ask about the place of `|` in a piece of a file.
    fn ask(&mut self, file: &str, piece: &str, ask: Ask) -> Answer {
        let nothing = Arc::default();
        let text = match file.strip_prefix(LIBRARIES).and_then(|key| key.split_once('/')) {
            Some((dir, path)) => &self.project.libraries[dir][path],
            None => self.project.files.get(file).unwrap_or(&nothing),
        };
        let (before, after) = piece.split_once('|').unwrap();
        let at = text.find(&format!("{before}{after}")).unwrap() + before.len();
        self.asked += 1;
        self.helper.ask(self.asked, Question { file: file.into(), at, ask });
        let asked = self.asked;
        self.until(piece, |_, news| match news {
            News::Answer { id, answer, .. } if *id == asked => Some(answer.clone()),
            _ => None,
        })
    }
    fn texts(&self, places: &[Place]) -> Vec<String> {
        let line = |place: &Place| self.project.files[&place.file][..place.range.start].matches('\n').count() + 1;
        places.iter().map(|place| format!("{}:{}", place.file, line(place))).collect()
    }
    fn after(&self, file: &str, edits: &[Edit]) -> String {
        let mut text = self.project.files[file].to_string();
        for edit in edits.iter().rev() {
            text.replace_range(edit.range.clone(), &edit.text);
        }
        text
    }
}

#[test]
fn fake() {
    let program = std::env::current_exe().unwrap();
    let Some(Ok(part)) = program.ancestors().nth(3).map(|tools| std::fs::read_to_string(tools.join("part")))
    else {
        return;
    };
    let say = |message: Value| {
        let body = message.to_string();
        print!("Content-Length: {}\r\n\r\n{body}", body.len());
        std::io::stdout().flush().unwrap();
    };
    let greet = |encoding| say(serde_json::json!({"id": 1, "result": {"offsetEncoding": encoding}}));
    match part.as_str() {
        "crash" => return,
        "letters" => greet("utf-16"),
        "silent" => greet("utf-8"),
        // Asks for a lot and gives nonsense.
        _ => {
            greet("utf-8");
            for n in 0..200 {
                say(serde_json::json!({"id": n, "method": "x"}));
                say(serde_json::json!({"id": n + 1000, "result": [[], 7]}));
                say(serde_json::json!({"method": "textDocument/publishDiagnostics", "params": {"uri": n}}));
            }
            say(serde_json::json!([1, "2", null]));
        }
    }
    std::io::copy(&mut std::io::stdin(), &mut std::io::sink()).unwrap();
}

/// A tool folder with this program in the place of clangd.
struct Fake(PathBuf);

impl Fake {
    fn new(part: &str) -> Self {
        // macOS keeps its temporary folder behind a link, which tool folders refuse.
        let base = crate::platform::Dir::open(&std::env::temp_dir()).unwrap().location().unwrap();
        let folder = base.join(live::new_id("fake µ").unwrap());
        let program = program(&folder);
        std::fs::create_dir_all(program.parent().unwrap()).unwrap();
        std::fs::copy(std::env::current_exe().unwrap(), program).unwrap();
        std::fs::write(folder.join("part"), part).unwrap();
        Self(folder)
    }
    fn lab(&self) -> Lab {
        let program = Program {
            tools: self.0.clone(),
            arguments: ["--exact", "language::tests::fake", "--nocapture", "--"].map(Into::into).into(),
            flags: Some(flags::Flags::default()),
        };
        Lab::new(Helper::with(program, || ()), "uno", &[("Main.ino", "void setup() {}")])
    }
}

impl Drop for Fake {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn stopped(lab: &mut Lab) -> String {
    lab.until("stops", |_, news| match news {
        News::State(State::Stopped(why)) => Some(why.clone()),
        _ => None,
    })
}

#[test]
fn a_clangd_that_fails_is_started_again_but_not_forever() {
    let fake = Fake::new("crash");
    let mut lab = fake.lab();
    lab.show();
    // The first failure may have been bad luck. After that it waits for the next change.
    while lab.until("rests or stops", |_, news| match news {
        News::State(State::Resting) => Some(true),
        News::State(State::Stopped(_)) => Some(false),
        _ => None,
    }) {
        lab.show();
    }
    assert_eq!(lab.states.iter().filter(|state| **state == State::Starting).count(), FAILURES);
    assert!(matches!(lab.states.last(), Some(State::Stopped(why)) if why.contains("3 times")));
    assert!(matches!(lab.ask("Main.ino", "se|tup", Ask::Hover), Answer::Failed(_)));
}

#[test]
fn a_clangd_that_does_not_fit_is_not_used() {
    let fake = Fake::new("letters");
    let mut lab = fake.lab();
    lab.show();
    assert!(
        lab.until("fails", |_, news| match news {
            News::State(State::Stopped(why)) => Some(why.clone()),
            News::State(State::Resting) => Some(String::new()),
            _ => None,
        })
        .is_empty()
    );
    let mut lab = Lab::new(Helper::start(Path::new("/nowhere"), || ()), "uno", &[("Main.ino", "")]);
    lab.show();
    assert!(!stopped(&mut lab).is_empty());
}

#[test]
fn nonsense_changes_nothing_and_the_end_is_quick() {
    for part in ["odd", "silent"] {
        let fake = Fake::new(part);
        let mut lab = fake.lab();
        lab.show();
        lab.until("ready", |_, news| (*news == News::State(State::Ready)).then_some(()));
        // An answer that never comes does not hold up anything else.
        lab.helper.ask(1, Question { file: "Main.ino".into(), at: 6, ask: Ask::Hover });
        assert_eq!(lab.ask("Main.ino", "se|tup", Ask::Fix), Answer::Fixes(vec![]));
        assert!(matches!(lab.ask("other.h", "|", Ask::Hover), Answer::Failed(_)));
        let start = Instant::now();
        drop(lab);
        assert!(start.elapsed() < Duration::from_secs(5));
    }
}

/// Tools with the compilers and clangd.
fn real(board: &str, all: &[(&str, &str)]) -> Lab {
    let tools = std::env::var_os("SIFLUX_TOOLS").unwrap();
    Lab::new(Helper::start(Path::new(&tools), || ()), board, all)
}

const SKETCH: &str = "#include <Servo.h>\r
#include \"pins.h\"\r
Servo arm;\r
int µ = 1;\r
void setup() {\r
  arm.attach(9);\r
  Serial.begin(9600);\r
  blink(LED, 100);\r
}\r
void loop() { steps(blinked); }\r
// Makes it blink.\r
void blink(int pin, int wait) { digitalWrite(pin, HIGH); delay(wait); blinked++; }\r
";
const PINS: &str = "#pragma once\n#define LED 13\nextern int blinked;\nvoid steps(int count);\n";
const STEPS: &str =
    "#include <Arduino.h>\n#include \"pins.h\"\nint blinked;\nvoid steps(int count) { blinked = count; }\n";
const SERVO: &str = "#pragma once\nclass Servo {\npublic:\n  int attach(int pin);\n  void write(int angle);\n};\n";

fn finds_its_way(board: &str) {
    let mut lab = real(
        board,
        &[
            ("Main.ino", SKETCH),
            ("more.ino", "void more() { blink(LED, 5); }\n"),
            ("pins.h", PINS),
            ("steps.cpp", STEPS),
            ("plain.c", "#include <stdint.h>\nint class(uint8_t new) { return new; }\n"),
        ],
    );
    let servo = files(&[("Servo.h", SERVO), ("Servo.cpp", "#include \"Servo.h\"\n"), ("examples/a/a.ino", "")]);
    lab.project.libraries.insert("Servo".into(), servo);
    lab.show();
    // News about the files of the sketch are in the order of their names.
    assert_eq!(lab.check("more.ino"), [""; 0]);
    assert_eq!(lab.problems["Main.ino"], []);

    // Errors go to the right place of the right file, and away again.
    lab.write("more.ino", "void more() { blink(LED, 5) }\n");
    assert_eq!(lab.check("more.ino"), ["Expected ';' after expression"]);
    assert_eq!(lab.problems["more.ino"][0].range, 26..27);
    assert_eq!(lab.problems["Main.ino"], []);
    let Answer::Fixes(fixes) = lab.ask("more.ino", "bl|ink", Ask::Fix) else { panic!() };
    assert_eq!(lab.after("more.ino", &fixes[0].edits["more.ino"]), "void more() { blink(LED, 5); }\n");
    lab.write("more.ino", "void more() { blink(LED, 5); }\n");
    assert_eq!(lab.check("more.ino"), [""; 0]);

    // An error in a header shows where it is included, although nobody has the header open.
    lab.write("pins.h", &PINS.replace("extern int blinked", "extern itn blinked"));
    let found = lab.until("error of a header", |lab, _| lab.problems["Main.ino"].first().cloned());
    assert_eq!(found.message, "pins.h, line 3: unknown type name 'itn'");
    assert_eq!(&SKETCH[found.range.clone()], "\"pins.h\"");
    lab.write("pins.h", PINS);
    lab.until("no error", |lab, _| lab.problems["Main.ino"].is_empty().then_some(()));

    // Names.
    let names = |answer: Answer| match answer {
        Answer::Items(items, _) => items,
        answer => panic!("{answer:?}"),
    };
    let found = names(lab.ask("Main.ino", "  Serial.be|gin", Ask::Complete));
    let begin = found.iter().find(|item| item.name == "begin").unwrap();
    assert_eq!((begin.sort, begin.detail.starts_with('(')), (Sort::Function, true));
    assert_eq!(&SKETCH[begin.range.clone().unwrap()], "be");
    let found = names(lab.ask("Main.ino", "  bli|nk(LED", Ask::Complete));
    assert!(["blink", "blinked"].iter().all(|name| found.iter().any(|item| item.name == *name)), "{found:?}");
    // One from a header that comes with the board, and a macro.
    for (piece, name) in [("digi|talWrite", "digitalWrite"), ("L|ED, 100", "LED")] {
        let found = names(lab.ask("Main.ino", piece, Ask::Complete));
        assert!(found.iter().any(|item| item.name == name), "{name}: {found:?}");
    }
    let Answer::Signature(Some(found)) = lab.ask("Main.ino", "blink(LED, |100", Ask::Signature) else { panic!() };
    assert_eq!(found.label, "blink(int pin, int wait) -> void");
    assert_eq!(&found.label[found.active.unwrap()], "int wait");
    let Answer::Hover(Some(found)) = lab.ask("Main.ino", "  bl|ink(LED", Ask::Hover) else { panic!() };
    assert_eq!(found, "void blink(int pin, int wait)\n\nMakes it blink.");
    let Answer::Hover(Some(found)) = lab.ask("Main.ino", "(L|ED", Ask::Hover) else { panic!() };
    assert!(found.starts_with("#define LED 13"), "{found}");

    // Places.
    let places = |lab: &mut Lab, file: &str, piece: &str, ask: Ask| match lab.ask(file, piece, ask) {
        Answer::Places(places) => lab.texts(&places),
        answer => panic!("{answer:?}"),
    };
    assert_eq!(places(&mut lab, "more.ino", "bl|ink", Ask::Define), ["Main.ino:12"]);
    assert_eq!(places(&mut lab, "Main.ino", "void bl|ink", Ask::Define), ["Main.ino:12"]);
    assert_eq!(places(&mut lab, "Main.ino", "{ st|eps(", Ask::Define), ["steps.cpp:4"]);
    assert_eq!(places(&mut lab, "Main.ino", "\"pi|ns.h", Ask::Define), ["pins.h:1"]);
    let Answer::Places(found) = lab.ask("Main.ino", "arm.att|ach", Ask::Define) else { panic!() };
    assert_eq!((found[0].file.as_str(), &SERVO[found[0].range.clone()]), ("libraries/Servo/Servo.h", "attach"));
    let Answer::Outside(name) = lab.ask("Main.ino", "digital|Write", Ask::Define) else { panic!() };
    assert!(name.ends_with(".h"), "{name}");
    assert_eq!(
        places(&mut lab, "Main.ino", "  bl|ink(LED", Ask::Uses),
        ["Main.ino:8", "Main.ino:12", "more.ino:1"]
    );
    let all = ["Main.ino:10", "Main.ino:12", "pins.h:3", "steps.cpp:3", "steps.cpp:4"];
    assert_eq!(places(&mut lab, "Main.ino", "blink|ed)", Ask::Uses), all);

    // A new name reaches every file, or none.
    let Answer::Edits(edits) = lab.ask("Main.ino", "blink|ed)", Ask::Rename("times".into())) else { panic!() };
    assert_eq!(edits.keys().collect::<Vec<_>>(), ["Main.ino", "pins.h", "steps.cpp"]);
    assert_eq!(lab.after("Main.ino", &edits["Main.ino"]), SKETCH.replace("blinked", "times"));
    assert_eq!(lab.after("steps.cpp", &edits["steps.cpp"]), STEPS.replace("blinked", "times"));
    for (piece, name) in
        [("arm.att|ach", "add"), ("digital|Write", "put"), ("Seri|al", "Port"), ("bl|ink(LED", "class")]
    {
        let Answer::Failed(why) = lab.ask("Main.ino", piece, Ask::Rename(name.into())) else { panic!("{piece}") };
        assert!(!why.is_empty());
    }

    // Layout, with the line ends of the file.
    lab.write("Main.ino", "void setup(){\r\nif(1){\r\ndelay( 1 );}}\r\nvoid loop(){}\r\n");
    let Answer::Edits(edits) = lab.ask("Main.ino", "|void", Ask::Format { width: 4, tabs: false }) else {
        panic!()
    };
    let expected = "void setup() {\r\n    if (1) {\r\n        delay(1);\r\n    }\r\n}\r\nvoid loop() {}\r\n";
    assert_eq!(lab.after("Main.ino", &edits["Main.ino"]), expected);
    let Answer::Edits(edits) = lab.ask("Main.ino", "|void", Ask::Format { width: 4, tabs: true }) else {
        panic!()
    };
    assert_eq!(lab.after("Main.ino", &edits["Main.ino"]), expected.replace("    ", "\t"));

    // Other kinds of files.
    for (file, text) in [
        ("pins.h", "#pragma once\nint pins = A0;\nint x = y;\n"),
        ("steps.cpp", "int a = B;\n"),
        ("plain.c", "int class = new;\n"),
    ] {
        lab.project.shown = Some(file.into());
        lab.show();
        assert_eq!(lab.check(file), [""; 0], "{file}");
        lab.write(file, text);
        assert_eq!(lab.check(file).len(), 1, "{file}");
        lab.write(file, "");
    }
    lab.project.shown = Some("libraries/Servo/Servo.h".into());
    lab.show();
    assert_eq!(lab.check("libraries/Servo/Servo.h"), [""; 0]);
    let Answer::Hover(Some(found)) = lab.ask("libraries/Servo/Servo.h", "wr|ite", Ask::Hover) else { panic!() };
    assert!(found.contains("void write(int angle)"), "{found}");
}

#[test]
#[ignore = "simulator code: uses the compiler and clangd"]
fn the_code_helper_finds_its_way_on_avr() {
    finds_its_way("uno");
}

#[test]
#[ignore = "simulator code: uses the compiler and clangd"]
fn the_code_helper_finds_its_way_on_esp32() {
    finds_its_way("esp32");
}

#[test]
#[ignore = "simulator code: uses the compiler and clangd"]
fn the_code_helper_finds_its_way_on_esp8266() {
    finds_its_way("nodemcu");
}

/// Sketches that build have no errors here either.
#[test]
#[ignore = "simulator code: uses the compiler and clangd"]
fn good_sketches_have_no_errors_on_any_board() {
    let avr = "#include <EEPROM.h>\n#include <SPI.h>\n#include <SoftwareSerial.h>\n#include <Wire.h>\n#include <avr/sleep.h>\n
SoftwareSerial port(8, 9);\nconst char text[] PROGMEM = \"µ\";\nvolatile byte ticks;\nISR(WDT_vect) { ticks++; }\n
void setup() { Wire.begin(); SPI.begin(); port.begin(9600); Serial.println(F(\"hi\")); attachInterrupt(digitalPinToInterrupt(2), wake, FALLING);
  Serial.println((const __FlashStringHelper *)text); byte small[] = {EEPROM.read(0), analogRead(A0) >> 2}; Serial.write(small, 2); }
void loop() { set_sleep_mode(SLEEP_MODE_PWR_DOWN); asm volatile(\"nop\"); PORTB |= _BV(5); }\nvoid wake() { }\n";
    let esp = "#include <HTTPClient.h>\n#include <Preferences.h>\n#include <SPI.h>\n#include <WebServer.h>\n#include <WiFi.h>\n#include <Wire.h>\n
WebServer server(80);\nhw_timer_t *timer;\nvolatile int ticks;\nvoid IRAM_ATTR tick() { ticks = ticks + 1; }\n
void setup() { Serial.begin(115200); WiFi.begin(\"a\", \"b\"); server.on(\"/\", [] { server.send(200, \"text/plain\", page()); }); server.begin();
  xTaskCreate(work, \"work\", 2048, nullptr, 1, nullptr); timer = timerBegin(1000000); timerAttachInterrupt(timer, &tick); ledcAttach(4, 5000, 8); }
void loop() { server.handleClient(); Serial.printf(\"%d\\n\", ticks); ESP.restart(); }
String page() { return String(millis()); }\nvoid work(void *) { for (;;) vTaskDelay(pdMS_TO_TICKS(10)); }\n";
    let esp8266 = "#include <EEPROM.h>\n#include <ESP8266HTTPClient.h>\n#include <ESP8266WebServer.h>\n#include <ESP8266WiFi.h>
#include <LittleFS.h>\n#include <SPI.h>\n#include <SoftwareSerial.h>\n#include <Ticker.h>\n#include <Wire.h>\n
ESP8266WebServer server(80);\nSoftwareSerial port(12, 13);\nTicker timer;\nconst char text[] PROGMEM = \"µ\";\nvolatile int ticks;\nvoid IRAM_ATTR tick() { ticks = ticks + 1; }\n
void setup() { Serial.begin(115200); Serial.println(F(\"hi\")); WiFi.mode(WIFI_STA); WiFi.begin(\"a\", \"b\"); LittleFS.begin(); Wire.begin(4, 5); SPI.begin(); EEPROM.begin(16);
  server.on(\"/\", [] { server.send(200, \"text/plain\", page()); }); server.begin(); timer.attach(1, [] { ticks = 0; }); attachInterrupt(digitalPinToInterrupt(14), tick, FALLING); }
void loop() { server.handleClient(); Serial.printf_P(PSTR(\"%d %u\\n\"), analogRead(A0), ESP.getFreeHeap()); port.println(FPSTR(text)); yield(); ESP.restart(); }
String page() { return String(millis()); }\n";
    let fixtures = |folder: &str| {
        let all = std::fs::read_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join(folder)).unwrap();
        all.map(|item| item.unwrap().path())
            .filter(|path| path.extension().is_some_and(|e| e == "ino"))
            .collect::<Vec<_>>()
    };
    let fixtures: Vec<PathBuf> = [fixtures("fixtures"), fixtures("fixtures/bench")].concat();
    let fixtures = &fixtures;
    std::thread::scope(|scope| {
        for lane in 0..3 {
            scope.spawn(move || {
                for board in crate::boards::fixed().skip(lane).step_by(3) {
                    let own = match board.family() {
                        Family::Avr => avr,
                        Family::Esp32 => esp,
                        Family::Esp8266 => esp8266,
                        Family::Added => unreachable!(),
                    };
                    let mut lab = real(board.id, &[("Main.ino", own)]);
                    lab.show();
                    assert_eq!(lab.check("Main.ino"), [""; 0], "{}", board.id);
                    for path in fixtures {
                        let name = path.file_stem().unwrap().to_str().unwrap();
                        let fits = match name {
                            _ if name.contains("esp32s3") => "esp32s3",
                            _ if name.contains("esp8266") => "nodemcu",
                            _ if name.contains("esp") => "esp32",
                            "avr-light" | "mega-upload" => "mega",
                            _ => "uno",
                        };
                        if board.id == fits {
                            lab.write("Main.ino", &std::fs::read_to_string(path).unwrap());
                            assert_eq!(lab.check("Main.ino"), [""; 0], "{name}");
                        }
                    }
                }
            });
        }
    });
}

/// Compilers of other makers know options that clangd does not.
#[test]
#[ignore = "host: a SIFLUX_TOOLS with clangd and the added boards in SIFLUX_BOARD"]
fn good_sketches_have_no_errors_on_added_boards() {
    crate::boards::added::load(Path::new(&std::env::var_os("SIFLUX_TOOLS").unwrap()));
    let sketch = "#include <SPI.h>\n#include <Wire.h>\nvolatile int ticks;
void setup() { Serial.begin(9600); Wire.begin(); SPI.begin(); attachInterrupt(digitalPinToInterrupt(2), wake, FALLING); }
void loop() { Serial.println(F(\"µ\")); Serial.println(analogRead(A0)); }\nvoid wake() { ticks = ticks + 1; }\n";
    for board in std::env::var("SIFLUX_BOARD").unwrap().split(' ') {
        let mut lab = real(board, &[("Main.ino", sketch)]);
        lab.show();
        assert_eq!(lab.check("Main.ino"), [""; 0], "{board}");
        lab.write("Main.ino", &sketch.replace("ticks + 1", "tocks + 1"));
        assert_eq!(lab.check("Main.ino").len(), 1, "{board}");
    }
}
