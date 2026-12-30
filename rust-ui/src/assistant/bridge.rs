//! Opt-in local bridge between MCP clients and the running window. `siflux mcp`
//! speaks MCP on stdio and forwards tool calls over a private local endpoint
//! (Unix domain socket on Linux/macOS, per-user named pipe on Windows). Only processes of the same user may connect. The
//! user approves each connection before it can read or change the open project,
//! and can undo every change. It can build and simulate a project that the user trusts, and upload it to a
//! board once the user allows that. The user can turn each of these questions off, see [`Rules`].
mod runs;
#[cfg_attr(windows, path = "bridge/windows.rs")]
pub mod socket;

use runs::MOST_SECONDS;
pub use runs::Runs;

use crate::{
    Result,
    assistant::{api, calculate},
};
use eframe::egui::Context;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use socket::{Socket, Stream};
use std::{
    hash::{BuildHasher, RandomState},
    io::{self, BufRead, BufReader, Read, Write},
    path::Path,
    sync::{
        Arc, LazyLock, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, Sender, SyncSender},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

/// A change with full firmware replacements and wiring fits comfortably.
pub const REQUEST: u64 = 2 * 1024 * 1024;
pub const RESPONSE: u64 = 4 * 1024 * 1024;
/// How long a call may wait for the user, for example to approve access.
pub const WAIT: Duration = Duration::from_secs(170);
pub const CONNECTIONS: usize = 2;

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

/// The tools, as `tools` describes them.
pub const TOOLS: [&str; 5] = ["get_project", "analyze_circuit", "change_project", "run_project", UPLOAD];
const UPLOAD: &str = "upload_project";

/// Tools offered by `siflux mcp`. Every call goes to the open window.
pub fn tools() -> Value {
    let mut change = api::schema(false);
    // MCP clients show terminal commands in their own chat; changes are about the project only.
    api::without(&mut change, "commands");
    let revision = json!({"type":"string",
        "description":"The revision returned by get_project. Stale revisions are refused."});
    change["properties"]["revision"] = revision.clone();
    change["properties"]["action"] = json!({"type":"string","enum":["none"]});
    change["required"].as_array_mut().expect("reply schema lists required fields").push(json!("revision"));
    let mut question = api::schema(true);
    question["properties"]
        .as_object_mut()
        .expect("reply schema has properties")
        .retain(|name, _| calculate::FIELDS.contains(&name.as_str()));
    question["properties"]["revision"] = revision.clone();
    question["required"] = json!(["revision"]);
    json!([
        {"name":"get_project","title":"Read the open SiFlux project",
         "description":"Returns the board, project files, wiring, part library, editing rules and the revision \
            of the project open in SiFlux. The first call of a connection may ask the user in SiFlux for permission.",
         "inputSchema":{"type":"object","properties":{},"additionalProperties":false},
         "annotations":{"readOnlyHint":true,"openWorldHint":false}},
        {"name":"analyze_circuit","title":"Calculate the open circuit",
         "description":"Returns calculated voltages, currents and exceeded limits, and a check of every state \
            of the pins, switches and sliders, with ideal parts. calculate takes up to 8 cases; a case lists \
            states by id: low, high, input, pullup or pulldown for wired pins such as uno.D3, and on, off or a \
            number for parts. For a resistor or other part without states a number is its value, so several \
            cases compare values. Without cases, outputs are HIGH and parts as they start. Give parts, remove, \
            disconnect and connect as for change_project to calculate a change before you make it. \
            Changes nothing and proves nothing safe.",
         "inputSchema":question,
         "annotations":{"readOnlyHint":true,"openWorldHint":false}},
        {"name":"change_project","title":"Change the open SiFlux project",
         "description":"Changes project files and wiring of the project open in SiFlux. For small or localized \
            changes to existing files, prefer targeted search-and-replace entries in edits ({name, old, new}) \
            where old matches uniquely. Use files ({name, text}) to create new supported project files (such as \
            .h, .cpp, .md, .json or under src/) or for major full-file rewrites. Never put the same file in both \
            files and edits. You may edit AGENTS.md when asked. Give wiring deltas as get_project describes, \
            empty arrays for unused fields, contact 0 and action none. The change is unsaved. The user sees each \
            place and can undo it. Returns the new revision for your next change.",
         "inputSchema":change,
         "annotations":{"readOnlyHint":false,"destructiveHint":true,"idempotentHint":false,"openWorldHint":false}},
        {"name":"run_project","title":"Build or simulate the open project",
         "description":"Compiles the project open in SiFlux and, with action simulate, runs it in a simulator \
            for some seconds. Returns compiler messages, serial output, what the pins and parts did and the \
            calculated circuit at the end. Use it after your changes to see whether they work. Parts stay as \
            they start: nobody presses buttons. The first call may ask the user whether they trust the project. \
            The user sees every run and can stop it. A simulation proves nothing about a real board.",
         "inputSchema":{"type":"object","additionalProperties":false,"required":["revision","action"],
            "properties":{"revision":revision.clone(),"action":{"type":"string","enum":["build","simulate"]},
                "seconds":{"type":"integer","minimum":1,"maximum":MOST_SECONDS,
                    "description":"How long to simulate. 10 without it. A sketch without wiring \
                        that uses only the LED of the board always gets a check of 4 simulated seconds."}}},
         "annotations":{"readOnlyHint":false,"destructiveHint":false,"idempotentHint":true,"openWorldHint":false}},
        {"name":UPLOAD,"title":"Upload the open project to the real board",
         "description":"Puts the program of the project open in SiFlux on the real board of the user. Use it only \
            when the user wants the program there. SiFlux simulates the project first, checks the circuit for \
            exceeded limits and builds it. Then the user has to allow the upload in the SiFlux window, unless \
            they turned that question off, so tell them to look there. Afterwards SiFlux \
            reads for 10 seconds what the board prints and returns it. Write the rate in Serial.begin as a \
            number. You see nothing else of the board, so ask the user what LEDs, motors or sensors do. The real \
            parts must be wired as in the drawing. If it is not done yet, call it again with the same arguments.",
         "inputSchema":{"type":"object","additionalProperties":false,"required":["revision"],
            "properties":{"revision":revision}},
         "annotations":{"readOnlyHint":false,"destructiveHint":true,"idempotentHint":false,"openWorldHint":false}}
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

    fn age(&self) -> Duration {
        self.received.elapsed()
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

/// Sends the answers in the order of the requests, each as soon as it is there.
fn answer(mut stream: Stream, answers: Receiver<Receiver<Value>>) -> io::Result<()> {
    for answer in answers {
        let answer = answer.recv_timeout(WAIT).unwrap_or_else(
            |_| json!({"error":"SiFlux did not answer in time. Check the SiFlux window and try again."}),
        );
        write_line(&mut stream, &answer)?;
    }
    Ok(())
}

/// Reads requests until the client is gone, also while one of them waits for the user.
fn serve(stream: Stream, connection: u64, events: Sender<Event>, ctx: Context) -> io::Result<()> {
    let mut reader = BufReader::new(stream.try_clone()?);
    let (answers, waiting) = mpsc::sync_channel(1);
    thread::Builder::new().name("siflux-bridge-answer".into()).spawn(move || answer(stream, waiting))?;
    while let Some(line) = read_line(&mut reader, REQUEST)? {
        let request: Value = serde_json::from_slice(&line).unwrap_or_default();
        let (Some(tool), true) = (request["tool"].as_str(), request["arguments"].is_object()) else {
            let (reply, answer) = mpsc::sync_channel(1);
            let _ = reply.send(json!({"error":"Malformed bridge request"}));
            if answers.send(answer).is_err() {
                break;
            }
            continue;
        };
        let (call, answer) =
            Call::new(connection, client_name(&request["client"]), tool.into(), request["arguments"].clone());
        if answers.send(answer).is_err() || events.send(Event::Call(call)).is_err() {
            break;
        }
        ctx.request_repaint();
    }
    Ok(())
}

struct Listener {
    socket: Arc<Socket>,
    stop: Arc<AtomicBool>,
    open: Arc<Mutex<Vec<(u64, Stream)>>>,
    accept: JoinHandle<()>,
}

/// What the user lets every external app do without a question.
#[derive(Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Rules {
    /// Read and change the open project.
    pub edit: bool,
    /// Build projects that were made here. Others still need the trust of the user first.
    pub build: bool,
    /// Upload to the board that the user chose.
    pub upload: bool,
}

#[derive(Default)]
pub struct Bridge {
    /// The user turned the bridge on.
    pub enabled: bool,
    pub rules: Rules,
    /// The last upload failed, or one of an app was stopped, so the user has to click before the next one.
    pub wary: bool,
    pub error: Option<String>,
    listener: Option<Listener>,
    events: Option<Receiver<Event>>,
    /// Connections that made a request, with the names they reported.
    pub clients: Vec<(u64, String)>,
    /// Connections the user allowed. Another project needs a new answer.
    pub approved: Vec<u64>,
    pub denied: Vec<u64>,
    /// The connection that the bar below the header asks about, until the user decides or it closes.
    pub asking: Option<u64>,
    pub parked: Vec<Call>,
    /// Calls that wait until the user lets go of a part.
    held: Vec<Call>,
    pub runs: Runs,
    #[cfg(test)]
    pub runtime: Option<std::path::PathBuf>,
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
        self.listener.as_ref().map(|l| l.socket.path())
    }

    /// Starts listening once when enabled. A failure is kept until the
    /// user turns it on again, so nothing retries in the background.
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
        let runtime = self.runtime.clone().map(std::path::PathBuf::into_os_string);
        #[cfg(all(not(test), target_os = "linux"))]
        let runtime = std::env::var_os("XDG_RUNTIME_DIR");
        #[cfg(all(not(test), not(target_os = "linux")))]
        let runtime: Option<std::ffi::OsString> = None;
        let socket = Arc::new(Socket::listen(runtime.as_deref())?);
        let (send, events) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let open: Arc<Mutex<Vec<(u64, Stream)>>> = Arc::default();
        let accept = {
            let (socket, stop, open, ctx) = (socket.clone(), stop.clone(), open.clone(), ctx.clone());
            thread::Builder::new().name("siflux-bridge".into()).spawn(move || {
                let mut next = 0;
                loop {
                    let stream = socket.accept();
                    if stop.load(Ordering::Relaxed) {
                        break;
                    }
                    let Ok(mut stream) = stream else {
                        thread::sleep(Duration::from_millis(10));
                        continue;
                    };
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
                    ctx.request_repaint();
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
        self.listener = Some(Listener { socket, stop, open, accept });
        self.events = Some(events);
        Ok(())
    }

    pub fn stop(&mut self) {
        let Some(listener) = self.listener.take() else { return };
        listener.stop.store(true, Ordering::Relaxed);
        // Wakes the waiting accept, which then sees the stop flag.
        listener.socket.close();
        let _ = listener.accept.join();
        if let Ok(open) = listener.open.lock() {
            for (_, stream) in open.iter() {
                let _ = stream.shutdown(std::net::Shutdown::Both);
            }
        }
        self.events = None;
        let waiting = self.parked.drain(..).chain(self.held.drain(..));
        for call in waiting.chain(std::mem::take(&mut self.runs).calls()) {
            call.fail("External apps were turned off in SiFlux.");
        }
        self.clients.clear();
        self.approved.clear();
        self.denied.clear();
        self.asking = None;
    }

    /// The next event from a connection, without waiting.
    pub fn next(&mut self) -> Option<Event> {
        self.events.as_ref()?.try_recv().ok()
    }

    pub fn allowed(&self, connection: u64) -> bool {
        self.approved.contains(&connection)
    }

    /// The connection that waits for the user, and the name it reported.
    pub fn asks(&self) -> Option<(u64, &str)> {
        let client = self.clients.iter().find(|(id, _)| Some(*id) == self.asking)?;
        Some((client.0, &client.1))
    }

    pub fn decide(&mut self, connection: u64, allow: bool) -> Vec<Call> {
        self.asking = None;
        if allow {
            self.approved.push(connection);
        } else {
            self.denied.push(connection);
        }
        let (calls, rest) = std::mem::take(&mut self.parked).into_iter().partition(|c| c.connection == connection);
        self.parked = rest;
        calls
    }

    pub fn closed(&mut self, connection: u64) {
        self.clients.retain(|(id, _)| *id != connection);
        self.approved.retain(|id| *id != connection);
        self.denied.retain(|id| *id != connection);
        self.parked.retain(|c| c.connection != connection);
        self.held.retain(|c| c.connection != connection);
        self.runs.closed(connection);
        if self.asking == Some(connection) {
            self.asking = None;
        }
    }
}

/// A digest of what a change is based on. Hidden values have other numbers after a restart, so a
/// change from before does not fit any more.
pub fn revision(project: &crate::Project, board: embedded_lab::desktop::Board) -> String {
    static RUN: LazyLock<u64> = LazyLock::new(|| RandomState::new().hash_one(0));
    let bytes = serde_json::to_vec(&json!([*RUN, project, board])).unwrap_or_default();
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

/// A calculation for an external client. Large circuits take seconds, so the window does not wait.
struct Question {
    project: crate::Project,
    free: bool,
    fields: Value,
}

impl Question {
    fn answer(self, call: Call) {
        // Without a thread the call is dropped, and the connection reports that.
        let _ = thread::Builder::new().name("siflux-calculate".into()).spawn(move || {
            match calculate::answer(&self.project, &self.fields, self.free) {
                Ok(value) if value.to_string().len() as u64 > RESPONSE / 2 => {
                    call.fail("The calculated values exceed the bridge limit of 2 MB. Ask for fewer cases.");
                }
                Ok(value) => call.ok(value),
                Err(e) => call.fail(e.to_string()),
            }
        });
    }
}

/// Editing rules for external clients. Their changes are marked for the user.
const RULES: &str = "For small or localized changes to existing files, prefer targeted search-and-replace \
    entries in edits ({name, old, new}) where old matches one exact snippet uniquely (applied in order). \
    Use files ({name, text}) to create new supported project files (such as .h, .cpp, .md, .json or under src/) \
    or for major full-file rewrites. Never put the same file in both files and edits. You may edit AGENTS.md \
    when asked. Use empty arrays for unused fields, contact 0 and action none. Use analyze_circuit for voltages, \
    currents and limits instead of estimating them, also before you change wiring. After a change use \
    run_project to see whether it works, and fix what does not. Use upload_project only when the user wants \
    the program on their real board and can_upload is true.";

impl crate::App {
    /// Answers bridge calls on the UI thread. Runs only when a connection sent something.
    pub fn poll_bridge(&mut self, ctx: &Context) {
        self.bridge.ensure(!self.ai_disabled, ctx);
        while let Some(event) = self.bridge.next() {
            match event {
                Event::Closed(connection) => self.bridge.closed(connection),
                Event::Call(call) => self.bridge.held.push(call),
            }
        }
        // A part that the user moves would jump back.
        if !self.canvas.holds(ctx) {
            for call in std::mem::take(&mut self.bridge.held) {
                self.bridge_call(call);
            }
        }
        self.forget_lost_apps();
        self.poll_app_runs(ctx);
        self.bridge.parked.retain(|call| !call.expired());
        if self.bridge.asking.is_none() {
            self.bridge.asking = self.bridge.parked.first().map(|call| call.connection);
        }
    }

    pub fn decide_bridge(&mut self, connection: u64, allow: bool) {
        for call in self.bridge.decide(connection, allow) {
            if allow {
                self.bridge_call(call);
            } else {
                call.fail("Access declined in SiFlux. Reconnect the MCP client to ask again.");
            }
        }
    }

    /// Changes what external apps may do without a question. What is not allowed any more ends at once. Builds
    /// and uploads that wait for an answer go on once no window is open.
    pub fn set_app_rules(&mut self, rules: Rules) -> Result<()> {
        let old = std::mem::replace(&mut self.bridge.rules, rules);
        if let Err(error) = self.save_preferences() {
            self.bridge.rules = old;
            return Err(error);
        }
        match (old.edit, rules.edit) {
            (false, true) => {
                self.bridge.denied.clear();
                self.bridge.asking = None;
                while let Some(call) = self.bridge.parked.first() {
                    self.decide_bridge(call.connection, true);
                }
            }
            (true, false) => {
                self.bridge.approved.clear();
                self.forget_lost_apps();
            }
            _ => {}
        }
        if rules.build && !old.build {
            self.bridge.runs.forget_refusals();
        }
        if rules.upload != old.upload {
            if !rules.upload {
                self.end_app_uploads();
            }
            self.bridge.wary = false;
        }
        Ok(())
    }

    pub fn bridge_call(&mut self, call: Call) {
        if self.ai_disabled {
            return call.fail("AI features are disabled in SiFlux.");
        }
        self.bridge.clients.retain(|(id, _)| *id != call.connection);
        self.bridge.clients.push((call.connection, call.client.clone()));
        if self.bridge.denied.contains(&call.connection) {
            return call.fail("Access declined in SiFlux. Reconnect the MCP client to ask again.");
        }
        if !self.bridge.allowed(call.connection) {
            if !self.bridge.rules.edit {
                // One app after the other is asked about; see poll_bridge.
                return self.bridge.parked.push(call);
            }
            self.bridge.approved.push(call.connection);
        }
        let result = match call.tool.as_str() {
            "get_project" => self.bridge_project(),
            "analyze_circuit" => match self.bridge_question(&call.arguments) {
                Ok(question) => return question.answer(call),
                Err(e) => Err(e),
            },
            "change_project" => self.bridge_change(&call.arguments, &call.client),
            "run_project" | UPLOAD => return self.bridge.runs.asked(call),
            _ => Err("Unknown tool".into()),
        };
        match result {
            Ok(value) => call.ok(value),
            Err(e) => {
                let keys = self.agent.keys.in_use().collect();
                let mut cover = self.agent.hidden.cover(keys, !self.agent.hides_secrets());
                call.fail(cover.text("", &e.to_string()))
            }
        }
    }

    fn bridge_project(&mut self) -> Result<Value> {
        if !self.finish_fields() {
            return Err("Finish the circuit edit in SiFlux first.".into());
        }
        let (mut data, wiring) = crate::assistant::context(&self.project, self.board())?;
        data["revision"] = json!(revision(&self.project, self.board()));
        data["can_upload"] = json!(crate::assistant::uploads::possible(self.board()).is_ok());
        let run = self.last_run();
        let mut cover = self.agent.hidden.cover(self.agent.keys.in_use().collect(), !self.agent.hides_secrets());
        cover.project(&mut data);
        if let Some(run) = run {
            data["last_run"] = run.shared(&mut cover);
        }
        let hidden = if cover.any() { crate::assistant::hide::GUIDANCE } else { "" };
        let note = cover.note();
        data["rules"] = json!(format!("{RULES} {hidden} {wiring}").trim_end());
        let text = data.to_string();
        if text.len() as u64 > RESPONSE / 2 {
            return Err("The project exceeds the bridge limit of 2 MB.".into());
        }
        if let Some(note) = note {
            self.notice = note;
        }
        Ok(data)
    }

    fn bridge_question(&mut self, arguments: &Value) -> Result<Question> {
        if !self.finish_fields() {
            return Err("Finish the circuit edit in SiFlux first.".into());
        }
        let fields = self.current(arguments)?;
        Ok(Question { project: self.project.clone(), free: self.canvas.free, fields })
    }

    /// The arguments without their revision, if that is the open one.
    fn current(&self, arguments: &Value) -> Result<Value> {
        let mut fields = arguments.clone();
        let based = fields.as_object_mut().and_then(|fields| fields.remove("revision"));
        if based.as_ref().and_then(Value::as_str) != Some(&revision(&self.project, self.board())) {
            return Err("The project changed since get_project. Read it again.".into());
        }
        Ok(fields)
    }

    /// Nothing is lost by closing the setup window, which would be in the way.
    fn close_app_setup(&mut self) {
        if matches!(&self.dialog, Some(crate::Dialog::ExternalApps(external)) if external.back.is_none()) {
            self.dialog = None;
        }
    }

    fn bridge_change(&mut self, arguments: &Value, client: &str) -> Result<Value> {
        self.close_app_setup();
        let busy = self.monitor.busy() || self.upload_busy() || self.agent.uploads.busy();
        if busy || self.dialog.is_some() || self.agent.busy() {
            return Err(
                "SiFlux is busy with a dialog, another assistant, a run or an upload. Try again shortly.".into()
            );
        }
        if !self.finish_fields() {
            return Err("Finish the circuit edit in SiFlux first.".into());
        }
        if arguments.get("commands").is_some() {
            return Err(
                "change_project takes project changes only. Show terminal commands in your own client.".into()
            );
        }
        let reply = self.current(arguments)?;
        let refused = |e: Box<dyn std::error::Error>| format!("Change refused. {e}");
        let restored = self.agent.hidden.restore(&reply.to_string(), &self.project.files)?;
        let (next, edit) = self.project.review(&restored, self.canvas.free).map_err(refused)?;
        self.accept(next, &edit).map_err(refused)?;
        self.say_changed(client);
        Ok(json!({"state":"applied, not saved","revision":revision(&self.project, self.board())}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    fn enabled(dir: &Path) -> Bridge {
        let mut bridge = Bridge::default();
        (bridge.enabled, bridge.runtime) = (true, Some(dir.to_owned()));
        bridge
    }

    #[cfg(unix)]
    fn runtime() -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("sfb-{:x}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        embedded_lab::platform::create_dir(&dir).unwrap();
        dir
    }

    #[test]
    fn lines_are_bounded() {
        assert_eq!(read_line(&mut &b"{}\nrest"[..], 8).unwrap().unwrap(), b"{}\n");
        assert!(read_line(&mut &b""[..], 8).unwrap().is_none());
        assert!(read_line(&mut &b"no newline"[..], 64).is_err());
        assert!(read_line(&mut &b"0123456789\n"[..], 8).is_err());
    }

    #[test]
    fn tools_describe_what_the_window_accepts() {
        let tools = tools();
        let names = tools.as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect::<Vec<_>>();
        assert_eq!(names, TOOLS);
        let question = &tools[1]["inputSchema"];
        assert_eq!(question["required"], json!(["revision"]));
        let fields: Vec<_> = question["properties"].as_object().unwrap().keys().collect();
        assert_eq!(fields, ["calculate", "connect", "disconnect", "parts", "remove", "revision"]);
        assert_eq!(tools[1]["annotations"]["readOnlyHint"], true);
        let schema = &tools[2]["inputSchema"];
        assert_eq!(schema["properties"]["action"]["enum"], json!(["none"]));
        assert!(schema["properties"]["edits"].is_object());
        assert!(schema["required"].as_array().unwrap().contains(&json!("edits")));
        assert!(schema["required"].as_array().unwrap().contains(&json!("revision")));
        assert!(!schema.to_string().contains("$ref"));
        assert!(schema["properties"].get("commands").is_none() && schema["properties"].get("calculate").is_none());
        assert!(!schema["required"].as_array().unwrap().contains(&json!("commands")));
    }

    #[cfg(unix)]
    #[test]
    fn socket_serves_one_call_at_a_time_and_stops_cleanly() {
        let ctx = Context::default();
        let dir = runtime();
        let mut bridge = enabled(&dir);
        bridge.ensure(true, &ctx);
        assert!(bridge.listening(), "{:?}", bridge.error);
        let path = bridge.path().unwrap().to_owned();
        let mode = std::os::unix::fs::PermissionsExt::mode(&path.metadata().unwrap().permissions());
        assert_eq!(mode & 0o777, 0o600);
        // A second window refuses to take over the socket.
        let mut other = enabled(&dir);
        other.ensure(true, &ctx);
        assert!(other.error.as_deref().unwrap().contains("Another SiFlux window"));
        drop(other);
        assert!(path.exists());

        let connect = || socket::connect(Some(dir.as_os_str())).unwrap();
        let mut client = connect();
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
        // A client that leaves while its request waits is noticed at once.
        write_line(&mut connect(), &json!({"tool":"get_project","arguments":{}})).unwrap();
        let until = Instant::now() + Duration::from_secs(5);
        while !matches!(bridge.next(), Some(Event::Closed(3))) {
            assert!(Instant::now() < until, "nobody noticed");
            thread::sleep(Duration::from_millis(5));
        }
        client.write_all(b"not json\n").unwrap();
        let line = read_line(&mut reader, RESPONSE).unwrap().unwrap();
        assert!(String::from_utf8_lossy(&line).contains("Malformed"));
        // Two connections at most.
        let _second = connect();
        let third = connect();
        let line = read_line(&mut BufReader::new(third), RESPONSE).unwrap().unwrap();
        assert!(String::from_utf8_lossy(&line).contains("already connected"));
        assert_eq!(bridge.connections(), 2);

        bridge.stop();
        assert!(!path.exists() && !bridge.listening());
        assert!(read_line(&mut reader, RESPONSE).unwrap().is_none(), "open connections are closed");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
