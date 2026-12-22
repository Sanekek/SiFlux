//! Opt-in local bridge between MCP clients and the running window. `siflux mcp`
//! speaks MCP on stdio and forwards tool calls over a private Unix socket in
//! `$XDG_RUNTIME_DIR/siflux`. Only processes of the same user may connect. The
//! user approves each connection before it can read the open project, and
//! proposals open in the existing review. No tool builds, runs or touches hardware.
use crate::Result;
use eframe::egui::Context;
use serde_json::{Value, json};
use std::{
    fs,
    io::{self, BufRead, BufReader, Read, Write},
    os::{
        fd::AsRawFd,
        unix::{
            fs::{FileTypeExt, MetadataExt, PermissionsExt},
            net::{UnixListener, UnixStream},
        },
    },
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, Sender, SyncSender},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

pub const SOCKET: &str = "bridge.sock";
/// A proposal with full firmware replacements and wiring fits comfortably.
pub const REQUEST: u64 = 2 * 1024 * 1024;
pub const RESPONSE: u64 = 4 * 1024 * 1024;
/// How long a call may wait for the user, for example to approve access.
pub const WAIT: Duration = Duration::from_secs(170);
const CONNECTIONS: usize = 2;

pub fn uid() -> u32 {
    // SAFETY: geteuid has no preconditions and cannot fail.
    unsafe { libc::geteuid() }
}

/// The user of the process on the other end of a connected socket.
pub fn peer_uid(stream: &UnixStream) -> io::Result<u32> {
    let mut cred = libc::ucred { pid: 0, uid: u32::MAX, gid: u32::MAX };
    let mut len = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
    // SAFETY: SO_PEERCRED writes one ucred into the provided buffer.
    let result = unsafe {
        libc::getsockopt(stream.as_raw_fd(), libc::SOL_SOCKET, libc::SO_PEERCRED, (&raw mut cred).cast(), &mut len)
    };
    if result != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(cred.uid)
}

/// A directory owned by this user with mode 0700, never a link.
fn private(path: &Path) -> bool {
    fs::symlink_metadata(path)
        .is_ok_and(|m| m.is_dir() && m.uid() == uid() && m.permissions().mode() & 0o777 == 0o700)
}

/// The runtime directory: an absolute `XDG_RUNTIME_DIR`, otherwise systemd-logind's
/// `/run/user/<uid>`. MCP clients such as Claude Desktop may start servers without the
/// variable, so both sides must resolve the same directory.
fn runtime_dir(runtime: Option<&std::ffi::OsStr>, fallback: &Path) -> Option<PathBuf> {
    match runtime {
        Some(dir) => Some(PathBuf::from(dir)).filter(|p| p.is_absolute()),
        None => fallback.is_dir().then(|| fallback.to_path_buf()),
    }
}

/// `<runtime directory>/siflux`, created when `create` is set.
pub fn directory(runtime: Option<&std::ffi::OsStr>, create: bool) -> Result<PathBuf> {
    resolve(runtime, &PathBuf::from(format!("/run/user/{}", uid())), create)
}

fn resolve(runtime: Option<&std::ffi::OsStr>, fallback: &Path, create: bool) -> Result<PathBuf> {
    let runtime = runtime_dir(runtime, fallback)
        .ok_or("XDG_RUNTIME_DIR is not set. Start SiFlux and the MCP client from your desktop session.")?;
    if !private(&runtime) {
        return Err("XDG_RUNTIME_DIR must be a private directory owned by you (mode 0700).".into());
    }
    let dir = runtime.join("siflux");
    if fs::symlink_metadata(&dir).is_err() {
        if !create {
            return Err("SiFlux is not running or its MCP bridge is off.".into());
        }
        fs::DirBuilder::new().mode(0o700).create(&dir)?;
    }
    // Messages may reach MCP clients, so they name no host paths.
    if !private(&dir) {
        return Err("The SiFlux runtime directory must be private to you (mode 0700).".into());
    }
    Ok(dir)
}

