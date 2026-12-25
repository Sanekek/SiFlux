use super::*;
use crate::{
    libraries::{archive, item},
    tests::{Alone, Fixture, desktop, dialog_click, dialog_labels, frame, key},
};
use embedded_lab::desktop::{Board, all_boards};
use ring::digest;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    fs,
    io::{Read, Write},
    net::{Ipv4Addr, TcpListener, TcpStream},
    path::Path,
    sync::Mutex,
    thread,
    time::Instant,
};

/// A web server with these files, for as long as it exists.
pub(super) struct Web {
    pub port: u16,
    files: Arc<Mutex<HashMap<String, Vec<u8>>>>,
    asked: Arc<Mutex<Vec<String>>>,
    task: Option<thread::JoinHandle<()>>,
}

impl Web {
    pub fn new() -> Self {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let (files, asked) = <(Arc<Mutex<HashMap<String, Vec<u8>>>>, Arc<Mutex<Vec<String>>>)>::default();
        let (known, log) = (files.clone(), asked.clone());
        let task = thread::spawn(move || {
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                let mut request = [0; 4096];
                let n = stream.read(&mut request).unwrap();
                let text = String::from_utf8_lossy(&request[..n]);
                let Some(path) = text.split(' ').nth(1).map(str::to_owned) else { return };
                let reply = match known.lock().unwrap().get(&path) {
                    Some(body) if body.starts_with(b"https://") => {
                        [b"HTTP/1.1 302 Found\r\nLocation: ", &body[..], b"\r\nContent-Length: 0\r\n\r\n"].concat()
                    }
                    Some(body) => {
                        [format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n", body.len()).as_bytes(), body]
                            .concat()
                    }
                    None => b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n".to_vec(),
                };
                log.lock().unwrap().push(path);
                let _ = stream.write_all(&reply);
            }
        });
        Self { port, files, asked, task: Some(task) }
    }

    pub fn url(&self, path: &str) -> String {
        format!("https://127.0.0.1:{}/{path}", self.port)
    }

    pub fn put(&self, path: &str, body: &[u8]) {
        self.files.lock().unwrap().insert(format!("/{path}"), body.to_vec());
    }

    pub fn asked(&self) -> Vec<String> {
        std::mem::take(&mut self.asked.lock().unwrap())
    }

    /// Serves an archive and describes it as a list does.
    pub fn archive(&self, name: &str, items: &[(&str, &str)]) -> Value {
        let items: Vec<_> = items.iter().map(|(name, text)| item(name, text)).collect();
        let bytes = archive(&items, "");
        self.put(name, &bytes);
        let sum: String =
            digest::digest(&digest::SHA256, &bytes).as_ref().iter().map(|b| format!("{b:02X}")).collect();
        json!({"url":self.url(name),"archiveFileName":name,"checksum":format!("SHA-256:{sum}"),"size":bytes.len().to_string()})
    }
}

impl Drop for Web {
    fn drop(&mut self) {
        // An empty request ends it.
        drop(TcpStream::connect((Ipv4Addr::LOCALHOST, self.port)));
        self.task.take().unwrap().join().unwrap();
    }
}

pub(super) fn merged(mut one: Value, more: Value) -> Value {
    one.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
    one
}

pub(super) fn boards_txt(names: &[&str]) -> String {
    names.iter().enumerate().map(|(n, name)| format!("b{n}.name={name}\nb{n}.build.core=own\n")).collect()
}

/// A platform with one tool, as `maker:avr` in a list.
pub(super) fn platform(web: &Web, version: &str, boards: &[&str]) -> Value {
    let name = format!("core-{version}.zip");
    let files = web.archive(&name, &[("core/boards.txt", &boards_txt(boards)), ("core/platform.txt", "name=x\n")]);
    let names: Vec<_> = boards.iter().map(|name| json!({ "name": name })).collect();
    merged(
        files,
        json!({"name":"Maker Boards","architecture":"avr","version":version,"boards":names,
        "toolsDependencies":[{"packager":"maker","name":"gcc","version":"7"}]}),
    )
}

pub(super) fn tool(web: &Web) -> Value {
    let files = web.archive("gcc.zip", &[("gcc/bin/gcc", "run"), ("__MACOSX/x", "")]);
    json!({"name":"gcc","version":"7","systems":[merged(files, json!({"host":"all"}))]})
}

pub(super) fn index(platforms: Vec<Value>, tools: Vec<Value>) -> Vec<u8> {
    json!({"packages":[{"name":"maker","maintainer":"The Maker","platforms":platforms,"tools":tools}]})
        .to_string()
        .into_bytes()
}

