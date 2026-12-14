//! A tools-only MCP stdio adapter and a JSON-lines CLI. No identity asserted
//! by the peer participates in authorization. All tool calls return immediately.
use super::session::{Session, tools};
use serde_json::{Value, json};
use std::collections::HashSet;

const MODERN: &str = "2026-07-28";
const LEGACY: &str = "2025-11-25";
const VERSION: &str = "io.modelcontextprotocol/protocolVersion";
const CLIENT: &str = "io.modelcontextprotocol/clientCapabilities";
const GUIDE: &str = "Use capabilities first. Build the original once, poll run_status and repair the two delays with build_check. Trust the simulated GPIO only. Each build consumes one of three attempts. No physical actions.";

#[derive(Default, PartialEq)]
enum Legacy {
    #[default]
    New,
    Initializing,
    Ready,
}

#[derive(Default)]
pub struct Protocol {
    mcp: bool,
    legacy: Legacy,
    ids: HashSet<String>,
}

fn error(id: &Value, code: i32, message: &str) -> Value {
    json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":message}})
}

fn only(object: &Value, keys: &[&str]) -> bool {
    object
        .as_object()
        .is_some_and(|obj| obj.keys().all(|k| keys.contains(&k.as_str())))
}

fn operation(session: &mut Session, params: &Value) -> Value {
    let Some(name) = params["name"].as_str() else {
        return json!({"error":"invalid_arguments"});
    };
    if !only(params, &["name", "arguments"]) {
        return json!({"error":"invalid_arguments"});
    }
    let arguments = params
        .get("arguments")
        .cloned()
        .unwrap_or_else(|| json!({}));
    session
        .call(name, arguments)
        .unwrap_or_else(|why| json!({"error":why}))
}

impl Protocol {
    pub fn new(mcp: bool) -> Self {
        Self {
            mcp,
            ..Self::default()
        }
    }

    pub fn malformed(&self) -> Value {
        if self.mcp {
            error(&Value::Null, -32700, "Parse error")
        } else {
            json!({"error":"malformed_request"})
        }
    }

    pub fn handle(&mut self, session: &mut Session, value: Value) -> Option<Value> {
        if !self.mcp {
            return Some(operation(session, &value));
        }

        let id = &value["id"];
        let invalid = || error(&Value::Null, -32600, "Invalid request");
        if value["jsonrpc"] != "2.0"
            || !value["method"].is_string()
            || !only(&value, &["jsonrpc", "id", "method", "params"])
        {
            return Some(invalid());
        }
        let method = value["method"].as_str()?;
        let mut params = value.get("params").cloned().unwrap_or_else(|| json!({}));
        if value.get("id").is_none() {
            if method == "notifications/initialized"
                && self.legacy == Legacy::Initializing
                && only(&params, &["_meta"])
            {
                self.legacy = Legacy::Ready;
            }
            // No RPC remains outstanding once its run handle has been returned.
            // Late notifications/cancelled do not cancel a different operation.
            return None;
        }
        if !(id.is_i64() || id.is_u64() || id.as_str().is_some_and(|s| s.len() <= 128)) {
            return Some(invalid());
        }
        let bad_params = || error(id, -32602, "Invalid params");
        let Some(fields) = params.as_object_mut() else {
            return Some(bad_params());
        };
        let meta = fields.remove("_meta").unwrap_or_else(|| json!({}));
        if !meta.is_object() {
            return Some(bad_params());
        }
        let info = json!({"name":"embedded-lab","version":env!("CARGO_PKG_VERSION")});
        let modern = meta.get(VERSION).is_some() || meta.get(CLIENT).is_some();
        if modern {
            if !meta[CLIENT].is_object() || !meta[VERSION].is_string() {
                return Some(bad_params());
            }
            if meta[VERSION] != MODERN {
                let mut response = error(id, -32022, "Unsupported protocol version");
                response["error"]["data"] =
                    json!({"supported":[MODERN,LEGACY],"requested":meta[VERSION]});
                return Some(response);
            }
        } else if method != "initialize" && self.legacy == Legacy::New {
            return Some(bad_params());
        } else if !self.ids.insert(id.to_string()) {
            return Some(error(id, -32600, "Duplicate request ID"));
        }

        let guide = if session.is_circuit() {
            "Get capabilities, connect the Uno button and LED kit with toggle_wire. Use the latest revision. Run check_circuit and inspect run_status."
        } else {
            GUIDE
        };
        let mut result = match method {
            "initialize" if !modern => {
                if self.legacy != Legacy::New
                    || !params["protocolVersion"].is_string()
                    || !params["capabilities"].is_object()
                    || !params["clientInfo"]["name"].is_string()
                    || !params["clientInfo"]["version"].is_string()
                {
                    return Some(bad_params());
                }
                self.legacy = Legacy::Initializing;
                json!({"protocolVersion":LEGACY,"serverInfo":info,"capabilities":{"tools":{}},"instructions":guide})
            }
            "server/discover" if modern => json!({"supportedVersions":[MODERN,LEGACY],
                "capabilities":{"tools":{}},"instructions":guide}),
            "ping" => json!({}),
            _ if !modern && self.legacy != Legacy::Ready => {
                return Some(error(id, -32600, "Initialization incomplete"));
            }
            "tools/list" => {
                if params != json!({}) {
                    return Some(bad_params());
                }
                json!({"tools":tools(session.is_circuit())})
            }
            "tools/call" => {
                if !params["name"].is_string() || !only(&params, &["name", "arguments"]) {
                    return Some(bad_params());
                }
                let reply = operation(session, &params);
                if reply["error"] == "unsupported_operation" {
                    return Some(error(id, -32602, "unsupported_operation"));
                }
                json!({"content":[{"type":"text","text":reply.to_string()}],
                    "structuredContent":reply,"isError":reply.get("error").is_some()})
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