use std::os::unix::fs::DirBuilderExt;

/// The socket of a running window, checked before connecting.
pub fn socket(runtime: Option<&std::ffi::OsStr>) -> Result<PathBuf> {
    let path = directory(runtime, false)?.join(SOCKET);
    let meta = fs::symlink_metadata(&path).map_err(|_| "SiFlux is not running or its MCP bridge is off.")?;
    if !meta.file_type().is_socket() || meta.uid() != uid() {
        return Err("The SiFlux bridge socket is not owned by you.".into());
    }
    Ok(path)
}

/// Reads one newline-terminated line of at most `limit` bytes.
pub fn read_line(reader: &mut impl BufRead, limit: u64) -> io::Result<Option<Vec<u8>>> {
    let mut line = Vec::new();
    if reader.by_ref().take(limit + 1).read_until(b'\n', &mut line)? == 0 {
        return Ok(None);
    }
    if line.last() != Some(&b'\n') || line.len() as u64 > limit {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "Message too large or unterminated"));
    }
    Ok(Some(line))
}

pub fn write_line(writer: &mut impl Write, value: &Value) -> io::Result<()> {
    let mut line = serde_json::to_vec(value)?;
    line.push(b'\n');
    writer.write_all(&line)?;
    writer.flush()
}

/// Tools offered by `siflux mcp`. Every call goes to the open window.
pub fn tools() -> Value {
    let mut proposal = crate::assistant::api::schema();
    // MCP clients show terminal commands in their own chat; proposals carry project changes only.
    proposal["properties"].as_object_mut().expect("reply schema has properties").remove("commands");
    proposal["required"].as_array_mut().expect("reply schema lists required fields").retain(|f| f != "commands");
    proposal["properties"]["revision"] = json!({"type":"string",
        "description":"The revision returned by get_project. Stale revisions are refused."});
    proposal["properties"]["action"] = json!({"type":"string","enum":["none"]});
    proposal["required"].as_array_mut().expect("reply schema lists required fields").push(json!("revision"));
    json!([
        {"name":"get_project","title":"Read the open SiFlux project",
         "description":"Returns the board, firmware files, wiring, part library, editing rules and the revision \
            of the project open in SiFlux. The first call of a connection asks the user in SiFlux for permission.",
         "inputSchema":{"type":"object","properties":{},"additionalProperties":false},
         "annotations":{"readOnlyHint":true,"openWorldHint":false}},
        {"name":"propose_changes","title":"Propose changes for review in SiFlux",
         "description":"Opens firmware and wiring changes for review in the SiFlux window. Give full \
            replacements of changed existing firmware files only, wiring deltas as get_project describes, \
            empty arrays for unused fields, contact 0 and action none. Nothing changes until the user \
            accepts. Returns a proposal number for review_status.",
         "inputSchema":proposal,
         "annotations":{"readOnlyHint":false,"destructiveHint":false,"idempotentHint":false,"openWorldHint":false}},
        {"name":"review_status","title":"Check a proposal",
         "description":"Reports whether the user accepted, rejected or is still reviewing a proposal.",
         "inputSchema":{"type":"object","properties":{"proposal":{"type":"integer","minimum":1}},
            "required":["proposal"],"additionalProperties":false},
         "annotations":{"readOnlyHint":true,"openWorldHint":false}}
    ])
}

/// One tool call waiting for the window.
pub struct Call {
    pub connection: u64,
    /// The name the client reported. Untrusted, shown as such.
    pub client: String,
    pub tool: String,
    pub arguments: Value,
    received: Instant,
    reply: SyncSender<Value>,
}

impl Call {
    pub fn new(connection: u64, client: String, tool: String, arguments: Value) -> (Self, Receiver<Value>) {
        let (reply, answer) = mpsc::sync_channel(1);
        (Self { connection, client, tool, arguments, received: Instant::now(), reply }, answer)
    }

    pub fn ok(self, value: Value) {
        let _ = self.reply.send(json!({"ok":value}));
    }

