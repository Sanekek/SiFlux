//! This test program also plays the tools. What it does then is written in its folder.
use super::*;
use crate::{
    platform::{Dir, create_dir},
    process::{Control, run},
};
use std::{
    fs, thread,
    time::{Duration, Instant},
};

const SOON: Duration = Duration::from_secs(10);
const HELPER: [&str; 3] = ["--exact", "platform::tool::tests::helper", "--nocapture"];

fn wait_for(what: &str, mut done: impl FnMut() -> bool) {
    let end = Instant::now() + SOON;
    while !done() {
        assert!(Instant::now() < end, "{what}");
        thread::sleep(Duration::from_millis(5));
    }
}

fn leaf() -> Child {
    let leaf = Command::new(std::env::current_exe().unwrap()).args(HELPER).current_dir("leaf").spawn().unwrap();
    wait_for("leaf starts", || Path::new("leaf/ready").exists());
    leaf
}

#[test]
fn helper() {
    let Ok(part) = fs::read_to_string("part") else { return };
    match part.as_str() {
        "flood" => {
            use io::Write;
            io::stdout().write_all(&vec![b'x'; (1 << 20) + 137]).unwrap();
            io::stderr().write_all(&vec![b'x'; (1 << 20) + 137]).unwrap();
        }
        // Holds the log pipes and a lock for as long as it lives.
        "leaf" => {
            let held = fs::File::create("held").unwrap();
            held.lock().unwrap();
            fs::write("ready", []).unwrap();
            thread::sleep(3 * SOON);
        }
        "wait" => drop(leaf().wait()),
        "leave" => drop(leaf()),
        "fail" => std::process::exit(7),
        // Reads what it is asked for, one file per line, and asks a program outside.
        #[cfg(target_os = "linux")]
        "read" => {
            for path in fs::read_to_string("paths").unwrap().lines() {
                println!("{path}={}", fs::read_to_string(path).is_ok());
            }
            println!("socket={}", std::os::unix::net::UnixStream::connect("socket").is_ok());
            fs::write("written", []).unwrap();
        }
        "echo" => drop(io::copy(&mut io::stdin(), &mut io::stdout())),
        "client" => {
            let _tool = start(Path::new("tool")).unwrap();
            thread::sleep(3 * SOON);
        }
        part => panic!("{part}"),
    }
}

struct Folder(std::path::PathBuf);

impl Folder {
    /// A folder for a tool that plays `part`.
    fn new(part: &str) -> Self {
        let base = Dir::open(&std::env::temp_dir()).unwrap().location().unwrap();
        let folder = Self(base.join(crate::live::new_id("tool µ").unwrap()));
        folder.add("", part);
        folder.add("leaf", "leaf");
        folder
    }

    fn add(&self, name: &str, part: &str) {
        create_dir(&self.0.join(name)).unwrap();
        fs::write(self.0.join(name).join("part"), part).unwrap();
    }

