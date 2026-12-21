use crate::{Result, Trace, process};
mod clock;
use clock::{Clock, Target};

#[cfg(feature = "desktop")]
pub fn supports_run_check(board: &str) -> bool {
    check_pin(board).is_some()
}

#[cfg(feature = "desktop")]
pub fn check_pin(board: &str) -> Option<&'static str> {
    if Target::for_profile(board).is_some() { Some("D13") } else { esp32::qemu::machine(board).map(|_| "GPIO13") }
}
use ring::{
    digest,
    rand::{SecureRandom, SystemRandom},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    env, fs,
    io::Read,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

#[cfg(unix)]
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};

use crate::boards::{Board, Pins, UNO};

#[cfg(feature = "desktop")]
pub(crate) mod esp32;
#[cfg(all(feature = "desktop", target_os = "linux"))]
pub(crate) mod firmware;
#[cfg(all(feature = "desktop", target_os = "linux"))]
pub(crate) mod history;

#[cfg(all(feature = "desktop", target_os = "linux"))]
pub(crate) mod interactive;

impl Pins {
    fn check_variant(self, root: &Path) -> Result<()> {
        // The common preflight also verifies standard, included by eightanaloginputs.
        let (variant, expected) = match self {
            Pins::Esp32(_) => return Err("ESP32 requires the desktop application builder".into()),
            Pins::Standard => return Ok(()),
            Pins::Eight => {
                ("eightanaloginputs", "f781478ed9f9507b6553e44dc90873103ea84e654528dc0e34901a32bfee3149")
            }
            Pins::Mega => ("mega", "d563f983b968f8859b667bf586a6bea48de49c1a80621d40f1c60181b28cc8a3"),
            Pins::Micro => {
                // The Micro header includes the Leonardo pin map.
                Pins::Leonardo.check_variant(root)?;
                ("micro", "eb9aaa91e2a4131b0044f38ba29cdcc7160ab41c03ebbd7ba471226d83a566d0")
            }
            Pins::Leonardo => ("leonardo", "449274743a34fc1a7601b9aa06035bc9f1f5d951b4c4bdc685b8bdfca2c41c1e"),
        };
        let path = root.join(CORE).join("variants").join(variant).join("pins_arduino.h");
        check_path(&path)?;
        if sha(&read(&path, 512 * 1024)?) != expected {
            return Err(format!("unexpected AVR pin definition: {variant}").into());
        }
        Ok(())
    }
}
impl Board {
    fn args(self) -> [&'static str; 11] {
        [
            "compile",
            "--config-file",
            "local.yaml",
            "--clean",
            "--jobs",
            "2",
            "--fqbn",
            self.fqbn,
            "--build-path",
            "build",
            "blink",
        ]
    }
}
const CORE: &str = "data/packages/arduino/hardware/avr/1.8.8";
const GCC: &str = "data/packages/arduino/tools/avr-gcc/7.3.0-atmel3.6.1-arduino7/bin";
const BACKEND: &str = "simavr 1.7 (atmega328p)";

#[derive(Deserialize, Serialize)]
struct Observer {
    simavr_archive: String,
    observer_source: String,
    observer_binary: String,
    interactive_source: Option<String>,
    interactive_binary: Option<String>,
    button_source: Option<String>,
    button_binary: Option<String>,
    // Linux also accepts the original M1a provisioning record.
    compiler: Option<String>,
    disabled_source: Option<String>,
    guard_source: Option<String>,
    guard_binary: Option<String>,
    arduino_cli: Option<String>,
}

pub(crate) fn sha(bytes: &[u8]) -> String {
    hex_digest(digest::digest(&digest::SHA256, bytes))
}

fn hex_digest(hash: digest::Digest) -> String {
    hash.as_ref().iter().map(|b| format!("{b:02x}")).collect()
}