    pub fn fail(self, message: impl Into<String>) {
        let _ = self.reply.send(json!({"error":message.into()}));
    }

    pub fn expired(&self) -> bool {
        self.received.elapsed() >= WAIT
    }
}

pub enum Event {
    Call(Call),
    Closed(u64),
}

/// Shows client names as plain, short text.
fn client_name(value: &Value) -> String {
    let name = value.as_str().unwrap_or_default().trim();
    let name: String = name.chars().filter(|c| !c.is_control()).take(64).collect();
    if name.is_empty() { "An MCP client".into() } else { name }
}

fn serve(mut stream: UnixStream, connection: u64, events: Sender<Event>, ctx: Context) -> io::Result<()> {
    let mut reader = BufReader::new(stream.try_clone()?);
    while let Some(line) = read_line(&mut reader, REQUEST)? {
        let request: Value = match serde_json::from_slice(&line) {
            Ok(request) => request,
            Err(_) => {
                write_line(&mut stream, &json!({"error":"Malformed bridge request"}))?;
                continue;
            }
        };
        let (Some(tool), true) = (request["tool"].as_str(), request["arguments"].is_object()) else {
            write_line(&mut stream, &json!({"error":"Malformed bridge request"}))?;
            continue;
        };
        let (call, answer) =
            Call::new(connection, client_name(&request["client"]), tool.into(), request["arguments"].clone());
        if events.send(Event::Call(call)).is_err() {
            break;
        }
        ctx.request_repaint();
        let answer = answer.recv_timeout(WAIT).unwrap_or_else(
            |_| json!({"error":"SiFlux did not answer in time. Check the SiFlux window and try again."}),
        );
        write_line(&mut stream, &answer)?;
    }
    Ok(())
}

struct Listener {
    path: PathBuf,
    socket: Arc<UnixListener>,
    stop: Arc<AtomicBool>,
    open: Arc<Mutex<Vec<(u64, UnixStream)>>>,
    accept: JoinHandle<()>,
}

pub struct Proposal {
    pub id: u64,
    pub base: crate::Project,
    pub next: crate::Project,
}

#[derive(Default)]
pub struct Bridge {
    /// The user turned the bridge on in Preferences.
    pub enabled: bool,
    pub error: Option<String>,
    listener: Option<Listener>,
    events: Option<Receiver<Event>>,
    /// Connections the user allowed, with the project they were allowed to read.
    pub approved: Vec<(u64, String)>,
    pub denied: Vec<u64>,
    /// The connection the access dialog asks about.
    pub asking: Option<u64>,
    pub parked: Vec<Call>,
    pub proposal: Option<Proposal>,
    pub proposals: u64,
    #[cfg(test)]
    pub runtime: Option<PathBuf>,
}

impl Drop for Bridge {
    fn drop(&mut self) {
        self.stop();
    }
}

impl Bridge {
    pub fn listening(&self) -> bool {
        self.listener.is_some()
    }

    pub fn connections(&self) -> usize {
        self.listener.as_ref().map_or(0, |l| l.open.lock().map_or(0, |open| open.len()))
    }

    pub fn path(&self) -> Option<&Path> {
        self.listener.as_ref().map(|l| l.path.as_path())
    }

    /// Starts listening once when enabled. A failure is kept until the
    /// preference is applied again, so nothing retries in the background.
    pub fn ensure(&mut self, allowed: bool, ctx: &Context) {
        if !(self.enabled && allowed) {
            self.stop();
            return;
        }
        if self.listener.is_none()
            && self.error.is_none()
            && let Err(e) = self.start(ctx)
        {
            self.error = Some(e.to_string());
        }
    }