pub(super) fn tool_folder(fixture: &Fixture) -> PathBuf {
    let root = fixture.install_tools();
    let builtin = root.join("data/packages/builtin/tools");
    fs::create_dir_all(&builtin).unwrap();
    fs::write(builtin.join("ctags"), "ctags").unwrap();
    root
}

fn window(app: &mut App) -> &mut Window {
    match &mut app.dialog {
        Some(Dialog::MoreBoards(window)) => window,
        _ => panic!("the window is closed"),
    }
}

/// Frames until nothing works in the background.
fn settled(app: &mut App, ctx: &Context) -> String {
    let end = Instant::now() + Duration::from_secs(10);
    loop {
        let text = dialog_labels(app, ctx);
        if window(app).loading.is_none() && window(app).job.is_none() {
            return dialog_labels(app, ctx);
        }
        assert!(Instant::now() < end, "{text}");
        thread::sleep(Duration::from_millis(2));
    }
}

fn paste(app: &mut App, ctx: &Context, text: &str) {
    window(app).query.clear();
    window(app).focus = true;
    dialog_labels(app, ctx);
    frame(app, ctx, vec![Event::Paste(text.into())]);
}

#[test]
fn boards_come_from_a_link_once_the_user_trusts_it() {
    let _alone = Alone::new();
    let (fixture, mut app, ctx) = desktop();
    let root = tool_folder(&fixture);
    let web = Web::new();
    web.put(
        "list.json",
        &index(
            vec![platform(&web, "1.0.0", &["Old one"]), platform(&web, "2.0.0", &["First µ", "Second"])],
            vec![tool(&web)],
        ),
    );
    // The place of a list may move.
    web.put("start", web.url("list.json").as_bytes());

    open(&mut app, &ctx);
    let text = settled(&mut app, &ctx);
    assert!(
        text.contains("Get Arduino’s list") && !text.contains("Open link") && web.asked().is_empty(),
        "{text}"
    );
    paste(&mut app, &ctx, &web.url("missing"));
    dialog_click(&mut app, &ctx, "Open link");
    assert!(settled(&mut app, &ctx).contains("status 404"));
    paste(&mut app, &ctx, &web.url("start"));
    frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::NONE)]);
    let text = settled(&mut app, &ctx);
    for shown in ["Maker Boards", "by The Maker", "2.0.0", "Boards · 2", "First µ", "Downloads"] {
        assert!(text.contains(shown), "{shown}: {text}");
    }
    assert_eq!(web.asked(), ["/missing", "/start", "/list.json"]);

    // Nothing downloads before the user said yes.
    dialog_click(&mut app, &ctx, "Add boards");
    let text = dialog_labels(&mut app, &ctx);
    assert!(text.contains("Do you trust this link?") && text.contains("with all your rights"), "{text}");
    assert!(text.contains(&web.url("start")) && window(&mut app).job.is_none());
    dialog_click(&mut app, &ctx, "Back");
    assert!(!window(&mut app).trusted(&web.url("start")));
    let choice = window(&mut app).choice().unwrap();
    let lists = window(&mut app).lists.clone();
    let mut job = install::add(&root, choice, lists).unwrap();
    let error = loop {
        match job.poll() {
            Ok(done) => assert!(!done),
            Err(e) => break e.to_string(),
        }
    };
    assert!(error.contains("Allow the link") && web.asked().is_empty(), "{error}");
    dialog_click(&mut app, &ctx, "Add boards");
    dialog_click(&mut app, &ctx, "Trust and add");
    let text = settled(&mut app, &ctx);
    assert!(text.contains("Added. Choose one of these boards now."), "{text}");
    assert!(text.contains("Choose a board…") && !text.contains("Add boards"), "{text}");
    assert_eq!(web.asked(), ["/core-2.0.0.zip", "/gcc.zip"]);
    assert_eq!(all_boards().filter(|board| board.id.starts_with("maker:avr:")).count(), 2);

    // The other version needs no new answer, and a project for a board follows.
    let board: Board = "maker:avr:b0".parse().unwrap();
    assert_eq!(board.name, "First µ");
    app.dialog = None;
    app.select_board(board).unwrap();
    open(&mut app, &ctx);
    settled(&mut app, &ctx);
    window(&mut app).release = 1;
    dialog_click(&mut app, &ctx, "Change version");
    let text = settled(&mut app, &ctx);
    assert!(text.contains("Old one") && app.board().name == "Old one", "{text}");
    dialog_click(&mut app, &ctx, "Remove…");
    assert!(dialog_labels(&mut app, &ctx).contains("Your projects stay"));
    dialog_click(&mut app, &ctx, "Remove");
    let text = settled(&mut app, &ctx);
    assert!(text.contains("Removed.") && text.contains("Add boards"), "{text}");
    assert_eq!((app.board().to_string().as_str(), app.board().processor), ("maker:avr:b0", "(not installed)"));
    let names: Vec<_> = fs::read_dir(&root).unwrap().map(|item| item.unwrap().file_name()).collect();
    assert!(
        names.iter().all(|name| !name.to_string_lossy().starts_with("added+") && name != stage::STAGE),
        "{names:?}"
    );

    dialog_click(&mut app, &ctx, "Forget link");
    assert!(settled(&mut app, &ctx).contains("Get Arduino’s list"));
    assert!(Store::new(&root).open().links.is_empty());
}