pub(crate) fn read(path: &Path, max: u64) -> Result<Vec<u8>> {
    let mut opts = fs::OpenOptions::new();
    #[cfg(unix)]
    opts.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    #[cfg(windows)]
    check_path(path)?;
    let f = opts.read(true).open(path)?;
    if !f.metadata()?.is_file() {
        return Err("expected regular file".into());
    }
    let mut bytes = Vec::new();
    f.take(max + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > max {
        return Err("oversize input".into());
    }
    Ok(bytes)
}

fn tool(root: &Path, name: &str) -> PathBuf {
    root.join(format!("{name}{}", env::consts::EXE_SUFFIX))
}

pub(crate) fn check_path(path: &Path) -> Result<()> {
    #[cfg(unix)]
    if path.canonicalize()? != path {
        return Err("linked tool path".into());
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        for component in path.ancestors().take_while(|p| p.parent().is_some()) {
            if component.symlink_metadata()?.file_attributes() & 0x400 != 0 {
                return Err("reparse point in tool path".into());
            }
        }
    }
    Ok(())
}

fn private_root() -> Result<PathBuf> {
    validate_root(PathBuf::from(env::var_os("M1A_HOME").ok_or("set M1A_HOME after running tools/provision.py")?))
}

fn validate_root(root: PathBuf) -> Result<PathBuf> {
    if !root.is_absolute() || root.components().any(|p| p == std::path::Component::ParentDir) {
        return Err("expected an absolute private tool directory".into());
    }
    check_path(&root)?;
    #[cfg(unix)]
    let meta = root.metadata()?;
    #[cfg(unix)]
    // SAFETY: geteuid takes no arguments.
    if meta.uid() != unsafe { libc::geteuid() } || meta.mode() & 0o077 != 0 {
        return Err("use an absolute private, owned tool directory without links".into());
    }
    if !cfg!(target_os = "linux") && env::var("M1B_DISCONNECTED").as_deref() != Ok("1") {
        return Err("disconnect this trusted test host and set M1B_DISCONNECTED=1".into());
    }
    Ok(root)
}

// Older observer revisions can only run models they registered.
const CLOCK_328P: &str = "e968605dd10cba21c947bddfae25195ca695ec7dc501058b3379f900e46c1863";

const CLOCK_168: &str = "4451d04d965d5089eaca3805ef7c3ab299da89eb5bf4c9d5f4f388adb899196b";

const CLOCK_MEGA: &str = "42fd158413d3994cbd095698e2f39411c116c08961ba1107e68da231dfec0565";

fn observer_path(root: &Path, record: &mut Observer, target: Target) -> Result<PathBuf> {
    if target == Target::Mega328P(Clock::Mhz16) {
        return Ok(tool(root, "observe"));
    }
    let current = sha(include_bytes!("../tools/observe_clock.c"));
    let compatible: &[&str] = match target {
        Target::Mega32U4 => &[],
        Target::Mega1280 | Target::Mega2560 => &[CLOCK_MEGA],
        Target::Mega168(_) => &[CLOCK_MEGA, CLOCK_168],
        Target::Mega328P(_) => &[CLOCK_MEGA, CLOCK_168, CLOCK_328P],
    };
    let mut revision = current.as_str();
    for older in compatible {
        if root.join(format!("observe-{revision}")).try_exists()? {
            break;
        }
        revision = older;
    }
    let dir = validate_root(root.join(format!("observe-{revision}")))
        .map_err(|_| "Choose Tools → Simulator setup → Install AVR sketch simulator.")?;
    let path = dir.join("observe");
    check_path(&path)?;
    let digest = String::from_utf8(read(&dir.join("sha256"), 64)?)?;
    if sha(&read(&path, 8 * 1024 * 1024)?) != digest {
        return Err("AVR observer checksum mismatch. Choose a fresh tool folder.".into());
    }
    record.observer_source = revision.into();
    record.observer_binary = digest;
    record.compiler = Some(String::from_utf8(read(&dir.join("compiler"), 512)?)?);
    record.disabled_source = Some(sha(include_bytes!("../tools/disabled.c")));
    Ok(path)
}

#[cfg(all(feature = "desktop", target_os = "linux"))]
pub fn needs_observer_update(root: &Path) -> Result<bool> {
    validate_root(root.to_owned())?;
    let revision = sha(include_bytes!("../tools/observe_clock.c"));
    Ok(!root.join(format!("observe-{revision}")).try_exists()?)
}

fn preflight(root: &Path) -> Result<Observer> {
    let mut observer: Observer = serde_json::from_slice(&read(&root.join("ready"), 2048)?)
        .map_err(|_| "provision a fresh M1A_HOME with simavr using tools/provision.py")?;
    for name in [
        "observe",
        "arduino-cli",
        "data/packages/builtin/tools/dfu-discovery/0.1.2/dfu-discovery",
        "data/packages/builtin/tools/serial-discovery/1.5.2/serial-discovery",
        "data/packages/builtin/tools/mdns-discovery/1.1.0/mdns-discovery",
        "data/packages/builtin/tools/serial-monitor/0.15.0/serial-monitor",
        "data/packages/builtin/tools/ctags/5.8-arduino11/ctags",
        &format!("{GCC}/avr-g++"),
        &format!("{GCC}/avr-gcc"),
        &format!("{GCC}/avr-objcopy"),
    ] {
        let path = tool(root, name);
        if !path.is_file() {
            return Err(format!("missing tool: {name}").into());
        }
        check_path(&path)?;
    }
    for tool in [
        "data/package_index.json",
        "data/library_index.json",
        &format!("{CORE}/platform.txt"),
        &format!("{CORE}/boards.txt"),
        &format!("{CORE}/variants/standard/pins_arduino.h"),
    ] {
        let path = root.join(tool);
        check_path(&path)?;
        if !path.is_file() {
            return Err(format!("missing or linked tool input: {tool}").into());
        }
    }
    if observer.simavr_archive != "e7b3d5f0946e84fbe76a37519d0f146d162bbf88641ee91883b3970b02c77093"
        || observer.observer_source != sha(include_bytes!("../tools/observe.c"))
        || observer.observer_binary != sha(&read(&tool(root, "observe"), 8 * 1024 * 1024)?)
    {
        return Err("simavr observer mismatch, provision a fresh M1A_HOME".into());
    }
    if let Some(disabled) = &observer.disabled_source
        && *disabled != sha(include_bytes!("../tools/disabled.c"))
    {
        return Err("observer support source mismatch".into());
    }
    if !cfg!(target_os = "linux") {
        let guard = tool(root, "guard");
        check_path(&guard)?;
        if observer.guard_source != Some(sha(include_bytes!("../tools/guard.c")))
            || observer.guard_binary != Some(sha(&read(&guard, 8 * 1024 * 1024)?))
        {
            return Err("native process guard mismatch".into());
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
    let expected = if cfg!(target_os = "linux") {
        "5897b56f5eac106e60c902d6444f2923e918885aaeb119fc4b44ff9db5003ba8"
    } else {
        observer.arduino_cli.as_deref().ok_or("missing Arduino CLI digest")?
    };
    if hex_digest(hash.finish()) != expected {
        return Err("unexpected Arduino CLI".into());
    }
    observer.arduino_cli = Some(expected.to_owned());
    Ok(observer)
}

fn save_tabs(
    dir: &Path,
    source: &[u8],
    tabs: &std::collections::BTreeMap<String, String>,
    libraries: &[crate::library::Source],
) -> Result<Value> {
    let mut hashes = json!({"blink.ino":sha(source)});
    let folder = dir.join("tabs");
    private_dir(&folder)?;
    for (name, text) in tabs {
        fs::write(folder.join(name), text)?;
        hashes[name] = json!(sha(text.as_bytes()));
    }
    // Library trees are recorded by digest only. Tab names never contain a slash.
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

struct Build {
    board: Board,
    observer: Observer,
    logs: [process::Log; 2],
    build_ms: u128,
    hex: Vec<u8>,
    flash: Vec<u8>,
}

#[cfg(feature = "desktop")]
pub(crate) fn set_build_progress(control: &process::Control, pct: u8, label: &str) {
    if let Ok(mut p) = control.build_progress.lock() {
        *p = (pct, label.into());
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
    deadline: Instant,
) -> Result<([process::Log; 2], u128)> {
    let work = dir.join("work");
    fs::create_dir(&work)?;
    fs::create_dir(work.join("blink"))?;
    fs::write(work.join("blink/blink.ino"), source)?;
    for (name, text) in tabs {
        fs::write(work.join("blink").join(name), text)?;
    }
    let library_args = crate::library::stage(&work, libraries)?;
    let base_args = board.args();
    let args: Vec<&str> = base_args.iter().copied().chain(library_args.iter().map(String::as_str)).collect();
    fs::write(work.join("local.yaml"), r#"{"updater":{"enable_notification":false}}"#)?;
    let esp_root = root.join("esp32");
    let data_root = if matches!(board.pins, Pins::Esp32(_)) { &esp_root } else { root };
    let build_start = Instant::now();
    #[cfg(feature = "desktop")]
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
            Some(&on_stdout),
            None,
            || Ok(()),
        )?
    } else {
        process::run(control, data_root, &work, &tool(root, "arduino-cli"), &args, deadline)?
    };
    #[cfg(not(feature = "desktop"))]
    let logs = process::run(control, data_root, &work, &tool(root, "arduino-cli"), &args, deadline)?;
    let build_ms = build_start.elapsed().as_millis();
    Ok((logs, build_ms))
}

fn compile(
    control: &process::Control,
    root: &Path,
    dir: &Path,
    source: &[u8],
    tabs: &std::collections::BTreeMap<String, String>,
    libraries: &[crate::library::Source],
    board: Board,
) -> Result<Build> {
    let deadline = Instant::now() + Duration::from_secs(120);
    control.check(deadline)?;
    let observer = preflight(root)?;
    board.pins.check_variant(root)?;
    let work = dir.join("work");
    let (logs, build_ms) = run_compiler(control, root, dir, source, tabs, libraries, board, deadline)?;
    let hex = read(&work.join("build/blink.ino.hex"), 4 * board.flash_limit)?;
    process::run(
        control,
        root,
        &work,
        &tool(&root.join(GCC), "avr-objcopy"),
        &["-I", "ihex", "-O", "binary", "build/blink.ino.hex", "flash.bin"],
        deadline,
    )?;
    let flash = read(&work.join("flash.bin"), board.flash_limit)?;
    // objcopy rebases at the lowest address. Require a reset vector at address zero.
    if !hex.starts_with(b":10000000") || flash.is_empty() || flash.len() % 2 != 0 {
        return Err("unexpected flash image layout".into());
    }
    fs::write(dir.join("blink.ino.hex"), &hex)?;
    fs::write(dir.join("flash.bin"), &flash)?;
    control.check(deadline)?;
    Ok(Build { board, observer, logs, build_ms, hex, flash })
}

fn observe(
    control: &process::Control,
    root: &Path,
    dir: &Path,
    id: &str,
    source: &[u8],
    build: Build,
) -> Result<Observation> {
    let Build { board, mut observer, logs, build_ms, hex, flash } = build;
    let target = Target::for_profile(board.id).ok_or("Unsupported D13 observer profile")?;
    let worker = observer_path(root, &mut observer, target)?;
    let args = target.args();
    let clock = target.clock();
    let mcu = target.mcu();
    let backend = format!("simavr 1.7 ({mcu})");
    let work = dir.join("work");
    let sim_start = Instant::now();
    let sim_deadline = sim_start + Duration::from_secs(30);
    let sim_logs = process::run(control, root, &work, &worker, args, sim_deadline)?;
    let sim_ms = sim_start.elapsed().as_millis();
    let trace: Trace = serde_json::from_slice(&read(&work.join("gpio.json"), 6_000_000)?)?;
    let uart = read(&work.join("uart.bin"), 4096)?;
    fs::remove_dir_all(&work)?;
    let (report, mut summary) = clock.evaluate(&trace);
    let pin = target.d13();
    let uart_index = target.uart();
    summary["pin"] = json!(format!("D13/P{pin}"));
    if target == Target::Mega32U4 {
        summary["uart_port"] = json!("Serial1");
    }
    summary["backend"] = json!(backend);
    summary["fixture"] = json!(id);
    summary["evidence"] = json!({"run":dir.file_name().and_then(|s|s.to_str()),"manifest":"manifest.json","trace":"trace.json","uart":"uart.bin"});
    write_json(dir, "trace.json", &json!(trace))?;
    fs::write(dir.join("uart.bin"), &uart)?;
    let mut manifest = json!({
        "schema":1, "summary":summary, "evaluation":report,
        "observation":{"origin":"application reset, byte 0, no bootloader","cycles":[0, clock.hz()*4],
            "score_from_cycle":clock.hz()/2,"end_exclusive":true,"direction":format!("DDR{pin}"),
            "level":format!("PIN{pin} at instruction boundaries"),"uart":format!("UART{uart_index} output IRQ at UDR write")},
        "board":board.fqbn,"mcu":mcu,"build_args":board.args(),
        "toolchain":{"arduino_cli":"1.6.0 50a0e80da","core":"arduino:avr@1.8.8",
            "avr_gcc":"7.3.0-atmel3.6.1-arduino7","ctags":"5.8-arduino11","binutils":"2.26.20160125","avr_libc":"2.0.0",
            "platform_sha256":sha(&read(&root.join(CORE).join("platform.txt"),65536)?)},
        "backend":backend, "simulation_logs":sim_logs,
        "observation_gap":trace.truncated.then_some("trace overflow"),
        "flags":{"mcu":mcu,"F_CPU":format!("{}L", clock.hz()),"optimization":"-Os -flto","cpp":"-std=gnu++11","link":"-Wl,--gc-sections"},
        "host":{"os":env::consts::OS,"arch":env::consts::ARCH,"observer_compiler":observer.compiler},
        "sha256":{"source":sha(source),"check":sha(include_bytes!("lib.rs")),
            "arduino_cli":observer.arduino_cli,"guard":observer.guard_binary,"disabled_source":observer.disabled_source,
            "backend":observer.observer_binary,"observer_source":observer.observer_source,
            "simavr_archive":observer.simavr_archive,"hex":sha(&hex),"flash":sha(&flash),
            "trace":sha(&read(&dir.join("trace.json"),16_000_000)?),"uart":sha(&uart)},
        "flash_bytes_half_open":[0,flash.len()],"compile_logs":logs,
        "wall_ms":{"compile":build_ms,"simulation":sim_ms}
    });
    if !args.is_empty() {
        manifest["sha256"]["clock_adapter"] = json!(sha(include_bytes!("live/clock.rs")));
        manifest["observer_args"] = json!(args);
    }
    if id == "desktop" {
        manifest["sha256"]["build_manifest"] = json!(sha(&read(&dir.join("build.json"), 16384)?));
    }
    write_json(dir, "manifest.json", &manifest)?;
    control.check(sim_deadline)?;
    Ok(Observation { summary, trace, digests: manifest["sha256"].take() })
}

fn private_dir(path: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        fs::DirBuilder::new().mode(0o700).create(path)
    }
    #[cfg(windows)]
    {
        fs::create_dir(path)
    }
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
    _lock: fs::File,
    runs: PathBuf,
    #[cfg(feature = "desktop")]
    pub(crate) history_name: Option<String>,
}

pub fn lock_root() -> Result<Tools> {
    lock_validated(private_root()?)
}

#[cfg(feature = "desktop")]
pub(crate) fn desktop_tools(path: &Path) -> Result<Tools> {
    let tools = lock_validated(validate_root(path.to_owned())?)?;
    #[cfg(target_os = "linux")]
    let tools = Tools { runs: tools.root.join("desktop-history"), ..tools };
    Ok(tools)
}

fn lock_validated(root: PathBuf) -> Result<Tools> {
    #[cfg(unix)]
    let lock = fs::File::open(&root)?;
    #[cfg(windows)]
    let lock = {
        let path = root.join("run.lock");
        if path.try_exists()? {
            check_path(&path)?;
        }
        fs::File::options().create(true).truncate(false).read(true).write(true).open(path)?
    };
    lock.try_lock().map_err(|_| "tool directory busy or locking unavailable")?;
    Ok(Tools {
        runs: root.join("runs"),
        root,
        _lock: lock,
        #[cfg(feature = "desktop")]
        history_name: None,
    })
}

pub fn new_id(id: &str) -> Result<String> {
    let mut nonce = [0; 16];
    SystemRandom::new().fill(&mut nonce).map_err(|_| "no random run ID")?;
    Ok(format!("{id}-{:032x}", u128::from_le_bytes(nonce)))
}

impl Tools {
    pub fn run(&self, control: &process::Control, run: &str, id: &str, source: &[u8]) -> Result<Observation> {
        let dir = self.begin(run, id, source)?;
        let build = compile(control, &self.root, &dir, source, &Default::default(), &[], UNO)?;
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
            private_dir(runs)?;
        }
        check_path(runs)?;
        #[cfg(all(feature = "desktop", target_os = "linux"))]
        if runs.ends_with("desktop-history") {
            history::make_room(self)?;
        }
        if fs::read_dir(runs)?.take(64).count() == 64 {
            return Err("Run storage full. Archive evidence and provision a fresh tool directory.".into());
        }
        let dir = runs.join(run);
        private_dir(&dir)?;
        fs::write(dir.join("incomplete"), [])?;
        fs::write(dir.join("source.ino"), source)?;
        #[cfg(feature = "desktop")]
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
        if !cfg!(all(target_os = "linux", target_arch = "x86_64")) {
            return Err("button simulation requires Linux x86-64".into());
        }
        let schedule = graph.schedule()?;
        let worker = tool(&self.root, "button");
        let record: Observer = serde_json::from_slice(&read(&self.root.join("ready"), 2048)?)?;
        if record.button_source != Some(sha(include_bytes!("../tools/button.c"))) {
            return Err("Button worker missing or outdated. Provision a fresh tool directory.".into());
        }
        check_path(&worker)?;
        if record.button_binary != Some(sha(&read(&worker, 8 * 1024 * 1024)?)) {
            return Err("button worker mismatch".into());
        }
        let dir = self.begin(run, "button", source)?;
        let hashes = save_tabs(&dir, source, tabs, libraries)?;
        write_json(&dir, "circuit.json", &json!(graph))?;
        let build = compile(control, &self.root, &dir, source, tabs, libraries, UNO)?;
        let work = dir.join("work");
        let drive: String = schedule.iter().map(|&(t, v)| format!("{t} {}\n", u8::from(v))).collect();
        fs::write(work.join("drive.txt"), drive)?;
        let start = Instant::now();
        let deadline = start + Duration::from_secs(30);
        let logs = process::run(control, &self.root, &work, &worker, &[], deadline)?;
        let raw = read(&work.join("button.json"), 4_000_000)?;
        let capture: crate::circuit::Capture = serde_json::from_slice(&raw)?;
        let (trace, mut summary) = capture.evaluate(&schedule)?;
        summary["run"] = json!(run);
        summary["backend"] = json!(BACKEND);
        summary["flash_bytes"] = json!(build.flash.len());
        summary["compile_ms"] = json!(build.build_ms);
        summary["connectivity_sha256"] = graph.describe()["connectivity_sha256"].clone();
        fs::write(dir.join("button.json"), &raw)?;
        write_json(&dir, "trace.json", &json!(trace))?;
        let digests = json!({"source":hashes,"check":sha(include_bytes!("circuit.rs")),
             "circuit":sha(&read(&dir.join("circuit.json"),65536)?),"backend":record.button_binary,
             "observer_source":record.button_source,"simavr_archive":record.simavr_archive,
             "arduino_cli":build.observer.arduino_cli,"flash":sha(&build.flash),"hex":sha(&build.hex),
             "samples":sha(&raw),"trace":sha(&read(&dir.join("trace.json"),16_000_000)?)});
        write_json(
            &dir,
            "manifest.json",
            &json!({"schema":1,"summary":summary,"sha256":digests,
            "board":"arduino:avr:uno","core":"arduino:avr@1.8.8","build_args":UNO.args(),
            "cli":"1.6.0","avr_gcc":"7.3.0-atmel3.6.1-arduino7","simulation_logs":logs,"compile_logs":build.logs,
            "origin":"application reset, byte 0, no bootloader","flash_bytes_half_open":[0,build.flash.len()],
            "sample_columns":["cycle","PIND2","DDRD2","PINB5","DDRB5"],"drive_cycles":schedule,
            "simulation_ms":start.elapsed().as_millis()}),
        )?;
        fs::remove_dir_all(work)?;
        control.check(deadline)?;
        fs::remove_file(dir.join("incomplete"))?;
        Ok(Observation { trace, summary, digests })
    }

    #[cfg(feature = "desktop")]
    pub(crate) fn desktop(&self, control: &process::Control, sketch: &crate::desktop::Sketch) -> Result<Value> {
        #[cfg(target_os = "linux")]
        let selected = sketch
            .panel
            .as_ref()
            .filter(|_| !matches!(sketch.board.pins, Pins::Esp32(_)))
            .map(|plan| interactive::required(&self.root, plan.adc.is_some(), sketch.needs_avr(plan)))
            .transpose()?;
        let run = new_id("desktop")?;
        let source = sketch.source.as_bytes();
        let dir = self.begin(&run, "desktop", source)?;
        let hashes = save_tabs(&dir, source, &sketch.tabs, &sketch.libraries)?;
        if let Pins::Esp32(chip) = sketch.board.pins {
            let esp = esp32::build(control, &self.root, &dir, sketch, chip, &run, hashes)?;
            #[cfg(target_os = "linux")]
            if !sketch.simulate
                && sketch.panel.is_none()
                && let Some(firmware) = esp.firmware
                && esp.result["firmware"].is_object()
            {
                let mut slot = control.firmware.lock().map_err(|_| "Firmware handoff unavailable")?;
                control.check(Instant::now() + Duration::from_secs(1))?;
                *slot = Some(firmware);
            }
            return Ok(esp.result);
        }
        let build = compile(control, &self.root, &dir, source, &sketch.tabs, &sketch.libraries, sketch.board)?;
        let compiler_output = control
            .diagnostics
            .is_some()
            .then(|| process::redact_compiler_output(&build.logs, &self.root, &dir.join("work")));
        let mut result = json!({"schema":1,"run":run,"board":sketch.board.fqbn,"source_sha256":hashes,
            "cli_sha256":build.observer.arduino_cli,"core":"arduino:avr@1.8.8","build_args":sketch.board.args(),
            "compile_ms":build.build_ms,"compile_logs":build.logs,"flash_bytes":build.flash.len(),
            "flash_sha256":sha(&build.flash),"hex_sha256":sha(&build.hex),"simulation_requested":sketch.simulate});
        if let Some(output) = compiler_output {
            result["compiler_output"] = json!(output);
        }
        #[cfg(target_os = "linux")]
        if firmware::upload_spec(sketch.board.id).is_some() {
            match firmware::prepare(sketch.board, &build.hex, &build.flash) {
                Ok(manifest) => result["firmware"] = manifest,
                Err(error) => result["firmware_error"] = json!(error.to_string()),
            }
        }
        if let Some(plan) = &sketch.panel {
            #[cfg(target_os = "linux")]
            {
                use crate::desktop::Sample;
                use std::os::unix::fs::FileExt;
                let target = Target::for_profile(sketch.board.id).ok_or("Unsupported interactive target")?;
                let (worker, worker_hash, support) = selected.ok_or("Missing simulator selection")?;
                let wide = matches!(support, interactive::Simulator::Current | interactive::Simulator::Wide);
                let cycles = support == interactive::Simulator::Current
                    && sketch.probe.is_none()
                    && !(plan.inputs.is_empty() && plan.outputs.is_empty() && plan.adc.is_none());
                if sha(&read(&worker, 8 * 1024 * 1024)?) != worker_hash {
                    return Err("Simulator changed during compilation".into());
                }
                write_json(&dir, "circuit.json", &json!(sketch.circuit))?;
                result["interactive"] = json!({"plan":plan,"backend":format!("simavr 1.7 ({})",target.mcu()),"uart":target.uart(),"worker":worker_hash,"clock_hz":target.clock().hz()});
                let work = dir.join("work");
                let file = fs::File::options().create_new(true).read(true).write(true).open(work.join("panel"))?;
                // Linux x86-64 panel. Bit n corresponds to Dn.
                let mut inputs = 0u128;
                let mut pulls = 0u128;
                let mut high = 0u128;
                for contact in plan.inputs.values() {
                    inputs |= 1 << contact.pin;
                    if contact.active_high {
                        high |= 1 << contact.pin;
                    }
                    if contact.pull {
                        pulls |= 1 << contact.pin;
                    }
                }
                let mut adc = match (&plan.adc, &sketch.circuit) {
                    (Some(config), Some(graph)) => {
                        result["interactive"]["adc_model"] = json!({
                            "solver":crate::design::analog::MODEL,"step_us":100,"block_steps":100,
                            "reference_mv":config.reference_mv,"input_unit":"mV","controls_recorded":false
                        });
                        if !wide {
                            file.set_len(4116 + 1200)?;
                            file.write_all_at(&[u8::try_from(config.mask)?], 4114)?;
                        }
                        Some((config, crate::design::analog::adc::Feed::new(graph, config)?))
                    }
                    _ => {
                        file.set_len(18 + 4096)?;
                        None
                    }
                };
                if sketch.probe.is_none() {
                    file.set_len(RX_READY + 2 + crate::desktop::UART_MESSAGE_LIMIT as u64)?;
                }
                if wide {
                    let outputs = plan.outputs.values().fold(0u128, |mask, pin| mask | (1 << pin));
                    // Preserve UART and GPIO offsets. Wide ADC rows follow the GPIO state.
                    file.set_len(5700)?;
                    if let Some((config, _)) = &adc {
                        file.set_len(5700 + 3200)?;
                        file.write_all_at(&config.mask.to_le_bytes(), 5696)?;
                        file.write_all_at(&config.reference_mv.to_le_bytes(), 5698)?;
                    }
                    file.write_all_at(&high.to_le_bytes(), 5584)?;
                    file.write_all_at(&inputs.to_le_bytes(), 5600)?;
                    file.write_all_at(&pulls.to_le_bytes(), 5616)?;
                    file.write_all_at(&outputs.to_le_bytes(), 5632)?;
                } else {
                    file.write_all_at(&(inputs as u16).to_le_bytes(), 6)?;
                    file.write_all_at(&(pulls as u16).to_le_bytes(), 8)?;
                }
                use crate::desktop::capture::Recorder;
                if cycles {
                    Recorder::enable(&file)?;
                }
                let mut recorder = Recorder::new(
                    control,
                    plan,
                    &format!("simavr 1.7 ({})", target.mcu()),
                    sketch.board.id,
                    sketch.probe.is_some(),
                    cycles.then_some(target.clock().hz()),
                )?;
                write_json(&dir, "build.json", &result)?;
                let mut adc_mv = None;
                let mut probe = crate::probe::Probe::default();
                let timeout = if sketch.probe.is_some() { 30 } else { 300 };
                let deadline = Instant::now() + Duration::from_secs(timeout);
                set_build_progress(
                    control,
                    100,
                    if sketch.probe.is_some() { "Checking pin…" } else { "Simulation running" },
                );
                process::run_with_tick(control, &self.root, &work, &worker, target.args(), deadline, || {
                    let sample = if wide {
                        let mut bytes = [0; 32];
                        file.read_exact_at(&mut bytes, 5664)?;
                        let (lo, hi) = bytes.split_at(16);
                        let levels = u128::from_le_bytes(lo.try_into().expect("16-byte level mask"));
                        Sample {
                            adc_mv,
                            ready: levels >> 127 != 0,
                            levels: levels & !(1 << 127),
                            outputs: u128::from_le_bytes(hi.try_into().expect("16-byte direction mask")),
                        }
                    } else {
                        let mut bytes = [0; 4];
                        file.read_exact_at(&mut bytes, 2)?;
                        let state = u128::from(u32::from_le_bytes(bytes));
                        Sample { adc_mv, ready: state & 1 != 0, levels: state & 0x3ffc, outputs: state >> 16 }
                    };
                    poll_uart(&file, control)?;
                    let command = match sketch.probe {
                        Some(pin) => probe.tick(Instant::now(), sample, pin),
                        None => {
                            let mut panel =
                                control.panel.lock().map_err(|_| std::io::Error::other("Panel unavailable"))?;
                            panel.1 = sample;
                            panel.0
                        }
                    };
                    if cycles {
                        recorder.read(&file)?;
                    } else {
                        recorder.poll(sample, command)?;
                    }
                    if wide {
                        file.write_all_at(&command.to_le_bytes(), 5648)?;
                    } else {
                        let legacy = ((command & 3) | ((command >> 2) & 0x3ffc)) as u16;
                        file.write_all_at(&legacy.to_le_bytes(), 0)?;
                    }
                    if sketch.probe.is_none() && command & 3 == 0 {
                        poll_input(&file, control)?;
                    }
                    if let Some((config, feed)) = &mut adc
                        && command & 3 == 0
                    {
                        let mut ready = [0];
                        file.read_exact_at(&mut ready, 4115)?;
                        if ready[0] == 0 {
                            let positions =
                                control.adc.lock().map_err(|_| std::io::Error::other("ADC unavailable"))?.clone();
                            let block = feed.block(config, &positions).map_err(std::io::Error::other)?;
                            if wide {
                                file.write_all_at(&block, 5700)?;
                            } else {
                                // Older Uno workers accept six samples per row.
                                let mut legacy = [0; 1200];
                                for (to, from) in
                                    legacy.as_chunks_mut::<12>().0.iter_mut().zip(block.as_chunks::<32>().0)
                                {
                                    to.copy_from_slice(&from[..12]);
                                }
                                file.write_all_at(&legacy, 4116)?;
                            }
                            file.write_all_at(&[1], 4115)?;
                            let last = &block[block.len() - 32..];
                            adc_mv =
                                Some(std::array::from_fn(|i| u16::from_le_bytes([last[2 * i], last[2 * i + 1]])));
                        }
                    }
                    Ok(())
                })?;
                if cycles {
                    recorder.read(&file)?;
                }
                // The last worker publication can race the final process tick.
                poll_uart(&file, control)?;
                if let Some(pin) = sketch.probe {
                    let uart = control.uart.lock().map_err(|_| "UART unavailable")?;
                    result["probe"] = probe.report(
                        crate::design::gpio_count(sketch.board.id).ok_or("Missing GPIO map")?,
                        pin,
                        uart.0,
                        &uart.1,
                    )?;
                    write_json(&dir, "samples.json", &probe.raw())?;
                    result["samples_sha256"] = json!(sha(&read(&dir.join("samples.json"), 65536)?));
                    result["circuit_sha256"] =
                        json!(sha(&read(&dir.join("circuit.json"), crate::design::MAX_CIRCUIT as u64)?));
                    write_json(&dir, "probe.json", &result)?;
                }
                fs::remove_dir_all(work)?;
                control.check(deadline)?;
                fs::remove_file(dir.join("incomplete"))?;
                return Ok(result);
            }
            #[cfg(not(target_os = "linux"))]
            return Err(format!("Interactive simulation with {} inputs requires Linux", plan.inputs.len()).into());
        }
        write_json(&dir, "build.json", &result)?;
        if sketch.simulate {
            set_build_progress(control, 100, "Running check…");
            let observation = observe(control, &self.root, &dir, "desktop", source, build)?;
            result["measurement"] = crate::desktop::display_measurement(
                &observation.trace,
                &read(&dir.join("uart.bin"), 4096)?,
                observation.summary,
            );
        } else {
            fs::remove_dir_all(dir.join("work"))?;
            #[cfg(target_os = "linux")]
            if result["firmware"].is_object() {
                let mut slot = control.firmware.lock().map_err(|_| "Firmware handoff unavailable")?;
                control.check(Instant::now() + Duration::from_secs(1))?;
                fs::remove_file(dir.join("incomplete"))?;
                *slot = Some(crate::desktop::ports::upload::Firmware::avr(build.board, build.hex, build.flash));
                return Ok(result);
            }
        }
        fs::remove_file(dir.join("incomplete"))?;
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(all(feature = "desktop", target_os = "linux"))]
    #[test]
    fn legacy_observer_never_runs_at_eight_mhz() -> Result<()> {
        let root = env::temp_dir().join(new_id("Observer µ")?);
        private_dir(&root)?;
        let ready = json!({"simavr_archive":"","observer_source":sha(include_bytes!("../tools/observe.c")),"observer_binary":""});
        write_json(&root, "ready", &ready)?;
        let mut record: Observer = serde_json::from_value(ready)?;
        assert!(needs_observer_update(&root)?);
        assert_eq!(observer_path(&root, &mut record, Target::Mega328P(Clock::Mhz16))?, root.join("observe"));
        assert!(observer_path(&root, &mut record, Target::Mega328P(Clock::Mhz8)).is_err());
        let revision = sha(include_bytes!("../tools/observe_clock.c"));
        let dir = root.join(format!("observe-{revision}"));
        private_dir(&dir)?;
        fs::write(dir.join("compiler"), "test")?;
        fs::write(dir.join("sha256"), sha(b"worker"))?;
        fs::write(dir.join("observe"), b"changed")?;
        assert!(observer_path(&root, &mut record, Target::Mega328P(Clock::Mhz8)).is_err());
        fs::write(dir.join("observe"), b"worker")?;
        assert!(!needs_observer_update(&root)?);
        assert_eq!(observer_path(&root, &mut record, Target::Mega328P(Clock::Mhz8))?, dir.join("observe"));
        assert_eq!(record.observer_source, revision);
        let old = root.join(format!("observe-{CLOCK_328P}"));
        fs::rename(dir, &old)?;
        assert!(needs_observer_update(&root)?);
        assert_eq!(observer_path(&root, &mut record, Target::Mega328P(Clock::Mhz8))?, old.join("observe"));
        for clock in [Clock::Mhz16, Clock::Mhz8] {
            assert!(observer_path(&root, &mut record, Target::Mega168(clock)).is_err());
        }
        fs::rename(old, root.join(format!("observe-{CLOCK_168}")))?;
        assert!(observer_path(&root, &mut record, Target::Mega168(Clock::Mhz16)).is_ok());
        for target in [Target::Mega1280, Target::Mega2560] {
            assert!(observer_path(&root, &mut record, target).is_err());
        }
        fs::rename(root.join(format!("observe-{CLOCK_168}")), root.join(format!("observe-{CLOCK_MEGA}")))?;
        assert!(observer_path(&root, &mut record, Target::Mega2560).is_ok());
        assert!(observer_path(&root, &mut record, Target::Mega32U4).is_err());
        fs::remove_dir_all(root)?;
        Ok(())
    }

    #[test]
    fn build_profiles() {
        let mut ids = std::collections::BTreeSet::new();
        let mut targets = std::collections::BTreeSet::new();
        for board in crate::boards::BOARDS {
            assert!(ids.insert(board.id));
            assert!(targets.insert(board.fqbn));
            assert_eq!(&board.args()[6..8], &["--fqbn", board.fqbn]);
            if let Pins::Esp32(_) = board.pins {
                assert_eq!(board.fqbn, format!("esp32:esp32:{}", board.id));
                assert_eq!(board.flash_limit, if board.id == "esp32cam" { 3145728 } else { 1310720 });
                continue;
            }
            assert!(board.fqbn.starts_with("arduino:avr:"));
            assert_eq!(
                board.flash_limit,
                match board.id {
                    "uno" => 32256,
                    "mega2560" => 253952,
                    "mega1280" => 126976,
                    "leonardo" | "micro" | "mini" => 28672,
                    id if id.contains("168") => 14336,
                    _ => 30720,
                }
            );
        }
        assert_eq!(ids.len(), 28);
    }

    #[test]
    #[ignore = "explicit real Arduino compiler failure in a private tool root"]
    fn bad_sketch_cannot_reuse_previous_output() {
        let root = private_root().unwrap();
        let before = execute("2hz", include_bytes!("../fixtures/2hz.ino")).unwrap();
        let runs = root.join("runs");
        let prior = runs.join(before["evidence"]["run"].as_str().unwrap());
        let prior_hex = fs::read(prior.join("blink.ino.hex")).unwrap();
        let existing: Vec<_> = fs::read_dir(&runs).unwrap().map(|entry| entry.unwrap().path()).collect();
        let error = execute("bad-sketch", b"#error M1b deliberate compiler failure\r\n")
            .expect_err("bad source must fail before simulation");
        assert_eq!(error.to_string(), "offline tool failed");
        let failed = fs::read_dir(&runs)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .find(|p| !existing.contains(p))
            .unwrap();
        assert!(failed.join("incomplete").exists());
        assert!(failed.join("work/blink/blink.ino").exists());
        for name in ["blink.ino.hex", "flash.bin", "manifest.json", "trace.json"] {
            assert!(!failed.join(name).exists(), "{name} reused");
        }
        assert_eq!(fs::read(prior.join("blink.ino.hex")).unwrap(), prior_hex);
    }
}

// Following the ADC block in tools/interactive.c. Older workers leave
// ready at zero so the serial monitor remains read-only.
#[cfg(all(feature = "desktop", target_os = "linux"))]
const RX_READY: u64 = 4116 + 1200;

#[cfg(all(feature = "desktop", target_os = "linux"))]
fn poll_input(file: &fs::File, control: &process::Control) -> std::io::Result<()> {
    use crate::desktop::UartInput;
    use std::os::unix::fs::FileExt;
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

#[cfg(all(feature = "desktop", target_os = "linux"))]
fn poll_uart(file: &fs::File, control: &process::Control) -> std::io::Result<()> {
    use std::os::unix::fs::FileExt;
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

#[cfg(all(test, feature = "desktop", target_os = "linux"))]
#[test]
fn uart_input_waits_for_acknowledgement() -> Result<()> {
    use crate::desktop::UartInput;
    use std::os::unix::fs::FileExt;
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

#[cfg(all(test, feature = "desktop", target_os = "linux"))]
#[test]
fn uart_tail_wrap_and_partial_publication() -> Result<()> {
    use std::os::unix::fs::FileExt;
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

#[cfg(all(test, feature = "desktop", target_os = "linux"))]
pub(crate) fn wiring_test_tools() -> Result<Tools> {
    let mut tools = lock_root()?;
    tools.runs = tools.root.join(format!("avr-wiring-{}", sha(include_bytes!("../tools/interactive.c"))));
    Ok(tools)
}

#[cfg(all(test, feature = "desktop", target_os = "linux"))]
pub(crate) fn esp_wiring_tools() -> Result<Tools> {
    let mut tools = lock_root()?;
    tools.runs = tools.root.join(format!("esp-wiring-{}", sha(include_bytes!("../tools/esp-panel.inc.c"))));
    Ok(tools)
}