    fn start(&mut self, ctx: &Context) -> Result<()> {
        #[cfg(test)]
        let runtime = self.runtime.clone().map(PathBuf::into_os_string);
        #[cfg(not(test))]
        let runtime = std::env::var_os("XDG_RUNTIME_DIR");
        let path = directory(runtime.as_deref(), true)?.join(SOCKET);
        if let Ok(meta) = fs::symlink_metadata(&path) {
            if !meta.file_type().is_socket() || meta.uid() != uid() {
                return Err("The SiFlux bridge path exists and is not a SiFlux socket.".into());
            }
            if UnixStream::connect(&path).is_ok() {
                return Err("Another SiFlux window already accepts MCP clients.".into());
            }
            fs::remove_file(&path)?;
        }
        let socket = Arc::new(UnixListener::bind(&path)?);
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600))?;
        let (send, events) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let open: Arc<Mutex<Vec<(u64, UnixStream)>>> = Arc::default();
        let accept = {
            let (socket, stop, open, ctx) = (socket.clone(), stop.clone(), open.clone(), ctx.clone());
            thread::Builder::new().name("siflux-bridge".into()).spawn(move || {
                let mut next = 0;
                for stream in socket.incoming() {
                    if stop.load(Ordering::Relaxed) {
                        break;
                    }
                    let Ok(mut stream) = stream else { continue };
                    // The socket mode already excludes other users; check the peer anyway.
                    if peer_uid(&stream).ok() != Some(uid()) {
                        continue;
                    }
                    let Ok(mut list) = open.lock() else { break };
                    if list.len() >= CONNECTIONS {
                        let _ =
                            write_line(&mut stream, &json!({"error":"Two MCP clients are already connected."}));
                        continue;
                    }
                    next += 1;
                    let Ok(copy) = stream.try_clone() else { continue };
                    list.push((next, copy));
                    drop(list);
                    let (send, open, ctx, id) = (send.clone(), open.clone(), ctx.clone(), next);
                    let _ = thread::Builder::new().name("siflux-bridge-client".into()).spawn(move || {
                        let _ = serve(stream, id, send.clone(), ctx.clone());
                        if let Ok(mut list) = open.lock() {
                            list.retain(|(other, _)| *other != id);
                        }
                        let _ = send.send(Event::Closed(id));
                        ctx.request_repaint();
                    });
                }
            })?
        };
        self.listener = Some(Listener { path, socket, stop, open, accept });
        self.events = Some(events);
        Ok(())
    }

    pub fn stop(&mut self) {
        let Some(listener) = self.listener.take() else { return };
        listener.stop.store(true, Ordering::Relaxed);
        // SAFETY: the descriptor stays open while `socket` is alive. Shutdown
        // wakes the blocking accept, which then sees the stop flag.
        unsafe {
            libc::shutdown(listener.socket.as_raw_fd(), libc::SHUT_RDWR);
        }
        let _ = listener.accept.join();
        if let Ok(open) = listener.open.lock() {
            for (_, stream) in open.iter() {
                let _ = stream.shutdown(std::net::Shutdown::Both);
            }
        }
        let _ = fs::remove_file(&listener.path);
        self.events = None;
        for call in self.parked.drain(..) {
            call.fail("The SiFlux bridge was turned off.");
        }
        self.approved.clear();
        self.denied.clear();
        self.asking = None;
    }

    /// The next event from a connection, without waiting.
    pub fn next(&mut self) -> Option<Event> {
        self.events.as_ref()?.try_recv().ok()
    }

    pub fn allowed(&self, connection: u64, project: &str) -> bool {
        self.approved.iter().any(|(id, name)| *id == connection && name == project)
    }

    pub fn decide(&mut self, connection: u64, allow: bool, project: &str) -> Vec<Call> {
        self.asking = None;
        if allow {
            self.approved.retain(|(id, _)| *id != connection);
            self.approved.push((connection, project.into()));
        } else {
            self.denied.push(connection);
        }
        let (calls, rest) = std::mem::take(&mut self.parked).into_iter().partition(|c| c.connection == connection);
        self.parked = rest;
        calls
    }

    pub fn closed(&mut self, connection: u64) {
        self.approved.retain(|(id, _)| *id != connection);
        self.denied.retain(|id| *id != connection);
        self.parked.retain(|c| c.connection != connection);
        if self.asking == Some(connection) {
            self.asking = None;
        }
    }
}

