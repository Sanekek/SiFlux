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
