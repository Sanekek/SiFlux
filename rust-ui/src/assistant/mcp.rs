//! `siflux mcp`: a stdio MCP server for external clients such as Claude Desktop
//! or Cursor. It owns no project data. Every tool call is forwarded to the
//! running SiFlux window over the private bridge socket. Standard output
//! carries MCP messages only; diagnostics go to standard error.
use crate::assistant::bridge::{
    self, REQUEST, RESPONSE,
    socket::{self, Stream},
};
use serde_json::{Value, json};
use std::{
    io::{self, BufRead, BufReader, BufWriter, Write},
    process::ExitCode,
    sync::mpsc::{self, Receiver},
    thread,
    time::Duration,
};

/// Answered when the client asks for one of these in `initialize`.
const VERSIONS: &[&str] = &["2025-11-25", "2025-06-18", "2025-03-26"];
const LATEST: &str = "2025-11-25";
/// Stateless requests carry their version in `_meta`.
const MODERN: &str = "2026-07-28";
const VERSION: &str = "io.modelcontextprotocol/protocolVersion";
const CLIENT_INFO: &str = "io.modelcontextprotocol/clientInfo";
const GUIDE: &str = "Works with the project open in the SiFlux window. Call get_project first; SiFlux asks the \
    user to allow access. Calculate voltages and currents with analyze_circuit. Change files and wiring with \
    change_project using that revision. The user sees every change in SiFlux and can undo it. Then build and \
    simulate it with run_project, and fix what does not work. If the \
    user wants it on their real board, use upload_project; SiFlux asks them. No files outside the project.";

/// Sends one call to the window and returns its answer.
pub trait Link {
    fn call(&mut self, client: &str, tool: &str, arguments: &Value) -> std::result::Result<Value, String>;
}

/// The socket of the running window, connected on first use.
#[derive(Default)]
pub struct Window {
    stream: Option<(BufReader<Stream>, Stream)>,
    /// Tests use their own runtime directory instead of `XDG_RUNTIME_DIR`.
    runtime: Option<std::ffi::OsString>,
}

impl Window {
    fn connect(&self) -> std::result::Result<(BufReader<Stream>, Stream), String> {
        #[cfg(target_os = "linux")]
        let runtime = self.runtime.clone().or_else(|| std::env::var_os("XDG_RUNTIME_DIR"));
        #[cfg(not(target_os = "linux"))]
        let runtime = self.runtime.clone();
        let stream = socket::connect(runtime.as_deref())?;
        // Calls may wait for the user to approve access in the window.
        stream.set_read_timeout(Some(bridge::WAIT + Duration::from_secs(10))).map_err(|e| e.to_string())?;
        stream.set_write_timeout(Some(Duration::from_secs(10))).map_err(|e| e.to_string())?;
        let reader = BufReader::new(stream.try_clone().map_err(|e| e.to_string())?);
        Ok((reader, stream))
    }
}

impl Link for Window {
    fn call(&mut self, client: &str, tool: &str, arguments: &Value) -> std::result::Result<Value, String> {
        if self.stream.is_none() {
            self.stream = Some(self.connect()?);
        }
        let (reader, writer) = self.stream.as_mut().expect("connected above");
        let request = json!({"tool":tool,"arguments":arguments,"client":client});
        let answer = bridge::write_line(writer, &request)
            .and_then(|()| bridge::read_line(reader, RESPONSE))
            .ok()
            .flatten()
            .and_then(|line| serde_json::from_slice::<Value>(&line).ok());
        // A broken connection is never replayed: the call may have reached the window.
        let Some(answer) = answer else {
            self.stream = None;
            return Err("Lost the connection to SiFlux. Check the window before retrying.".into());
        };
        match (answer.get("ok"), answer["error"].as_str()) {
            (Some(value), None) => Ok(value.clone()),
            (_, Some(error)) => Err(error.into()),
            _ => Err("SiFlux sent an invalid answer.".into()),
        }
    }
}

fn error(id: &Value, code: i32, message: &str) -> Value {
    json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":message}})
}

/// What to call a client in SiFlux: the title it gives itself, or else its name.
fn named(info: &Value) -> String {
    let part = |key: &str| info[key].as_str().map(str::trim).filter(|name| !name.is_empty());
    match part("title").or(part("name")).unwrap_or_default() {
        "claude-ai" => "Claude Desktop".into(),
        name => name.chars().take(48).collect(),
    }
}

#[derive(Default)]
pub struct Server<L> {
    pub link: L,
    client: String,
}

impl<L: Link> Server<L> {
    pub fn new(link: L) -> Self {
        Self { link, client: String::new() }
    }