/// A stable digest of what a proposal is based on.
pub fn revision(project: &crate::Project, board: &str) -> String {
    let bytes = serde_json::to_vec(&json!([project, board])).unwrap_or_default();
    let digest = ring::digest::digest(&ring::digest::SHA256, &bytes);
    digest.as_ref()[..12].iter().map(|b| format!("{b:02x}")).collect()
}

/// The MCP client configuration for this executable.
pub fn setup() -> String {
    let command = std::env::current_exe()
        .ok()
        .and_then(|p| p.to_str().map(str::to_owned))
        .unwrap_or_else(|| "siflux".into());
    serde_json::to_string_pretty(&json!({"mcpServers":{"siflux":{"command":command,"args":["mcp"]}}}))
        .unwrap_or_default()
}

/// Editing rules for external clients. Proposals are reviewed, never run.
const RULES: &str = "Propose full replacements of changed existing firmware files only. AGENTS.md is read-only \
    guidance. Only edit wiring when project.graph is present. Use empty arrays for unused fields, contact 0 and \
    action none. Builds, simulations and uploads stay with the user in SiFlux.";

impl crate::App {
    /// Answers bridge calls on the UI thread. Runs only when a connection sent something.
    pub fn poll_bridge(&mut self, ctx: &Context) {
        self.bridge.ensure(!self.ai_disabled, ctx);
        while let Some(event) = self.bridge.next() {
            match event {
                Event::Closed(connection) => self.bridge.closed(connection),
                Event::Call(call) => self.bridge_call(call),
            }
        }
        self.bridge.parked.retain(|call| !call.expired());
        // A closed access dialog without a decision denies the connection.
        if let Some(connection) = self.bridge.asking
            && !matches!(self.dialog, Some(crate::Dialog::BridgeAccess { .. }))
        {
            self.decide_bridge(connection, false);
        }
        if self.bridge.asking.is_none()
            && self.dialog.is_none()
            && let Some(call) = self.bridge.parked.first()
        {
            self.bridge.asking = Some(call.connection);
            let client = call.client.clone();
            self.dialog = Some(crate::Dialog::BridgeAccess { connection: call.connection, client });
        }
    }

    pub fn decide_bridge(&mut self, connection: u64, allow: bool) {
        let name = self.project.name.clone();
        for call in self.bridge.decide(connection, allow, &name) {
            if allow {
                self.bridge_call(call);
            } else {
                call.fail("Access declined in SiFlux. Reconnect the MCP client to ask again.");
            }
        }
    }

    pub fn bridge_call(&mut self, call: Call) {
        if self.ai_disabled {
            return call.fail("AI features are disabled in SiFlux.");
        }
        if self.bridge.denied.contains(&call.connection) {
            return call.fail("Access declined in SiFlux. Reconnect the MCP client to ask again.");
        }
        if !self.bridge.allowed(call.connection, &self.project.name) {
            // Asked when no other dialog is open; see poll_bridge.
            return self.bridge.parked.push(call);
        }
        let result = match call.tool.as_str() {
            "get_project" => self.bridge_project(),
            "propose_changes" => self.bridge_propose(&call.arguments, &call.client),
            "review_status" => self.bridge_status(&call.arguments),
            _ => Err("Unknown tool".into()),
        };
        match result {
            Ok(value) => call.ok(value),
            Err(e) => call.fail(e.to_string()),
        }
    }

    fn bridge_project(&mut self) -> Result<Value> {
        if !self.finish_fields() {
            return Err("Finish the circuit edit in SiFlux first.".into());
        }
        let (mut data, wiring) = crate::assistant::context(&self.project, &self.board)?;
        data["revision"] = json!(revision(&self.project, &self.board));
        data["rules"] = json!(format!("{RULES} {wiring}").trim_end());
        let text = data.to_string();
        if text.len() as u64 > RESPONSE / 2 {
            return Err("The project exceeds the bridge limit of 2 MB.".into());
        }
        if crate::assistant::sensitive(&text) {
            return Err("The project may contain a credential or local path. Remove it in SiFlux first.".into());
        }
        Ok(data)
    }

