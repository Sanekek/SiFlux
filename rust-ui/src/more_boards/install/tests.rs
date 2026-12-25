use super::{
    super::tests::{Web, boards_txt, index, merged, platform, tool, tool_folder},
    *,
};
use crate::{http::Address, tests::Fixture};
use serde_json::{Value, json};
use std::path::PathBuf;

struct Lab {
    web: Web,
    root: PathBuf,
    _fixture: Fixture,
}

impl Lab {
    fn new() -> Self {
        let fixture = Fixture::new();
        Self { web: Web::new(), root: tool_folder(&fixture), _fixture: fixture }
    }

    /// Installs the newest version of `maker:avr` from a list that the user trusts.
    fn install(
        &self,
        platforms: Vec<Value>,
        tools: Vec<Value>,
        arduino: Option<&[u8]>,
        shared: &Shared,
    ) -> Result<()> {
        self.web.put("list.json", &index(platforms, tools));
        let store = Store::new(&self.root);
        let address = Address::parse(&self.web.url("list.json")).unwrap();
        let list = store.fetch_link(&address, &Default::default())?;
        store.trust(&address.url())?;
        let offer = list.offer("maker", "avr").ok_or("no offer")?.clone();
        let mut lists = store.open();
        lists.arduino = Some(Arc::new(arduino.map_or_else(|| Ok(List::default()), List::read)?));
        self.web.asked();
        let choice = Choice { source: address.url(), list, offer, release: 0 };
        choice.size(lists.arduino.as_deref())?;
        install(&self.root, &choice, lists, shared)
    }

    fn names(&self) -> Vec<String> {
        names(&self.root)
    }
}

fn names(folder: &Path) -> Vec<String> {
    let mut names: Vec<_> =
        fs::read_dir(folder).unwrap().map(|item| item.unwrap().file_name().into_string().unwrap()).collect();
    names.sort();
    names
}

const FOLDER: &str = "added+maker+avr";

