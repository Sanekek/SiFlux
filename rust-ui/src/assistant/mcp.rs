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
        let runtime = self.runtime.clone().or_else(|| std::env::var_os("XDG_RUNTIME_DIR"));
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
mod tests {
    use super::*;

    #[derive(Default)]
    struct Script(Vec<(String, String, Value)>);

    impl Link for Script {
        fn call(&mut self, client: &str, tool: &str, arguments: &Value) -> std::result::Result<Value, String> {
            self.0.push((client.into(), tool.into(), arguments.clone()));
            if tool == "change_project" { Err("Change refused.".into()) } else { Ok(json!({"revision":"r"})) }
        }
    }

    fn request(id: u64, method: &str, params: Value) -> Value {
        json!({"jsonrpc":"2.0","id":id,"method":method,"params":params})
    }

    #[test]
    fn nobody_waits_for_a_client_that_is_gone() {
        struct Slow;
        impl Link for Slow {
            fn call(&mut self, _: &str, _: &str, _: &Value) -> std::result::Result<Value, String> {
                thread::sleep(Duration::from_secs(5));
                Ok(json!({}))
            }
        }
        #[derive(Clone, Default)]
        struct Output(std::sync::Arc<std::sync::Mutex<Vec<u8>>>);
        impl Write for Output {
            fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
                self.0.lock().unwrap().write(bytes)
            }
            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }
        let start = std::time::Instant::now();
        let ping = request(1, "ping", json!({}));
        let call = request(2, "tools/call", json!({"name":"get_project"}));
        let output = Output::default();
        let input = format!("{ping}\n{call}\n");
        serve(input.as_bytes(), output.clone(), Slow).unwrap();
        assert!(start.elapsed() < Duration::from_secs(4), "it does not wait for the window");
        let said = String::from_utf8(output.0.lock().unwrap().clone()).unwrap();
        assert!(said.contains("\"id\":1") && !said.contains("\"id\":2"), "{said}");
        // What is quick still gets its answer, and a broken message its error.
        let output = Output::default();
        assert!(serve(&b"{\"unfinished"[..], output.clone(), Script::default()).is_err());
        assert!(String::from_utf8_lossy(&output.0.lock().unwrap()).contains("Parse error"));
    }

    #[test]
    fn clients_are_called_what_they_call_themselves() {
        let name = |info: Value| named(&info);
        assert_eq!(name(json!({"name":"cursor-vscode","title":"Cursor","version":"3"})), "Cursor");
        assert_eq!(name(json!({"name":"codex-mcp-client","title":" ","version":"1"})), "codex-mcp-client");
        assert_eq!(name(json!({"name":"claude-ai","version":"0.1.0"})), "Claude Desktop");
        assert_eq!(name(json!({"name":"x".repeat(90)})).len(), 48);
        assert_eq!(name(json!({"name":7})), "");
    }

    #[test]
    fn initialize_lists_tools_and_forwards_calls() {
        let mut server = Server::new(Script::default());
        let init = server
            .handle(&request(
                1,
                "initialize",
                json!({"protocolVersion":"2025-06-18","capabilities":{},
                "clientInfo":{"name":"Claude Desktop","version":"1.0"}}),
            ))
            .unwrap();
        assert_eq!(init["result"]["protocolVersion"], "2025-06-18");
        assert_eq!(init["result"]["capabilities"], json!({"tools":{}}));
        let newer = server.handle(&request(2, "initialize", json!({"protocolVersion":"2099-01-01"}))).unwrap();
        assert_eq!(newer["result"]["protocolVersion"], LATEST);
        server.client = "Claude Desktop".into();
        assert!(server.handle(&json!({"jsonrpc":"2.0","method":"notifications/initialized"})).is_none());
        let list = server.handle(&request(3, "tools/list", json!({}))).unwrap();
        assert_eq!(list["result"]["tools"].as_array().unwrap().len(), 5);
        let call = server.handle(&request(4, "tools/call", json!({"name":"get_project"}))).unwrap();
        assert_eq!(call["result"]["structuredContent"], json!({"revision":"r"}));
        assert_eq!(call["result"]["isError"], false);
        let failed = server
            .handle(&request(5, "tools/call", json!({"name":"change_project","arguments":{"revision":"r"}})))
            .unwrap();
        assert_eq!(failed["result"]["isError"], true);
        assert_eq!(failed["result"]["content"][0]["text"], "Change refused.");
        assert_eq!(
            server.link.0,
            [
                ("Claude Desktop".into(), "get_project".into(), json!({})),
                ("Claude Desktop".into(), "change_project".into(), json!({"revision":"r"}))
            ]
        );
    }

    #[test]
    fn malformed_and_unknown_requests_are_refused_without_forwarding() {
        let mut server = Server::new(Script::default());
        for (message, code) in [
            (json!({"id":1,"method":"ping"}), -32600),
            (json!({"jsonrpc":"2.0","id":{},"method":"ping"}), -32600),
            (request(1, "tools/call", json!({"name":"run_shell"})), -32602),
            (request(1, "tools/call", json!({"name":"get_project","arguments":[]})), -32602),
            (json!({"jsonrpc":"2.0","id":1,"method":"ping","params":[]}), -32602),
            (request(1, "resources/list", json!({})), -32601),
        ] {
            assert_eq!(server.handle(&message).unwrap()["error"]["code"], code, "{message}");
        }
        assert!(server.link.0.is_empty());
        assert_eq!(server.handle(&request(7, "ping", json!({}))).unwrap()["result"], json!({}));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn calls_reach_the_window_through_the_private_socket() {
        let ctx = eframe::egui::Context::default();
        let dir = std::env::temp_dir().join(format!("siflux-mcp-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        embedded_lab::platform::create_dir(&dir).unwrap();
        let mut server = Server::new(Window { runtime: Some(dir.clone().into()), ..Default::default() });
        let offline = server.handle(&request(1, "tools/call", json!({"name":"get_project"}))).unwrap();
        assert_eq!(offline["result"]["isError"], true);
        assert!(!offline.to_string().contains(dir.to_str().unwrap()), "no host paths reach the client");
        let mut window = bridge::Bridge::default();
        (window.enabled, window.runtime) = (true, Some(dir.clone()));
        window.ensure(true, &ctx);
        server.client = "Cursor 3".into();
        let client = std::thread::spawn(move || {
            server.handle(&request(2, "tools/call", json!({"name":"change_project","arguments":{"revision":"r"}})))
        });
        let call = loop {
            if let Some(bridge::Event::Call(call)) = window.next() {
                break call;
            }
            std::thread::sleep(Duration::from_millis(5));
        };
        assert_eq!((call.client.as_str(), call.tool.as_str()), ("Cursor 3", "change_project"));
        assert_eq!(call.arguments, json!({"revision":"r"}));
        call.ok(json!({"revision":"s"}));
        let answer = client.join().unwrap().unwrap();
        assert_eq!(answer["result"]["structuredContent"]["revision"], "s");
        window.stop();
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn stateless_requests_carry_their_version() {
        let mut server = Server::new(Script::default());
        let meta = json!({VERSION:MODERN,CLIENT_INFO:{"name":"Cursor","version":"3"}});
        let found = server.handle(&request(1, "server/discover", json!({"_meta":meta}))).unwrap();
        assert_eq!(found["result"]["resultType"], "complete");
        server.handle(&request(2, "tools/call", json!({"name":"get_project","_meta":meta}))).unwrap();
        assert_eq!(server.link.0[0].0, "Cursor");
        let old = server.handle(&request(3, "ping", json!({"_meta":{VERSION:"2025-01-01"}}))).unwrap();
        assert_eq!(old["error"]["code"], -32022);
    }
}