    fn bridge_propose(&mut self, arguments: &Value, client: &str) -> Result<Value> {
        if self.dialog.is_some() || self.agent.pending.is_some() || self.agent.busy() || self.monitor.busy() {
            return Err("SiFlux is busy with another dialog, review or run. Try again shortly.".into());
        }
        if !self.finish_fields() {
            return Err("Finish the circuit edit in SiFlux first.".into());
        }
        let mut reply = arguments.clone();
        if reply.get("commands").is_some() {
            return Err(
                "propose_changes takes project changes only. Show terminal commands in your own client.".into()
            );
        }
        let based = reply.as_object_mut().and_then(|fields| fields.remove("revision"));
        if based.as_ref().and_then(Value::as_str) != Some(&revision(&self.project, &self.board)) {
            return Err("The project changed since get_project. Read it again and rebase the proposal.".into());
        }
        let (next, diff) = self
            .project
            .review(&reply.to_string(), self.canvas.free)
            .map_err(|e| format!("Proposal refused. {e}"))?;
        self.bridge.proposals += 1;
        let id = self.bridge.proposals;
        let diff = format!("Proposal {id} from {client} (name reported by the client)\n{diff}");
        let base = self.project.clone();
        if next.graph != self.project.graph {
            self.review_wiring(next.clone(), diff, None)?;
        } else {
            self.dialog = Some(crate::Dialog::Review(base.clone(), next.clone(), diff));
        }
        self.notice = format!("Review proposal {id} from {client}");
        self.bridge.proposal = Some(Proposal { id, base, next });
        Ok(json!({"proposal":id,"state":"pending_review"}))
    }