#[test]
fn boards_and_their_tools_get_a_folder_of_their_own() {
    let lab = Lab::new();
    let shared = Shared::default();
    lab.install(vec![platform(&lab.web, "1.0.0", &["One"])], vec![tool(&lab.web)], None, &shared).unwrap();
    let folder = lab.root.join(FOLDER);
    assert_eq!(names(&folder), ["added.json", "data"]);
    let packages = folder.join("data/packages");
    assert_eq!(names(&packages), ["builtin", "maker"]);
    // The folder around everything in an archive is gone, and so are the notes of macOS.
    assert_eq!(names(&packages.join("maker/hardware/avr/1.0.0")), ["boards.txt", "platform.txt"]);
    assert_eq!(names(&packages.join("maker/tools/gcc/7")), ["bin"]);
    assert_eq!(fs::read(folder.join("data/package_index.json")).unwrap(), br#"{"packages":[]}"#);
    assert_eq!(shared.transfer.received.load(Ordering::Relaxed), shared.size.load(Ordering::Relaxed));

    // A newer version takes the place of the old one, but only once it is complete.
    let next = |boards: &[&str]| vec![platform(&lab.web, "2.0.0", boards)];
    let error = lab.install(next(&[]), vec![tool(&lab.web)], None, &shared).unwrap_err().to_string();
    assert!(error.contains("no boards"), "{error}");
    assert_eq!(names(&packages.join("maker/hardware/avr")), ["1.0.0"]);
    lab.install(next(&["Two"]), vec![tool(&lab.web)], None, &shared).unwrap();
    assert_eq!(names(&packages.join("maker/hardware/avr")), ["2.0.0"]);
    let clean = || lab.names().iter().all(|name| !name.starts_with(".siflux"));
    assert!(clean(), "{:?}", lab.names());

    // SiFlux can end before the new version has its place. Then the old one comes back.
    let old = lab.root.join(format!(".siflux-old+{FOLDER}"));
    fs::rename(&folder, &old).unwrap();
    fs::create_dir(lab.root.join(stage::STAGE)).unwrap();
    lab.install(next(&[]), vec![tool(&lab.web)], None, &shared).unwrap_err();
    assert!(clean() && names(&packages.join("maker/hardware/avr")) == ["2.0.0"]);
    // Or it can end before the old one is gone.
    fs::create_dir(&old).unwrap();
    lab.install(next(&[]), vec![tool(&lab.web)], None, &shared).unwrap_err();
    assert!(clean() && names(&packages.join("maker/hardware/avr")) == ["2.0.0"]);
}

#[test]
fn a_failed_installation_leaves_nothing() {
    let lab = Lab::new();
    let core = || platform(&lab.web, "1.0.0", &["One"]);
    let mut before = lab.names();
    before.push("board-lists".into());
    before.sort();
    let fails = |platforms: Vec<Value>, tools: Vec<Value>, shared: &Shared| {
        let error = lab.install(platforms, tools, None, shared).unwrap_err().to_string();
        assert_eq!(lab.names(), before, "{error}");
        error
    };
    let good = Shared::default();
    let error = fails(vec![core()], vec![], &good);
    assert!(error.contains("need gcc 7 from maker") && error.contains("in no list"), "{error}");
    let mut elsewhere = tool(&lab.web);
    elsewhere["systems"][0]["host"] = "sparc-sun-solaris".into();
    assert!(fails(vec![core()], vec![elsewhere], &good).contains("no gcc for this kind of computer"));
    assert!(lab.web.asked().is_empty(), "nothing downloads that cannot work");

    let mut wrong = core();
    wrong["checksum"] = format!("MD5:{}", "0".repeat(32)).into();
    assert!(fails(vec![wrong], vec![tool(&lab.web)], &good).contains("not the file that SiFlux expects"));
    let mut gone = tool(&lab.web);
    gone["systems"][0]["url"] = lab.web.url("gone.zip").into();
    assert!(fails(vec![core()], vec![gone], &good).contains("status 404"));
    let outside = merged(core(), lab.web.archive("evil.zip", &[("core/../../x", "")]));
    assert!(fails(vec![outside], vec![tool(&lab.web)], &good).contains("Unsafe path"));
    let stopped = Shared::default();
    stopped.cancel();
    assert_eq!(fails(vec![core()], vec![tool(&lab.web)], &stopped), "Stopped");
    let dir = platform::Dir::open(&lab.root).unwrap();
    let lock = dir.try_lock().unwrap();
    let error = lab.install(vec![core()], vec![tool(&lab.web)], None, &good).unwrap_err().to_string();
    assert!(error.contains("in use"), "{error}");
    // Windows shows the lock as a file while it is held.
    drop((lock, dir));
    assert_eq!(lab.names(), before);
}

#[test]
fn boards_can_use_the_core_of_someone_else() {
    let lab = Lab::new();
    let text = boards_txt(&["One"]).replace("=own", "=arduino:arduino");
    let files = lab.web.archive("borrow.zip", &[("core/boards.txt", &text)]);
    let borrower = || merged(platform(&lab.web, "1.0.0", &["One"]), files.clone());
    let shared = Shared::default();
    let error = lab.install(vec![borrower()], vec![tool(&lab.web)], None, &shared).unwrap_err().to_string();
    assert!(error.contains("use files from arduino") && !lab.root.join(FOLDER).exists(), "{error}");

    let version = |version: &str| {
        let files =
            lab.web.archive(&format!("arduino-{version}.zip"), &[("avr/boards.txt", ""), ("avr/cores/x.h", "")]);
        merged(
            files,
            json!({"name":"Arduino AVR","architecture":"avr","version":version,"boards":[],
            "toolsDependencies":[{"packager":"maker","name":"gcc","version":"7"},{"packager":"arduino","name":"avrdude","version":"8"}]}),
        )
    };
    let programmer = json!({"name":"avrdude","version":"8","systems":[merged(lab.web.archive("avrdude.zip", &[("avrdude", "run")]), json!({"host":"all"}))]});
    let arduino = json!({"packages":[{"name":"arduino","platforms":[version("1.8.7"), version("1.8.8")],"tools":[programmer]}]}).to_string();
    let shared = Shared::default();
    lab.install(vec![borrower()], vec![tool(&lab.web)], Some(arduino.as_bytes()), &shared).unwrap();
    assert_eq!(
        lab.web.asked(),
        ["/borrow.zip", "/gcc.zip", "/arduino-1.8.8.zip", "/avrdude.zip"],
        "each tool once"
    );
    let packages = lab.root.join(FOLDER).join("data/packages");
    assert!(packages.join("arduino/hardware/avr/1.8.8/cores/x.h").is_file());
    // This archive has no folder around its file.
    assert!(packages.join("arduino/tools/avrdude/8/avrdude").is_file());
    assert_eq!(shared.transfer.received.load(Ordering::Relaxed), shared.size.load(Ordering::Relaxed));
}