#[test]
fn the_search_finds_boards_makers_and_links() {
    let _alone = Alone::new();
    let (fixture, mut app, ctx) = desktop();
    let root = tool_folder(&fixture);
    let web = Web::new();
    for (path, boards) in [("a.json", ["Rover", "Buggy"]), ("b.json", ["Plane", "Drone"])] {
        web.put(path, &index(vec![platform(&web, path, &boards)], vec![tool(&web)]));
        let address = Address::parse(&web.url(path)).unwrap();
        Store::new(&root).fetch_link(&address, &net::Transfer::default()).unwrap();
    }
    // Something that nobody can use stays visible, so that it can go.
    fs::create_dir(root.join("added+broken+avr")).unwrap();
    open(&mut app, &ctx);
    settled(&mut app, &ctx);
    let mut found = |query: &str| -> Vec<String> {
        let window = window(&mut app);
        window.query = query.into();
        window.search();
        window.found.iter().map(|&at| window.rows[at].source.clone()).collect()
    };
    let [a, b] = ["a.json", "b.json"].map(|path| web.url(path));
    assert_eq!(found(""), ["", &a, &b]);
    assert_eq!(found("the MAKER drone"), [&*b]);
    assert_eq!(found(&a), [&*a]);
    assert_eq!(found("rover plane"), [""; 0]);
    assert_eq!(found("broken"), [""]);
    let text = dialog_labels(&mut app, &ctx);
    assert!(
        text.contains("Needs attention") && text.contains("Remove…") && !text.contains("Add boards"),
        "{text}"
    );
    dialog_click(&mut app, &ctx, "Remove…");
    dialog_click(&mut app, &ctx, "Remove");
    settled(&mut app, &ctx);
    assert!(!root.join("added+broken+avr").exists());
}

#[test]
fn the_same_boards_from_another_link_say_what_they_replace() {
    let _alone = Alone::new();
    let (fixture, mut app, ctx) = desktop();
    let root = tool_folder(&fixture);
    let web = Web::new();
    let store = Store::new(&root);
    for (path, version) in [("a.json", "1.0.0"), ("b.json", "2.0.0")] {
        web.put(path, &index(vec![platform(&web, version, &["Rover"])], vec![tool(&web)]));
        let address = Address::parse(&web.url(path)).unwrap();
        store.fetch_link(&address, &net::Transfer::default()).unwrap();
        store.trust(&address.url()).unwrap();
    }
    open(&mut app, &ctx);
    settled(&mut app, &ctx);
    paste(&mut app, &ctx, &web.url("a.json"));
    dialog_click(&mut app, &ctx, "Add boards");
    settled(&mut app, &ctx);
    paste(&mut app, &ctx, &web.url("b.json"));
    let text = dialog_labels(&mut app, &ctx);
    let replaces = format!("This replaces version 1.0.0 of the same boards from {}.", web.url("a.json"));
    assert!(text.contains(&replaces) && !text.contains("Add boards"), "{text}");
    dialog_click(&mut app, &ctx, "Replace boards");
    assert!(settled(&mut app, &ctx).contains("Added."));
    let sources: Vec<_> = added::load(&root).iter().map(|one| one.platform.unwrap().source.clone()).collect();
    assert_eq!(sources, [web.url("b.json")]);

    // Another window removes them. This one notices once it looks again.
    app.select_board("maker:avr:b0".parse().unwrap()).unwrap();
    fs::remove_dir_all(root.join("added+maker+avr")).unwrap();
    assert!(app.board().platform().is_some());
    open(&mut app, &ctx);
    assert!(app.board().platform().is_none());

    // A list that cannot be read still has its link here.
    for file in fs::read_dir(root.join("board-lists")).unwrap().map(|file| file.unwrap().path()) {
        if !file.ends_with("links.json") {
            fs::write(file, "{").unwrap();
        }
    }
    open(&mut app, &ctx);
    let text = settled(&mut app, &ctx);
    for shown in ["Get this list again", "SiFlux cannot read its copy", "Get Arduino’s list", "Forget link"] {
        assert!(text.contains(shown), "{shown}: {text}");
    }
    dialog_click(&mut app, &ctx, "Forget link");
    assert_eq!(store.open().links.len(), 1);
}

