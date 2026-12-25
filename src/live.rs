use crate::{
    Result, Trace,
    platform::{self, Dir, check_unlinked, create_dir},
    process,
};
mod added;
mod avr;
mod clock;
mod cores;
pub mod debug;
mod devices;
pub mod display;
mod i2c;
pub mod lcd;
pub mod matrix;
pub mod oled;
use clock::Target;

pub(crate) const NO_SIMULATOR: &str = "SiFlux has no simulator for this board. Use Build.";

/// Whether SiFlux has a simulator for a board.
pub fn can_simulate(board: &str) -> bool {
    boards::find(board).is_some_and(|found| match found.family() {
        Family::Avr => Target::for_profile(board).is_some(),
        Family::Esp32 => esp32::qemu::machine(board).is_some(),
        Family::Esp8266 | Family::Added => false,
    })
}

/// Whether SiFlux can check a sketch for a board, with or without wiring.
pub fn can_check(board: &str, wired: bool) -> bool {
    can_simulate(board) && (wired || check_pin(board).is_some())
}

/// The pin that the check of a sketch without wiring watches, if the board has it.
pub fn check_pin(board: &str) -> Option<&'static str> {
    match boards::find(board)?.family() {
        Family::Avr => Target::for_profile(board).map(|_| "D13"),
        // On most boards the 13 of a sketch is this one.
        Family::Esp32 => (crate::design::board_pin(board, "13")? == "GPIO13").then_some("GPIO13"),
        Family::Esp8266 | Family::Added => None,
    }
}
use ring::{
    digest,
    rand::{SecureRandom, SystemRandom},
};
use serde_json::{Value, json};
use std::{
    env, fs,
    io::Read,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use crate::boards::{self, Board, Family, Header, Layout, Pins, UNO};

pub use added::ProgramFile;
pub(crate) mod esp32;
pub(crate) mod esp8266;
pub(crate) mod firmware;
pub(crate) mod history;
pub mod packages;

impl Layout {
    fn check_variant(self, root: &Path) -> Result<()> {
        // The common preflight also verifies standard, included by eightanaloginputs.
        let (variant, expected) = match self {
            Self::Standard => return Ok(()),
            Self::Eight => {
                ("eightanaloginputs", "f781478ed9f9507b6553e44dc90873103ea84e654528dc0e34901a32bfee3149")
            }
            Self::Mega => ("mega", "d563f983b968f8859b667bf586a6bea48de49c1a80621d40f1c60181b28cc8a3"),
            Self::Micro => {
                // The Micro header includes the Leonardo pin map.
                Self::Leonardo.check_variant(root)?;
                ("micro", "eb9aaa91e2a4131b0044f38ba29cdcc7160ab41c03ebbd7ba471226d83a566d0")
            }
            Self::Leonardo => ("leonardo", "449274743a34fc1a7601b9aa06035bc9f1f5d951b4c4bdc685b8bdfca2c41c1e"),
        };
        let path = root.join(CORE).join("variants").join(variant).join("pins_arduino.h");
        check_unlinked(&path)?;
        if sha(&read(&path, 512 * 1024)?) != expected {
            return Err(format!("unexpected AVR pin definition: {variant}").into());
        }
        Ok(())
    }
}
impl Board {
    fn args(self, properties: &[&str]) -> Vec<String> {
        let fqbn = self.fqbn();
        let mut args = vec!["compile", "--config-file", "local.yaml", "--jobs", "4", "--fqbn", &fqbn, "blink"];
        args.extend(properties.iter().flat_map(|property| ["--build-property", property]));
        args.into_iter().map(Into::into).collect()
    }
}
const CORE: &str = "data/packages/arduino/hardware/avr/1.8.8";
const OBJCOPY: &str = "data/packages/arduino/tools/avr-gcc/7.3.0-atmel3.6.1-arduino7/bin/avr-objcopy";

/// Arduino CLI 1.6.0 for this system.
const CLI_SHA256: &str = if cfg!(windows) {
    "dcdb8823469d2590fbc9690d704efeebb458077ee249dbaae10556140be1f4c2"
} else if cfg!(target_os = "macos") {
    "ba89f3c2bae9a2210f5c35ad67baaa9a8f027adc037f82788f641182c5787413"
} else {
    "5897b56f5eac106e60c902d6444f2923e918885aaeb119fc4b44ff9db5003ba8"
};

/// The programs that a build starts, without the `.exe` of Windows.
pub const PROGRAMS: [&str; 9] = [
    "arduino-cli",
    "data/packages/builtin/tools/dfu-discovery/0.1.2/dfu-discovery",
    "data/packages/builtin/tools/serial-discovery/1.5.2/serial-discovery",
    "data/packages/builtin/tools/mdns-discovery/1.1.0/mdns-discovery",
    "data/packages/builtin/tools/serial-monitor/0.15.0/serial-monitor",
    "data/packages/builtin/tools/ctags/5.8-arduino11/ctags",
    "data/packages/arduino/tools/avr-gcc/7.3.0-atmel3.6.1-arduino7/bin/avr-g++",
    "data/packages/arduino/tools/avr-gcc/7.3.0-atmel3.6.1-arduino7/bin/avr-gcc",
    OBJCOPY,
];

/// Says why this computer cannot build for the boards of a family.
pub fn check_host(family: Family) -> Result<()> {
    match family {
        Family::Avr => {}
        Family::Esp32 => {
            platform::linux_only("Building for ESP32 boards")?;
            platform::check_python()?;
        }
        // The tools for the other systems bring their own Python.
        Family::Esp8266 if cfg!(target_os = "linux") => platform::check_python()?,
        // The files of added boards say which systems they are for.
        Family::Esp8266 | Family::Added => {}
    }
    if cfg!(all(target_os = "linux", not(target_arch = "x86_64"))) {
        return Err("Building on Linux needs an x86-64 processor for now.".into());
    }
    Ok(())
}

pub(crate) fn sha(bytes: &[u8]) -> String {
    hex_digest(digest::digest(&digest::SHA256, bytes))
}

fn hex_digest(hash: digest::Digest) -> String {
    hash.as_ref().iter().map(|b| format!("{b:02x}")).collect()
}

pub(crate) fn read(path: &Path, max: u64) -> Result<Vec<u8>> {
    let f = platform::open_file(path)?;
    let mut bytes = Vec::new();
    f.take(max + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > max {
        return Err("oversize input".into());
    }
    Ok(bytes)
}

pub fn tool(root: &Path, name: &str) -> PathBuf {
    root.join(format!("{name}{}", env::consts::EXE_SUFFIX))
}

fn private_root() -> Result<PathBuf> {
    validate_root(PathBuf::from(
        env::var_os("SIFLUX_TOOLS").ok_or("Set SIFLUX_TOOLS to the folder that Tools → Compiler setup created")?,
    ))
}

fn validate_root(root: PathBuf) -> Result<PathBuf> {
    if !root.is_absolute() || root.components().any(|p| p == std::path::Component::ParentDir) {
        return Err("expected an absolute private tool directory".into());
    }
    check_unlinked(&root)?;
    if !Dir::open(&root)?.is_private()? {
        return Err("use an absolute private, owned tool directory without links".into());
    }
    Ok(root)
}

/// Where Arduino CLI finds the core and the compiler for a board.
pub(crate) fn data_root(root: &Path, board: Board) -> PathBuf {
    match board.pins {
        Pins::Added(_) => board.platform().map(|platform| root.join(platform.folder())),
        _ => packages::folder(board.family()).map(|folder| root.join(folder)),
    }
    .unwrap_or_else(|| root.to_owned())
}

/// Check the installed tools that a build for this board uses.
pub(crate) fn preflight(root: &Path, board: Board) -> Result<()> {
    check_compiler(root)?;
    match board.pins {
        Pins::Avr(layout) => layout.check_variant(root),
        Pins::Esp32(..) => esp32::preflight_esp(root, board),
        Pins::Esp8266(_) => esp8266::preflight(root, board),
        Pins::Added(_) => added::preflight(root, board),
    }
}

fn check_compiler(root: &Path) -> Result<()> {
    platform::check_tool_path(root)?;
    for name in PROGRAMS {
        let path = tool(root, name);
        if !path.is_file() {
            return Err(format!("missing tool: {name}").into());
        }
        check_unlinked(&path)?;
    }
    for tool in [
        "data/package_index.json",
        "data/library_index.json",
        &format!("{CORE}/platform.txt"),
        &format!("{CORE}/boards.txt"),
        &format!("{CORE}/variants/standard/pins_arduino.h"),
    ] {
        let path = root.join(tool);
        check_unlinked(&path)?;
        if !path.is_file() {
            return Err(format!("missing or linked tool input: {tool}").into());
        }
    }
    for (file, expected) in [
        ("platform.txt", "afc8745a57fcb6e88a818aebfdee241bf758c2f665cfd6541f00472809c5522a"),
        ("boards.txt", "e49283dc7a276291e24e91d04b883ea4e884ea2375ed80ede0d69cbf25d40a5d"),
        ("variants/standard/pins_arduino.h", "d313845f9916c1f21c8ba9848d40806f5caab52529ad510e81b3f15318441631"),
    ] {
        if sha(&read(&root.join(CORE).join(file), 512 * 1024)?) != expected {
            return Err(format!("unexpected Uno definition: {file}").into());
        }
    }
    for file in ["platform.local.txt", "boards.local.txt"] {
        if root.join(CORE).join(file).try_exists()? {
            return Err("unapproved recipe override".into());
        }
    }
    let mut cli = fs::File::open(tool(root, "arduino-cli"))?;
    if cli.metadata()?.len() > 128 * 1024 * 1024 {
        return Err("unexpected Arduino CLI size".into());
    }
    let mut hash = digest::Context::new(&digest::SHA256);
    let mut buf = [0; 65536];
    loop {
        let n = cli.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hash.update(&buf[..n]);
    }
    if hex_digest(hash.finish()) != CLI_SHA256 {
        return Err("unexpected Arduino CLI".into());
    }
    Ok(())
}

fn write_tabs(folder: &Path, tabs: &std::collections::BTreeMap<String, String>) -> Result<()> {
    for (name, text) in tabs {
        let path = folder.join(name);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(path, text)?;
    }
    Ok(())
}

fn save_tabs(
    dir: &Path,
    source: &[u8],
    tabs: &std::collections::BTreeMap<String, String>,
    libraries: &[crate::library::Source],
) -> Result<Value> {
    let mut hashes = json!({"blink.ino":sha(source)});
    let folder = dir.join("tabs");
    create_dir(&folder)?;
    write_tabs(&folder, tabs)?;
    for (name, text) in tabs {
        hashes[name] = json!(sha(text.as_bytes()));
    }
    // Library trees are recorded by digest only. Folders of the sketch are all below `src`.
    for library in libraries {
        hashes[format!("libraries/{}", library.dir)] = json!(crate::library::tree_sha(&library.files));
    }
    Ok(hashes)
}

fn write_json(dir: &Path, name: &str, value: &Value) -> Result<()> {
    let mut bytes = serde_json::to_vec_pretty(value)?;
    bytes.push(b'\n');
    fs::write(dir.join(name), bytes)?;
    Ok(())
}

pub struct Observation {
    pub summary: Value,
    pub trace: Trace,
    pub digests: Value,
}

/// What Arduino CLI made of a sketch.
struct Compiled {
    logs: [process::Log; 2],
    ms: u128,
    /// The folder with the program.
    build: PathBuf,
    core_reused: bool,
}

struct Build {
    board: Board,
    /// What differs from the normal build of a sketch.
    properties: &'static [&'static str],
    logs: [process::Log; 2],
    build_ms: u128,
    core_reused: bool,
    hex: Vec<u8>,
    flash: Vec<u8>,
    /// The program with its debug information, from a build for the debugger.
    elf: Option<Vec<u8>>,
}

pub(crate) fn set_build_progress(control: &process::Control, pct: u8, label: &str) {
    if let Ok(mut p) = control.build_progress.lock() {
        *p = (pct, label.into());
    }
}

fn share_build(control: &process::Control, result: &Value) {
    if let Ok(mut built) = control.built.lock() {
        *built = Some(result.clone());
    }
}

#[allow(clippy::too_many_arguments)]
fn run_compiler(
    control: &process::Control,
    root: &Path,
    dir: &Path,
    source: &[u8],
    tabs: &std::collections::BTreeMap<String, String>,
    libraries: &[crate::library::Source],
    board: Board,
    properties: &[&str],
    deadline: Instant,
) -> Result<Compiled> {
    let work = dir.join("work");
    fs::create_dir(&work)?;
    fs::create_dir(work.join("blink"))?;
    fs::write(work.join("blink/blink.ino"), source)?;
    write_tabs(&work.join("blink"), tabs)?;
    let library_args = crate::library::stage(&work, libraries)?;
    let board_args = board.args(properties);
    let args: Vec<&str> = board_args.iter().chain(&library_args).map(String::as_str).collect();
    // Arduino CLI only takes a finished core if it can choose the folder for the build.
    fs::write(
        work.join("local.yaml"),
        r#"{"updater":{"enable_notification":false},"build_cache":{"path":".","compilations_before_purge":0}}"#,
    )?;
    let mut core = cores::Core::new(root, board, &board_args, tabs);
    // If this fails, the build makes its own core.
    let _ = core.give(&work);
    let data_root = &data_root(root, board);
    let build_start = Instant::now();
    let logs = if control.diagnostics.is_some() {
        set_build_progress(control, 5, "Preparing build…");
        let mut args = args.clone();
        args.push("--verbose");
        let pending = std::sync::Mutex::new(String::new());
        let on_stdout = |chunk: &[u8]| {
            let Ok(mut buf) = pending.lock() else { return };
            buf.push_str(&String::from_utf8_lossy(chunk));
            while let Some(pos) = buf.find('\n') {
                let line = buf[..pos].trim().to_owned();
                buf.drain(..=pos);
                let stage = if line.starts_with("Detecting libraries used") {
                    Some((15u8, "Detecting libraries…"))
                } else if line.starts_with("Generating function prototypes") {
                    Some((30, "Generating prototypes…"))
                } else if line.starts_with("Compiling sketch") {
                    Some((45, "Compiling sketch…"))
                } else if line.starts_with("Compiling libraries") {
                    Some((60, "Compiling libraries…"))
                } else if line.starts_with("Compiling core") {
                    Some((75, "Compiling core…"))
                } else if line.starts_with("Linking everything together") {
                    Some((90, "Linking binary…"))
                } else if line.starts_with("Sketch uses ") {
                    Some((98, "Finalizing binary…"))
                } else {
                    None
                };
                if let Some((pct, label)) = stage
                    && let Ok(mut p) = control.build_progress.lock()
                    && pct >= p.0
                {
                    *p = (pct, label.into());
                }
            }
        };
        process::run_with_stream(
            control,
            data_root,
            &work,
            &tool(root, "arduino-cli"),
            &args,
            deadline,
            process::PAUSE,
            Some(&on_stdout),
            None,
            || Ok(()),
        )?
    } else {
        process::run(control, data_root, &work, &tool(root, "arduino-cli"), &args, deadline)?
    };
    let ms = build_start.elapsed().as_millis();
    // The program is ready. If this fails, only the next build is slower.
    let core_reused = core.keep(&work).unwrap_or(false);
    let mut builds = fs::read_dir(work.join("sketches"))?;
    let (Some(build), None) = (builds.next(), builds.next()) else {
        return Err("Arduino CLI left no build".into());
    };
    Ok(Compiled { logs, ms, build: build?.path(), core_reused })
}

/// Bound on a program with its debug information.
const MAX_ELF: u64 = 64 << 20;
const TOO_BIG: &str = "The build for the debugger is bigger than the normal one and does not fit this board. Remove the breakpoints to run the normal build, or pick a board with more memory.";

/// Whether the last tool failed with one of these messages.
fn failed_with(control: &process::Control, messages: &[&str]) -> bool {
    let log = control.diagnostics.as_ref().and_then(|d| d.lock().ok());
    log.is_some_and(|log| messages.iter().any(|message| log.contains(message)))
}

#[allow(clippy::too_many_arguments)]
fn compile(
    control: &process::Control,
    root: &Path,
    dir: &Path,
    source: &[u8],
    tabs: &std::collections::BTreeMap<String, String>,
    libraries: &[crate::library::Source],
    board: Board,
    debug: bool,
) -> Result<Build> {
    let deadline = Instant::now() + Duration::from_secs(300);
    control.check(deadline)?;
    preflight(root, board)?;
    let work = dir.join("work");
    let mut properties = if debug { &debug::BUILD_PROPERTIES[..1] } else { &[] };
    let Compiled { logs, ms: build_ms, build, core_reused } = loop {
        match run_compiler(control, root, dir, source, tabs, libraries, board, properties, deadline) {
            Err(_) if properties.len() == 1 && failed_with(control, &["compile time integer constant"]) => {
                properties = &debug::BUILD_PROPERTIES;
                fs::remove_dir_all(&work)?;
                if let Some(log) = &control.diagnostics {
                    log.lock().map_err(|_| "The build log is unavailable")?.clear();
                }
            }
            Err(_) if debug && failed_with(control, &["too big", "Not enough memory", "will not fit"]) => {
                return Err(TOO_BIG.into());
            }
            result => break result?,
        }
    };
    let elf = debug.then(|| read(&build.join("blink.ino.elf"), MAX_ELF)).transpose()?;
    let hex = read(&build.join("blink.ino.hex"), 4 * board.flash_limit())?;
    fs::write(work.join("blink.hex"), &hex)?;
    process::run(
        control,
        root,
        &work,
        &tool(root, OBJCOPY),
        &["-I", "ihex", "-O", "binary", "blink.hex", "flash.bin"],
        deadline,
    )?;
    let flash = read(&work.join("flash.bin"), board.flash_limit())?;
    // objcopy rebases at the lowest address. Require a reset vector at address zero.
    if !hex.starts_with(b":10000000") || flash.is_empty() || flash.len() % 2 != 0 {
        return Err("unexpected flash image layout".into());
    }
    fs::write(dir.join("blink.ino.hex"), &hex)?;
    fs::write(dir.join("flash.bin"), &flash)?;
    control.check(deadline)?;
    Ok(Build { board, properties, logs, build_ms, core_reused, hex, flash, elf })
}

fn observe(
    control: &process::Control,
    root: &Path,
    dir: &Path,
    id: &str,
    source: &[u8],
    build: Build,
) -> Result<Observation> {
    let Build { board, logs, build_ms, core_reused, hex, flash, .. } = build;
    let target = Target::for_profile(board.id).ok_or("Unsupported D13 observer profile")?;
    fs::remove_dir_all(dir.join("work"))?;
    let start = Instant::now();
    let deadline = start + Duration::from_secs(30);
    let avr::Observed { trace, uart, sent, unmodeled } = avr::observe(control, target, &flash, deadline)?;
    let sim_ms = start.elapsed().as_millis();
    let (report, mut summary) = target.clock.evaluate(&trace);
    let (hz, mcu, pin, uart_index) = (target.clock.hz(), target.chip.name(), target.d13(), target.uart());
    summary["pin"] = json!(format!("D13/P{pin}"));
    if uart_index != 0 {
        summary["uart_port"] = json!(format!("Serial{uart_index}"));
    }
    summary["backend"] = json!(target.backend());
    if !unmodeled.is_empty() {
        summary["not_simulated"] = json!(unmodeled);
    }
    summary["fixture"] = json!(id);
    summary["evidence"] = json!({"run":dir.file_name().and_then(|s|s.to_str()),"manifest":"manifest.json","trace":"trace.json","uart":"uart.bin"});
    write_json(dir, "trace.json", &json!(trace))?;
    fs::write(dir.join("uart.bin"), &uart)?;
    let mut manifest = json!({
        "schema":1, "summary":summary, "evaluation":report,
        "observation":{"origin":"application reset, byte 0, no bootloader","cycles":[0, hz*4],
            "score_from_cycle":hz/2,"end_exclusive":true,"direction":format!("driver of {pin}"),
            "level":format!("level of {pin}"),"uart":format!("UART{uart_index}, bytes when sent"),
            "uart_omitted":sent - uart.len() as u64},
        "board":board.fqbn(),"mcu":mcu,"build_args":board.args(&[]),
        "toolchain":{"arduino_cli":"1.6.0 50a0e80da","core":"arduino:avr@1.8.8",
            "avr_gcc":"7.3.0-atmel3.6.1-arduino7","ctags":"5.8-arduino11","binutils":"2.26.20160125","avr_libc":"2.0.0",
            "platform_sha256":sha(&read(&root.join(CORE).join("platform.txt"),65536)?)},
        "backend":target.backend(),
        "observation_gap":trace.truncated.then_some("trace overflow"),
        "flags":{"mcu":mcu,"F_CPU":format!("{hz}L"),"optimization":"-Os -flto","cpp":"-std=gnu++11","link":"-Wl,--gc-sections"},
        "host":{"os":env::consts::OS,"arch":env::consts::ARCH},
        "sha256":{"source":sha(source),"check":sha(crate::SCORER),
            "arduino_cli":CLI_SHA256,"hex":sha(&hex),"flash":sha(&flash),
            "trace":sha(&read(&dir.join("trace.json"),16_000_000)?),"uart":sha(&uart)},
        "flash_bytes_half_open":[0,flash.len()],"compile_logs":logs,
        "core_reused":core_reused,"wall_ms":{"compile":build_ms,"simulation":sim_ms}
    });
    if id == "desktop" {
        manifest["sha256"]["build_manifest"] = json!(sha(&read(&dir.join("build.json"), 16384)?));
    }
    write_json(dir, "manifest.json", &manifest)?;
    control.check(deadline)?;
    Ok(Observation { summary, trace, digests: manifest["sha256"].take() })
}

pub fn execute(id: &str, source: &[u8]) -> Result<Value> {
    process::install_handlers()?;
    let tools = lock_root()?;
    let run = new_id(id)?;
    let observation = tools.run(&process::Control::default(), &run, id, source)?;
    Ok(observation.summary)
}

pub struct Tools {
    pub root: PathBuf,
    _lock: (Dir, platform::Lock),
    runs: PathBuf,
    pub(crate) history_name: Option<String>,
}

pub fn lock_root() -> Result<Tools> {
    lock_validated(private_root()?)
}

pub(crate) fn desktop_tools(path: &Path) -> Result<Tools> {
    let tools = lock_validated(validate_root(path.to_owned())?)?;
    Ok(Tools { runs: tools.root.join("desktop-history"), ..tools })
}

fn lock_validated(root: PathBuf) -> Result<Tools> {
    let dir = Dir::open(&root)?;
    let lock = dir.try_lock().map_err(|_| "tool directory busy or locking unavailable")?;
    Ok(Tools { runs: root.join("runs"), root, _lock: (dir, lock), history_name: None })
}

pub fn new_id(id: &str) -> Result<String> {
    let mut nonce = [0; 16];
    SystemRandom::new().fill(&mut nonce).map_err(|_| "no random run ID")?;
    Ok(format!("{id}-{:032x}", u128::from_le_bytes(nonce)))
}

impl Tools {
    pub fn run(&self, control: &process::Control, run: &str, id: &str, source: &[u8]) -> Result<Observation> {
        let dir = self.begin(run, id, source)?;
        let build = compile(control, &self.root, &dir, source, &Default::default(), &[], UNO, false)?;
        let summary = observe(control, &self.root, &dir, id, source, build)?;
        fs::remove_file(dir.join("incomplete"))?;
        Ok(summary)
    }

    fn begin(&self, run: &str, id: &str, source: &[u8]) -> Result<PathBuf> {
        // Only locally minted IDs reach this boundary.
        if !run.starts_with(&format!("{id}-")) || !run.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
            return Err("invalid run identifier".into());
        }
        let runs = self.runs.as_path();
        if !runs.try_exists()? {
            create_dir(runs)?;
        }
        check_unlinked(runs)?;
        history::make_room(self)?;
        let dir = runs.join(run);
        create_dir(&dir)?;
        fs::write(dir.join("incomplete"), [])?;
        fs::write(dir.join("source.ino"), source)?;
        if let Some(name) = &self.history_name {
            fs::write(dir.join("project-name"), name)?;
        }
        Ok(dir)
    }

    pub fn button(
        &self,
        control: &process::Control,
        run: &str,
        graph: &crate::circuit::Graph,
        source: &[u8],
        tabs: &std::collections::BTreeMap<String, String>,
        libraries: &[crate::library::Source],
    ) -> Result<Observation> {
        let schedule = graph.schedule()?;
        let target = Target::for_profile(UNO.id).ok_or("Unsupported button profile")?;
        let dir = self.begin(run, "button", source)?;
        let hashes = save_tabs(&dir, source, tabs, libraries)?;
        write_json(&dir, "circuit.json", &json!(graph))?;
        let build = compile(control, &self.root, &dir, source, tabs, libraries, UNO, false)?;
        fs::remove_dir_all(dir.join("work"))?;
        let start = Instant::now();
        let deadline = start + Duration::from_secs(30);
        let (capture, unmodeled) = avr::button(control, target, &build.flash, &schedule, deadline)?;
        let simulation_ms = start.elapsed().as_millis();
        let raw = serde_json::to_vec(&capture)?;
        let (trace, mut summary) = capture.evaluate(&schedule)?;
        summary["run"] = json!(run);
        summary["backend"] = json!(target.backend());
        if !unmodeled.is_empty() {
            summary["not_simulated"] = json!(unmodeled);
        }
        summary["flash_bytes"] = json!(build.flash.len());
        summary["compile_ms"] = json!(build.build_ms);
        summary["connectivity_sha256"] = graph.describe()["connectivity_sha256"].clone();
        fs::write(dir.join("button.json"), &raw)?;
        write_json(&dir, "trace.json", &json!(trace))?;
        let digests = json!({"source":hashes,"check":sha(include_bytes!("circuit.rs")),
             "circuit":sha(&read(&dir.join("circuit.json"),65536)?),
             "arduino_cli":CLI_SHA256,"flash":sha(&build.flash),"hex":sha(&build.hex),
             "samples":sha(&raw),"trace":sha(&read(&dir.join("trace.json"),16_000_000)?)});
        write_json(
            &dir,
            "manifest.json",
            &json!({"schema":1,"summary":summary,"sha256":digests,
            "board":"arduino:avr:uno","core":"arduino:avr@1.8.8","build_args":UNO.args(&[]),
            "cli":"1.6.0","avr_gcc":"7.3.0-atmel3.6.1-arduino7","compile_logs":build.logs,
            "origin":"application reset, byte 0, no bootloader","flash_bytes_half_open":[0,build.flash.len()],
            "sample_columns":["cycle","PIND2","DDRD2","PINB5","DDRB5"],"drive_cycles":schedule,
            "simulation_ms":simulation_ms}),
        )?;
        control.check(deadline)?;
        fs::remove_file(dir.join("incomplete"))?;
        Ok(Observation { trace, summary, digests })
    }

    pub(crate) fn desktop(&self, control: &process::Control, sketch: &crate::desktop::Sketch) -> Result<Value> {
        let run = new_id("desktop")?;
        let source = sketch.source.as_bytes();
        let dir = self.begin(&run, "desktop", source)?;
        let hashes = save_tabs(&dir, source, &sketch.tabs, &sketch.libraries)?;
        match sketch.board.pins {
            Pins::Avr(_) => self.avr(control, sketch, &dir, &run, hashes),
            Pins::Esp32(chip, _) => self.esp32(control, sketch, &dir, &run, hashes, chip),
            Pins::Esp8266(_) => esp8266::build(control, &self.root, &dir, sketch, &run, hashes),
            Pins::Added(_) => added::build(control, &self.root, &dir, sketch, &run, hashes),
        }
    }

    fn esp32(
        &self,
        control: &process::Control,
        sketch: &crate::desktop::Sketch,
        dir: &Path,
        run: &str,
        hashes: Value,
        chip: u16,
    ) -> Result<Value> {
        let esp = esp32::build(control, &self.root, dir, sketch, chip, run, hashes)?;
        #[cfg(target_os = "linux")]
        if !sketch.simulate
            && sketch.panel.is_none()
            && let Some(firmware) = esp.firmware
            && esp.result["firmware"].is_object()
        {
            hand_over(control, firmware)?;
        }
        Ok(esp.result)
    }

    fn avr(
        &self,
        control: &process::Control,
        sketch: &crate::desktop::Sketch,
        dir: &Path,
        run: &str,
        hashes: Value,
    ) -> Result<Value> {
        let source = sketch.source.as_bytes();
        let (tabs, libraries) = (&sketch.tabs, &sketch.libraries);
        let build = compile(control, &self.root, dir, source, tabs, libraries, sketch.board, sketch.debug)?;
        let compiler_output = control
            .diagnostics
            .is_some()
            .then(|| process::redact_compiler_output(&build.logs, &self.root, &dir.join("work")));
        let mut result = json!({"schema":1,"run":run,"board":sketch.board.fqbn(),"source_sha256":hashes,
            "cli_sha256":CLI_SHA256,"core":"arduino:avr@1.8.8","build_args":sketch.board.args(build.properties),
            "compile_ms":build.build_ms,"core_reused":build.core_reused,"compile_logs":build.logs,
            "flash_bytes":build.flash.len(),
            "flash_sha256":sha(&build.flash),"hex_sha256":sha(&build.hex),"simulation_requested":sketch.simulate,
            "debugger":sketch.debug});
        if let Some(output) = compiler_output {
            result["compiler_output"] = json!(output);
        }
        #[cfg(target_os = "linux")]
        if !sketch.debug && firmware::upload_spec(sketch.board).is_some() {
            match firmware::prepare(sketch.board, &build.hex, &build.flash) {
                Ok(manifest) => result["firmware"] = manifest,
                Err(error) => result["firmware_error"] = json!(error.to_string()),
            }
        }
        if sketch.simulate {
            share_build(control, &result);
        }
        if let Some(plan) = &sketch.panel {
            fs::remove_dir_all(dir.join("work"))?;
            self.interact(control, sketch, plan, dir, &build, &mut result)?;
            fs::remove_file(dir.join("incomplete"))?;
            return Ok(result);
        }
        write_json(dir, "build.json", &result)?;
        if sketch.simulate {
            set_build_progress(control, 100, "Running check…");
            let observation = observe(control, &self.root, dir, "desktop", source, build)?;
            result["measurement"] = crate::desktop::display_measurement(
                &observation.trace,
                &read(&dir.join("uart.bin"), 4096)?,
                observation.summary,
            );
        } else {
            fs::remove_dir_all(dir.join("work"))?;
            #[cfg(target_os = "linux")]
            if result["firmware"].is_object() {
                let firmware = crate::desktop::ports::upload::Firmware::avr(build.board, build.hex, build.flash);
                hand_over(control, firmware)?;
            }
        }
        fs::remove_file(dir.join("incomplete"))?;
        Ok(result)
    }

    /// Run a sketch with its circuit until the panel stops it, or as a pin test.
    fn interact(
        &self,
        control: &process::Control,
        sketch: &crate::desktop::Sketch,
        plan: &crate::desktop::Panel,
        dir: &Path,
        build: &Build,
        result: &mut Value,
    ) -> Result<()> {
        use crate::{design::analog, desktop::capture::Recorder};
        let board = sketch.board.id;
        let target = Target::for_profile(board).ok_or("Unsupported interactive target")?;
        let hz = target.clock.hz();
        write_json(dir, "circuit.json", &json!(sketch.circuit))?;
        result["interactive"] = json!({"plan":plan,"backend":target.backend(),"uart":target.uart(),"clock_hz":hz});
        let feed = match (&plan.adc, &sketch.circuit) {
            (Some(config), Some(graph)) => {
                result["interactive"]["adc_model"] = json!({
                    "solver":analog::MODEL,"step_us":100,"block_steps":100,
                    "reference_mv":config.reference_mv,"input_unit":"mV","controls_recorded":false
                });
                Some((config, analog::adc::Feed::new(graph, config)?))
            }
            _ => None,
        };
        write_json(dir, "build.json", result)?;
        let testing = sketch.probe.is_some();
        set_build_progress(control, 100, if testing { "Checking pin…" } else { "Simulation running" });
        let mut recorder = Recorder::new(control, plan, &target.backend(), board, testing, Some(hz))?;
        let deadline = Instant::now() + Duration::from_secs(if testing { 30 } else { 300 });
        let session = avr::Session { control, board, target, plan, feed, probe: sketch.probe, deadline };
        let probe = session.run(&build.flash, build.elf.as_deref(), &mut recorder)?;
        let unmodeled = control.unmodeled.lock().map_err(|_| "The simulation panel is unavailable")?.clone();
        if !unmodeled.is_empty() {
            result["not_simulated"] = json!(unmodeled);
        }
        if let Some(pin) = sketch.probe {
            let uart = control.uart.lock().map_err(|_| "UART unavailable")?;
            let tail = &uart.1[uart.1.len().saturating_sub(avr::TAIL)..];
            let count = crate::design::gpio_count(board).ok_or("Missing GPIO map")?;
            result["probe"] = probe.report((0..count).map(|n| (n, format!("D{n}"))), pin, uart.0, tail)?;
            write_json(dir, "samples.json", &probe.raw())?;
            result["samples_sha256"] = json!(sha(&read(&dir.join("samples.json"), 65536)?));
            result["circuit_sha256"] =
                json!(sha(&read(&dir.join("circuit.json"), crate::design::MAX_CIRCUIT as u64)?));
            write_json(dir, "probe.json", result)?;
        }
        Ok(())
    }
}

/// Gives a finished build to the desktop, which can ask to upload it.
#[cfg(target_os = "linux")]
fn hand_over(control: &process::Control, firmware: crate::desktop::ports::upload::Firmware) -> Result<()> {
    let mut slot = control.firmware.lock().map_err(|_| "Firmware handoff unavailable")?;
    control.check(Instant::now() + Duration::from_secs(1))?;
    *slot = Some(firmware);
    Ok(())
}

#[cfg(test)]
pub(crate) fn wiring_test_tools() -> Result<Tools> {
    let mut tools = lock_root()?;
    tools.runs = tools.root.join("avr-wiring");
    Ok(tools)
}

#[cfg(test)]
pub(crate) fn esp_wiring_tools() -> Result<Tools> {
    let mut tools = lock_root()?;
    tools.runs = tools.root.join("esp-wiring");
    Ok(tools)
}

#[cfg(test)]
mod tests;