    fn leaf_runs(&self) -> bool {
        let held = fs::File::open(self.0.join("leaf/held")).unwrap();
        matches!(held.try_lock(), Err(fs::TryLockError::WouldBlock))
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

type Start = fn(&Path) -> io::Result<Tool>;
type Stop = fn(&mut Tool) -> io::Result<()>;

fn arguments(cmd: &mut Command) {
    cmd.args(HELPER).stdout(Stdio::null()).stderr(Stdio::null());
}

/// Linux tests use the guard of macOS, because its own way needs unprivileged namespaces.
#[cfg(unix)]
fn start(home: &Path) -> io::Result<Tool> {
    let mut cmd = guard::command(&std::env::current_exe()?);
    cmd.current_dir(home);
    arguments(&mut cmd);
    guard::start(cmd)
}

#[cfg(unix)]
fn stop(tool: &mut Tool) -> io::Result<()> {
    guard::stop(tool)?;
    tool.child.wait().map(|_| ())
}

#[cfg(windows)]
fn start(home: &Path) -> io::Result<Tool> {
    Tool::start(&std::env::current_exe()?, home, Reach::Everything, arguments)
}

#[cfg(windows)]
fn stop(tool: &mut Tool) -> io::Result<()> {
    tool.stop()
}

fn finish(tool: &mut Tool) -> bool {
    let mut status = None;
    wait_for("tool ends", || {
        status = tool.try_wait().unwrap();
        status.is_some()
    });
    status.unwrap().success()
}

fn ends_with_everything_it_started(start: Start, stop: Stop) {
    let folder = Folder::new("wait");
    let mut tool = start(&folder.0).unwrap();
    wait_for("tool starts", || folder.0.join("leaf/ready").exists());
    assert!(folder.leaf_runs() && tool.try_wait().unwrap().is_none());
    stop(&mut tool).unwrap();
    wait_for("leaf ends", || !folder.leaf_runs());

    // A tool that is done leaves nothing behind either.
    let folder = Folder::new("leave");
    assert!(finish(&mut start(&folder.0).unwrap()));
    wait_for("leaf ends", || !folder.leaf_runs());

    assert!(!finish(&mut start(&Folder::new("fail").0).unwrap()));
}

#[test]
fn a_tool_ends_with_everything_it_started() {
    ends_with_everything_it_started(start, stop);
    #[cfg(unix)]
    assert_eq!(
        guard::start(guard::command(Path::new("/missing µ"))).err().unwrap().kind(),
        io::ErrorKind::NotFound
    );
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "host: unprivileged namespaces"]
fn a_tool_in_a_namespace_ends_with_everything_it_started() {
    ends_with_everything_it_started(
        |home| Tool::start(&std::env::current_exe()?, home, Reach::Everything, arguments),
        Tool::stop,
    );
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "simulator avr: needs the namespaces that builds need, and Landlock"]
fn a_limited_tool_reads_only_what_it_is_given() {
    let [folder, given, other] = ["read", "given", "other"].map(Folder::new);
    let program = std::env::current_exe().unwrap();
    let environment = format!("/proc/{}/environ", std::process::id());
    let cases = [
        (folder.0.join("part"), true),
        (given.0.join("part"), true),
        (other.0.join("part"), false),
        ("/etc/hostname".into(), false),
        ("/etc/passwd".into(), false),
        (environment.into(), false),
    ];
    let paths: Vec<_> = cases.iter().map(|(path, _)| path.to_str().unwrap()).collect();
    fs::write(folder.0.join("paths"), paths.join("\n")).unwrap();
    let _listener = std::os::unix::net::UnixListener::bind(folder.0.join("socket")).unwrap();
    let reach = Reach::Only { read: &[&given.0, &program], write: &[] };
    let logs = run(&Control::default(), &folder.0, &folder.0, &program, reach, &HELPER, Instant::now() + SOON);
    let output = String::from_utf8(logs.unwrap()[0].bytes.clone()).unwrap();
    for (path, readable) in cases {
        // A system without the limit reads everything, and the desktop says so.
        let expected = readable || !limits_files() && path.exists();
        assert!(output.contains(&format!("{}={expected}", path.display())), "{output}");
    }
    assert!(output.contains(&format!("socket={}", !limits_sockets())), "{output}");
    assert!(folder.0.join("written").exists());
}

#[test]
fn a_tool_ends_when_siflux_dies() {
    let folder = Folder::new("client");
    folder.add("tool", "wait");
    folder.add("tool/leaf", "leaf");
    let mut client = Command::new(std::env::current_exe().unwrap());
    let mut client = client.args(HELPER).current_dir(&folder.0).stdout(Stdio::null()).spawn().unwrap();
    wait_for("tool starts", || folder.0.join("tool/leaf/ready").exists());
    let leaf = fs::File::open(folder.0.join("tool/leaf/held")).unwrap();
    assert!(matches!(leaf.try_lock(), Err(fs::TryLockError::WouldBlock)));
    client.kill().unwrap();
    client.wait().unwrap();
    wait_for("leaf ends", || leaf.try_lock().is_ok());
}

#[test]
#[cfg_attr(target_os = "linux", ignore = "host: unprivileged namespaces")]
fn logs_deadlines_and_cancellation() {
    let test = std::env::current_exe().unwrap();
    let invoke = |folder: &Folder, control: &Control, time| {
        run(control, &folder.0, &folder.0, &test, Reach::Everything, &HELPER, Instant::now() + time)
    };
    for log in invoke(&Folder::new("flood"), &Control::default(), SOON).unwrap() {
        assert!(log.bytes.len() == 1 << 20 && log.discarded_bytes >= 137);
    }

    let folder = Folder::new("wait");
    let late = invoke(&folder, &Control::default(), Duration::from_secs(2)).err().unwrap();
    assert!(late.kind() == io::ErrorKind::TimedOut && !folder.leaf_runs());

    let folder = Folder::new("wait");
    let control = Control::default();
    thread::scope(|scope| {
        let task = scope.spawn(|| invoke(&folder, &control, 2 * SOON));
        wait_for("tool starts", || folder.0.join("leaf/ready").exists());
        control.cancelled.store(true, std::sync::atomic::Ordering::Relaxed);
        assert_eq!(task.join().unwrap().err().unwrap().kind(), io::ErrorKind::Interrupted);
    });
    assert!(!folder.leaf_runs());
}

#[test]
fn a_tool_can_read_what_it_is_given() {
    use io::{Read, Write};
    let folder = Folder::new("echo");
    #[cfg(unix)]
    let mut tool = {
        let mut cmd = guard::command(&std::env::current_exe().unwrap());
        cmd.current_dir(&folder.0).args(HELPER).stdin(Stdio::piped()).stdout(Stdio::piped());
        guard::start(cmd).unwrap()
    };
    #[cfg(windows)]
    let mut tool = Tool::start(&std::env::current_exe().unwrap(), &folder.0, Reach::Everything, |cmd| {
        cmd.args(HELPER).stdin(Stdio::piped()).stdout(Stdio::piped());
    })
    .unwrap();
    let sent = "x".repeat(200_000);
    let mut input = tool.child.stdin.take().unwrap();
    let writer = thread::spawn(move || input.write_all(sent.as_bytes()).unwrap());
    let mut output = String::new();
    tool.child.stdout.take().unwrap().read_to_string(&mut output).unwrap();
    writer.join().unwrap();
    assert!(output.contains(&"x".repeat(200_000)));
    wait_for("it ends with its input", || tool.try_wait().unwrap().is_some());
}