#[test]
fn a_link_is_told_from_a_search() {
    for yes in ["https://example.com/a.json", " example.com/x/index.json ", "HTTPS://example.com/a?b=c"] {
        assert!(link(yes).is_some(), "{yes}");
    }
    for no in [
        "",
        "pico w",
        "rp2040",
        "http://example.com/a.json",
        "ftp://example.com/a",
        "a/b",
        "nano 33 a/b.c",
        "file:///a.b",
    ] {
        assert!(link(no).is_none(), "{no}");
    }
}

#[test]
fn without_a_compiler_the_window_leads_to_it() {
    let _alone = Alone::new();
    let (fixture, mut app, ctx) = desktop();
    let root = fixture.install_tools();
    fs::remove_file(root.join("ready")).unwrap();
    open(&mut app, &ctx);
    let text = dialog_labels(&mut app, &ctx);
    assert!(text.contains("Install the Arduino compiler first"), "{text}");
    dialog_click(&mut app, &ctx, "Compiler setup");
    assert!(matches!(app.dialog, Some(Dialog::Setup(_))));
}

fn wait(mut job: stage::Job<String>) -> Result<(), String> {
    let mut last = String::new();
    loop {
        let message = job.message();
        if message != last {
            eprintln!("{message}");
            last = message;
        }
        match job.poll() {
            Ok(false) => thread::sleep(Duration::from_millis(20)),
            Ok(true) => return Ok(()),
            Err(e) => return Err(e.to_string()),
        }
    }
}

/// Another link and board can come from `SIFLUX_LINK` and `SIFLUX_BOARD`.
#[test]
#[ignore = "network: adds boards from links to a SIFLUX_TOOLS that has the compiler, and builds for them"]
fn adds_boards_from_the_web() {
    let root =
        PathBuf::from(std::env::var_os("SIFLUX_TOOLS").expect("set SIFLUX_TOOLS to a folder with the compiler"));
    let mini = "https://mcudude.github.io/MiniCore/package_MCUdude_MiniCore_index.json";
    let spark = "https://raw.githubusercontent.com/sparkfun/Arduino_Boards/main/IDE_Board_Manager/package_sparkfun_index.json";
    let own = std::env::var("SIFLUX_LINK").ok().zip(std::env::var("SIFLUX_BOARD").ok());
    // The second one uses the core of Arduino, whose list comes by itself.
    let all = own.map_or_else(
        || vec![(mini.into(), "MiniCore:avr:328".into()), (spark.into(), "SparkFun:avr:promicro".into())],
        |own| vec![own],
    );
    for (link, board) in all {
        let store = Store::new(&root);
        let (mut names, transfer) = (board.split(':'), net::Transfer::default());
        let (packager, architecture) = (names.next().unwrap(), names.next().unwrap());
        let (source, list) = if link == SIGNED {
            (SIGNED.into(), store.fetch_arduino(&store.open(), &transfer).unwrap().arduino.unwrap())
        } else {
            let address = Address::parse(&link).unwrap();
            let list = store.fetch_link(&address, &transfer).unwrap();
            store.trust(&address.url()).unwrap();
            (address.url(), list)
        };
        let offer = list.offer(packager, architecture).unwrap().clone();
        eprintln!("{} {}", offer.newest().name, offer.newest().version);
        let started = Instant::now();
        wait(install::add(&root, Choice { source, list, offer, release: 0 }, store.open()).unwrap()).unwrap();
        eprintln!("Added in {:.0?}", started.elapsed());
        added::load(&root);
        build(&root, &board);
    }
}

fn build(root: &Path, board: &str) {
    let op = embedded_lab::desktop::Operation::default();
    let source = "void setup(){pinMode(2,OUTPUT);Serial.begin(9600);}\nvoid loop(){digitalWrite(2,HIGH);delay(9);Serial.println(1);}\n";
    let sketch = json!({"board":board,"source":source,"tabs":{},"simulate":false});
    let started = Instant::now();
    let result = op.run_with_tools(sketch.to_string().as_bytes(), Some(root));
    let kinds: Vec<_> =
        op.take_program().into_iter().map(|file| format!("{} {}", file.kind, file.bytes.len())).collect();
    eprintln!("{board}: {kinds:?} in {:.0?}", started.elapsed());
    assert!(result.get("error").is_none() && !kinds.is_empty(), "{result:#}");
    // SiFlux can upload what it built, or says from the start that it cannot.
    assert!(result.get("firmware_error").is_none(), "{result:#}");
    assert_eq!(result["firmware"].is_object(), board.parse::<embedded_lab::desktop::Board>().unwrap().uploads());
}