    /// Answers one message. Notifications get no answer.
    pub fn handle(&mut self, message: &Value) -> Option<Value> {
        let id = &message["id"];
        if message["jsonrpc"] != "2.0" || !message["method"].is_string() {
            return Some(error(&Value::Null, -32600, "Invalid request"));
        }
        let method = message["method"].as_str()?;
        // Notifications carry no id and get no answer.
        message.get("id")?;
        if !(id.is_i64() || id.is_u64() || id.as_str().is_some_and(|s| s.len() <= 128)) {
            return Some(error(&Value::Null, -32600, "Invalid request"));
        }
        let params = message.get("params").cloned().unwrap_or_else(|| json!({}));
        if !params.is_object() {
            return Some(error(id, -32602, "Invalid params"));
        }
        let meta = &params["_meta"];
        let modern = meta.get(VERSION).is_some();
        if modern {
            if meta[VERSION] != MODERN {
                let mut response = error(id, -32022, "Unsupported protocol version");
                response["error"]["data"] = json!({"supported":[MODERN,LATEST],"requested":meta[VERSION]});
                return Some(response);
            }
            if let Some(info) = meta.get(CLIENT_INFO) {
                self.client = named(info);
            }
        }
        let info = json!({"name":"siflux","title":"SiFlux","version":env!("CARGO_PKG_VERSION")});
        let mut result = match method {
            "initialize" => {
                let requested = params["protocolVersion"].as_str().unwrap_or_default();
                let version = VERSIONS.iter().find(|v| **v == requested).unwrap_or(&LATEST);
                self.client = named(&params["clientInfo"]);
                json!({"protocolVersion":version,"serverInfo":info,"capabilities":{"tools":{}},"instructions":GUIDE})
            }
            "server/discover" => {
                json!({"supportedVersions":[MODERN,LATEST],"capabilities":{"tools":{}},"instructions":GUIDE})
            }
            "ping" => json!({}),
            "tools/list" => json!({"tools":bridge::tools()}),
            "tools/call" => {
                let Some(name) = params["name"].as_str() else {
                    return Some(error(id, -32602, "Invalid params"));
                };
                if !bridge::TOOLS.contains(&name) {
                    return Some(error(id, -32602, "Unknown tool"));
                }
                let arguments = params.get("arguments").cloned().unwrap_or_else(|| json!({}));
                if !arguments.is_object() {
                    return Some(error(id, -32602, "Invalid params"));
                }
                match self.link.call(&self.client, name, &arguments) {
                    Ok(value) => json!({"content":[{"type":"text","text":value.to_string()}],
                        "structuredContent":value,"isError":false}),
                    Err(message) => json!({"content":[{"type":"text","text":message}],"isError":true}),
                }
            }
            _ => return Some(error(id, -32601, "Method not found")),
        };
        if modern {
            result["resultType"] = json!("complete");
            result["_meta"] = json!({"io.modelcontextprotocol/serverInfo":info});
        }
        Some(json!({"jsonrpc":"2.0","id":id,"result":result}))
    }
}

/// How long an answer may still take once the client is gone.
const GRACE: Duration = Duration::from_millis(if cfg!(test) { 200 } else { 2000 });

/// Answers the messages one after the other.
fn answer(
    lines: Receiver<io::Result<Vec<u8>>>,
    output: &mut impl Write,
    mut server: Server<impl Link>,
) -> io::Result<()> {
    for line in lines {
        let line = match line {
            Ok(line) => line,
            Err(e) => {
                bridge::write_line(output, &error(&Value::Null, -32700, "Parse error"))?;
                return Err(e);
            }
        };
        let response = match serde_json::from_slice::<Value>(&line) {
            Ok(message) => server.handle(&message),
            Err(_) => Some(error(&Value::Null, -32700, "Parse error")),
        };
        if let Some(response) = response {
            bridge::write_line(output, &response)?;
        }
    }
    Ok(())
}

/// Serves until the client closes the input. A call can wait long for the user, and the window has to notice
/// that nobody waits any more, so the input has its own thread.
fn serve(
    mut input: impl BufRead,
    mut output: impl Write + Send + 'static,
    link: impl Link + Send + 'static,
) -> io::Result<()> {
    let (lines, work) = mpsc::sync_channel(1);
    let (done, ended) = mpsc::sync_channel(1);
    thread::Builder::new().name("siflux-mcp".into()).spawn(move || {
        let _ = done.send(answer(work, &mut output, Server::new(link)));
    })?;
    loop {
        let line = bridge::read_line(&mut input, REQUEST).transpose();
        let last = !matches!(line, Some(Ok(_)));
        if line.is_some_and(|line| lines.send(line).is_err()) || last {
            break;
        }
    }
    drop(lines);
    // The end of the process closes the connection to the window.
    ended.recv_timeout(GRACE).unwrap_or(Ok(()))
}

pub fn main() -> ExitCode {
    let input = BufReader::new(io::stdin());
    match serve(input, BufWriter::new(io::stdout()), Window::default()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("SiFlux MCP bridge stopped: {e}");
            ExitCode::from(3)
        }
    }
}

#[cfg(test)]
mod tests;