    fn bridge_status(&self, arguments: &Value) -> Result<Value> {
        let id = arguments["proposal"].as_u64();
        let proposal =
            self.bridge.proposal.as_ref().filter(|p| Some(p.id) == id).ok_or("Unknown or older proposal.")?;
        let reviewing = matches!(&self.dialog, Some(crate::Dialog::Review(_, next, _)) if *next == proposal.next)
            || self.agent.pending.as_ref().is_some_and(|p| p.proposes(&proposal.next));
        let state = if reviewing {
            "pending_review"
        } else if self.project == proposal.next
            || self.undo_review.as_ref().is_some_and(|(_, after)| *after == proposal.next)
        {
            "accepted"
        } else if self.project == proposal.base {
            "rejected"
        } else {
            "closed"
        };
        Ok(json!({"proposal":proposal.id,"state":state}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn enabled(dir: &Path) -> Bridge {
        let mut bridge = Bridge::default();
        (bridge.enabled, bridge.runtime) = (true, Some(dir.to_owned()));
        bridge
    }

    fn runtime() -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "siflux-bridge-{}-{:?}",
            std::process::id(),
            thread::current().id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::DirBuilder::new().mode(0o700).create(&dir).unwrap();
        dir
    }

    #[test]
    fn runtime_directory_must_be_private() {
        let missing = Path::new("/nonexistent/run/user");
        assert!(resolve(None, missing, false).unwrap_err().to_string().contains("XDG_RUNTIME_DIR"));
        assert!(directory(Some("relative".as_ref()), false).is_err());
        let dir = runtime();
        // Without the variable, the per-user runtime directory is used and checked the same way.
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).unwrap();
        assert!(resolve(None, &dir, true).unwrap_err().to_string().contains("0700"));
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
        assert_eq!(resolve(None, &dir, true).unwrap(), dir.join("siflux"));
        fs::remove_dir(dir.join("siflux")).unwrap();
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).unwrap();
        assert!(directory(Some(dir.as_os_str()), true).unwrap_err().to_string().contains("0700"));
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
        let made = directory(Some(dir.as_os_str()), true).unwrap();
        assert_eq!(fs::metadata(&made).unwrap().permissions().mode() & 0o777, 0o700);
        assert!(socket(Some(dir.as_os_str())).unwrap_err().to_string().contains("not running"));
        let empty = dir.join("empty");
        fs::DirBuilder::new().mode(0o700).create(&empty).unwrap();
        assert!(directory(Some(empty.as_os_str()), false).unwrap_err().to_string().contains("not running"));
        fs::write(made.join(SOCKET), "").unwrap();
        assert!(socket(Some(dir.as_os_str())).unwrap_err().to_string().contains("not owned"));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn lines_are_bounded() {
        assert_eq!(read_line(&mut &b"{}\nrest"[..], 8).unwrap().unwrap(), b"{}\n");
        assert!(read_line(&mut &b""[..], 8).unwrap().is_none());
        assert!(read_line(&mut &b"no newline"[..], 64).is_err());
        assert!(read_line(&mut &b"0123456789\n"[..], 8).is_err());
    }

    #[test]
    fn tools_describe_reviewed_proposals_only() {
        let tools = tools();
        let names = tools.as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect::<Vec<_>>();
        assert_eq!(names, ["get_project", "propose_changes", "review_status"]);
        let schema = &tools[1]["inputSchema"];
        assert_eq!(schema["properties"]["action"]["enum"], json!(["none"]));
        assert!(schema["required"].as_array().unwrap().contains(&json!("revision")));
        assert!(!schema.to_string().contains("$ref"));
        assert!(schema["properties"].get("commands").is_none());
        assert!(!schema["required"].as_array().unwrap().contains(&json!("commands")));
    }

    #[test]
    fn socket_serves_one_call_at_a_time_and_stops_cleanly() {
        let ctx = Context::default();
        let dir = runtime();
        let mut bridge = enabled(&dir);
        bridge.ensure(true, &ctx);
        assert!(bridge.listening(), "{:?}", bridge.error);
        let path = socket(Some(dir.as_os_str())).unwrap();
        assert_eq!(fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        // A second window refuses to take over the socket.
        let mut other = enabled(&dir);
        other.ensure(true, &ctx);
        assert!(other.error.as_deref().unwrap().contains("Another SiFlux window"));
        drop(other);
        assert!(path.exists());

        let mut client = UnixStream::connect(&path).unwrap();
        assert_eq!(peer_uid(&client).unwrap(), uid());
        write_line(&mut client, &json!({"tool":"get_project","arguments":{},"client":"Test\u{7}Client"})).unwrap();
        let call = loop {
            if let Some(Event::Call(call)) = bridge.next() {
                break call;
            }
            thread::sleep(Duration::from_millis(5));
        };
        // The second window's probe was connection 1.
        assert_eq!((call.connection, call.client.as_str(), call.tool.as_str()), (2, "TestClient", "get_project"));
        call.ok(json!({"revision":"r"}));
        let mut reader = BufReader::new(client.try_clone().unwrap());
        let line = read_line(&mut reader, RESPONSE).unwrap().unwrap();
        assert_eq!(serde_json::from_slice::<Value>(&line).unwrap(), json!({"ok":{"revision":"r"}}));
        client.write_all(b"not json\n").unwrap();
        let line = read_line(&mut reader, RESPONSE).unwrap().unwrap();
        assert!(String::from_utf8_lossy(&line).contains("Malformed"));
        // Two connections at most.
        let _second = UnixStream::connect(&path).unwrap();
        let third = UnixStream::connect(&path).unwrap();
        let line = read_line(&mut BufReader::new(third), RESPONSE).unwrap().unwrap();
        assert!(String::from_utf8_lossy(&line).contains("already connected"));
        assert_eq!(bridge.connections(), 2);

        bridge.stop();
        assert!(!path.exists() && !bridge.listening());
        assert!(read_line(&mut reader, RESPONSE).unwrap().is_none(), "open connections are closed");
        fs::remove_dir_all(dir).unwrap();
    }
}
