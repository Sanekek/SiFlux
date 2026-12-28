//! HTTP model APIs: Ollama and LM Studio on this machine, and the OpenAI,
//! OpenRouter, Anthropic and Gemini APIs over TLS with the user's own API key. Each
//! request streams one structured reply along with any live thinking tokens.
use crate::{
    Result,
    assistant::{
        images::{ImagePart, base64_encode},
        provider::{EFFORTS, Model, Progress, Report},
        stream::ReplyStream,
    },
    http::{self, Budget, Host},
};
use serde_json::{Value, json};
use std::{
    io::{self, BufRead, Read},
    sync::atomic::AtomicBool,
    time::Duration,
};
use zeroize::Zeroizing;

const REPLY: usize = 262144;
const STREAM: u64 = 16 * 1024 * 1024;
const MODELS: usize = 500;
/// Cap per-model `/api/show` probes for Ollama so huge local catalogs stay fast.
const SHOW_PROBES: usize = 48;
const SHOW_BUDGET: Budget =
    Budget { connect: Duration::from_secs(1), idle: Duration::from_secs(2), total: Duration::from_secs(3) };
const ANTHROPIC_VERSION: &str = "2026-10-21";
/// Models documented with server-side refusal fallbacks (`fallbacks: "default"`).
const FALLBACKS: &[&str] = &[
    "claude-fable-5-2",
    "claude-fable-5-1",
    "claude-opus-5-6",
    "claude-opus-5-5",
    "claude-opus-5",
    "claude-sonnet-5-6",
    "claude-sonnet-5-5",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Api {
    Ollama,
    LmStudio,
    OpenAi,
    OpenRouter,
    Anthropic,
    Gemini,
}

const DETECT_LOCAL: Budget =
    Budget { connect: Duration::from_secs(1), idle: Duration::from_secs(3), total: Duration::from_secs(5) };
const DETECT_REMOTE: Budget =
    Budget { connect: Duration::from_secs(10), idle: Duration::from_secs(10), total: Duration::from_secs(20) };
// Loading a model and reading a long prompt can take minutes on a CPU.
const CHAT_LOCAL: Budget =
    Budget { connect: Duration::from_secs(2), idle: Duration::from_secs(300), total: Duration::from_secs(900) };
const CHAT_REMOTE: Budget =
    Budget { connect: Duration::from_secs(10), idle: Duration::from_secs(120), total: Duration::from_secs(600) };

impl Api {
    pub fn name(self) -> &'static str {
        match self {
            Self::Ollama => "Ollama",
            Self::LmStudio => "LM Studio",
            Self::OpenAi => "OpenAI",
            Self::OpenRouter => "OpenRouter",
            Self::Anthropic => "Anthropic",
            Self::Gemini => "Gemini",
        }
    }

    /// Fixed default address. Remote names are never taken from projects or settings.
    pub fn host(self) -> Host<'static> {
        match self {
            Self::Ollama => Host::Loopback(11434),
            Self::LmStudio => Host::Loopback(1234),
            Self::OpenAi => Host::Https("api.openai.com", 443),
            Self::OpenRouter => Host::Https("openrouter.ai", 443),
            Self::Anthropic => Host::Https("api.anthropic.com", 443),
            Self::Gemini => Host::Https("generativelanguage.googleapis.com", 443),
        }
    }

    pub fn remote(self) -> bool {
        matches!(self.host(), Host::Https(..))
    }

    fn connecting(self) -> &'static str {
        match self {
            Self::Ollama => "Connecting to Ollama",
            Self::LmStudio => "Connecting to LM Studio",
            Self::OpenAi => "Connecting to OpenAI",
            Self::OpenRouter => "Connecting to OpenRouter",
            Self::Anthropic => "Connecting to Anthropic",
            Self::Gemini => "Connecting to Gemini",
        }
    }

    fn paths(self) -> (&'static str, &'static str) {
        match self {
            Self::Ollama => ("/api/tags", "/api/chat"),
            Self::LmStudio | Self::OpenAi => ("/v1/models", "/v1/chat/completions"),
            Self::OpenRouter => {
                ("/api/v1/models?supported_parameters=structured_outputs", "/api/v1/chat/completions")
            }
            Self::Anthropic => ("/v1/models?limit=1000", "/v1/messages"),
            Self::Gemini => ("/v1/models?pageSize=1000", "/v1/interactions"),
        }
    }

    fn headers(self, key: Option<&str>) -> Vec<(&'static str, Zeroizing<String>)> {
        let Some(key) = key.filter(|_| self.remote()) else {
            return Vec::new();
        };
        match self {
            Self::Anthropic => vec![
                ("x-api-key", Zeroizing::new(key.to_owned())),
                ("anthropic-version", Zeroizing::new(ANTHROPIC_VERSION.into())),
            ],
            Self::Gemini => vec![("x-goog-api-key", Zeroizing::new(key.to_owned()))],
            _ => vec![("Authorization", Zeroizing::new(format!("Bearer {key}")))],
        }
    }

    fn describe(self, host: Host, error: io::Error) -> String {
        if error.to_string() == "Stopped" {
            return "Stopped".into();
        }
        let tls = error.get_ref().is_some_and(|e| e.is::<rustls::Error>());
        match (host, error.kind()) {
            (Host::Loopback(port), io::ErrorKind::ConnectionRefused | io::ErrorKind::ConnectionReset) => {
                match self {
                    Self::Ollama => {
                        format!("Cannot reach Ollama at 127.0.0.1:{port}. Start it with `ollama serve`.")
                    }
                    _ => format!(
                        "Cannot reach LM Studio at 127.0.0.1:{port}. Start its local server in the Developer tab."
                    ),
                }
            }
            (_, io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock) => {
                format!("{} did not respond in time.", self.name())
            }
            (Host::Https(..), _) if tls => {
                format!("Secure connection to {} failed. Check the system time and CA certificates.", self.name())
            }
            (Host::Https(name, _), io::ErrorKind::Other)
                if error.to_string().starts_with("No system CA certificates") =>
            {
                format!("{error} Cannot verify {name}.")
            }
            (Host::Https(name, _), _) => format!("Cannot reach {name}. Check the internet connection."),
            _ => format!("{} sent an invalid response.", self.name()),
        }
    }

    fn failure(self, status: u16, body: &[u8]) -> String {
        let detail = server_error(body).map(|e| format!(": {e}")).unwrap_or_default();
        let hint = match (status, self.remote()) {
            (401, false) | (403, false) => " Turn off authentication for the local server.",
            (401, true) => " Check the API key.",
            // Google rejects a wrong key as an invalid argument.
            (400, true) if google_reason(body).is_some_and(|r| r == "API_KEY_INVALID") => " Check the API key.",
            (402, true) => " Add credits to the account.",
            (403, true) => " The key may lack access to this model.",
            (404, _) => " Check that the model is still available.",
            (429, _) => " Rate limited. Wait and try again.",
            (500.., true) => " The service is busy or unavailable. Try again later.",
            _ => "",
        };
        format!("{} returned HTTP {status}{detail}.{hint}", self.name())
    }
}

/// The error of a response body. Google wraps some of them in a list.
fn error_value(body: &[u8]) -> Option<Value> {
    let mut data: Value = serde_json::from_slice(body).ok()?;
    if let Some(first) = data.get_mut(0) {
        data = first.take();
    }
    data.get_mut("error").map(Value::take)
}

/// Google's machine-readable reason for a rejected request.
fn google_reason(body: &[u8]) -> Option<String> {
    let error = error_value(body)?;
    error["details"].as_array()?.iter().find_map(|d| d["reason"].as_str()).map(str::to_owned)
}

/// A short, display-safe message from an error body, or none.
fn server_error(body: &[u8]) -> Option<String> {
    let error = error_value(body)?;
    let text = error.as_str().or(error["message"].as_str())?.trim();
    (!text.is_empty()
        && text.len() <= 300
        && !text.chars().any(char::is_control)
        && !crate::assistant::sensitive(text))
    .then(|| text.to_owned())
}

fn usable(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 200
        && !name.chars().any(char::is_control)
        // Embedding models cannot chat; Ollama cloud models leave this machine.
        && !name.to_ascii_lowercase().contains("embed")
        && !name.ends_with(":cloud")
        && !name.ends_with("-cloud")
}

/// OpenAI lists every model family. Keep Chat Completions text models only.
fn openai_chat(id: &str) -> bool {
    let id = id.to_ascii_lowercase();
    let family = id.starts_with("gpt-")
        || id.starts_with("chatgpt-")
        || (id.starts_with('o') && id[1..].starts_with(|c: char| c.is_ascii_digit()));
    const OTHER: &[&str] = &[
        "tts",
        "whisper",
        "dall-e",
        "image",
        "audio",
        "realtime",
        "transcribe",
        "moderation",
        "search",
        "instruct",
        "codex",
        "-pro",
        "computer-use",
        "deep-research",
    ];
    family && !OTHER.iter().any(|word| id.contains(word))
}

/// Google lists every model family. Keep Gemini text models only.
fn gemini_text(id: &str) -> bool {
    const OTHER: &[&str] = &[
        "image",
        "banana",
        "tts",
        "audio",
        "live",
        "transcribe",
        "robotics",
        "omni",
        "computer-use",
        "customtools",
    ];
    id.starts_with("gemini-") && !OTHER.iter().any(|word| id.contains(word))
}

/// Whether an OpenAI chat model accepts image inputs.
fn openai_vision(id: &str) -> bool {
    let id = id.to_ascii_lowercase();
    if id.starts_with("gpt-3.5")
        || id.starts_with("o1-mini")
        || id.starts_with("o1-preview")
        || id.starts_with("o3-mini")
    {
        return false;
    }
    id.starts_with("gpt-4o")
        || id.starts_with("gpt-4-turbo")
        || id.starts_with("gpt-4.1")
        || id.starts_with("gpt-4.5")
        || id.starts_with("gpt-5")
        || id.starts_with("gpt-6")
        || id.starts_with("chatgpt-")
        || id.starts_with("o1")
        || id.starts_with("o3")
        || id.starts_with("o4")
}

/// Whether an LM Studio model entry reports or indicates vision support.
fn lmstudio_vision(model: &Value, id: &str) -> bool {
    if model["capabilities"]["vision"] == true || model["type"].as_str() == Some("vlm") {
        return true;
    }
    let id = id.to_ascii_lowercase();
    [
        "-vl",
        "vl-",
        "vision",
        "llava",
        "pixtral",
        "gemma-3",
        "gemma3",
        "minicpm-v",
        "internvl",
        "moondream",
        "molmo",
        "qwen2-vl",
        "qwen2.5-vl",
        "qwen3-vl",
    ]
    .iter()
    .any(|hint| id.contains(hint))
}

/// Whether an OpenRouter model entry accepts image inputs.
fn openrouter_vision(model: &Value) -> bool {
    model["architecture"]["input_modalities"]
        .as_array()
        .is_some_and(|mods| mods.iter().any(|m| m.as_str() == Some("image")))
}

/// Whether Ollama's `POST /api/show` reports vision support.
fn ollama_vision(body: &[u8]) -> bool {
    let Ok(data) = serde_json::from_slice::<Value>(body) else {
        return false;
    };
    data["capabilities"].as_array().is_some_and(|caps| caps.iter().any(|c| c.as_str() == Some("vision")))
}

/// The thinking levels Anthropic reports for a model. Another level is an error.
fn anthropic_efforts(model: &Value) -> Vec<&'static str> {
    let effort = &model["capabilities"]["effort"];
    let offered = |level: &&str| effort["supported"] == true && effort[*level]["supported"] == true;
    EFFORTS.iter().copied().filter(offered).collect()
}

/// Thinking levels and default reported by Ollama's `POST /api/show`.
/// Supports both `thinking: { values, default }` (boolean toggles or named effort tiers)
/// and older servers that only list `"thinking"` in `capabilities`.
fn ollama_thinking(body: &[u8]) -> (Vec<&'static str>, Option<&'static str>) {
    let Ok(data) = serde_json::from_slice::<Value>(body) else {
        return (Vec::new(), None);
    };
    if let Some(values) = data["thinking"]["values"].as_array() {
        let has_false = values.iter().any(|v| v == false);
        let has_true = values.iter().any(|v| v == true);
        let named: Vec<&'static str> =
            EFFORTS.iter().copied().filter(|level| values.iter().any(|v| v.as_str() == Some(*level))).collect();
        if !named.is_empty() {
            let mut levels = Vec::with_capacity(named.len() + usize::from(has_false));
            if has_false {
                levels.push("off");
            }
            levels.extend(named);
            let default = match &data["thinking"]["default"] {
                Value::String(s) => levels.iter().copied().find(|&l| l == s.as_str()),
                Value::Bool(false) if has_false => Some("off"),
                _ => None,
            };
            return (levels, default);
        }
        if has_true {
            let levels = if has_false { vec!["off", "on"] } else { vec!["on"] };
            let default = if data["thinking"]["default"] == false && has_false { Some("off") } else { Some("on") };
            return (levels, default);
        }
        return (Vec::new(), None);
    }
    if data["capabilities"].as_array().is_some_and(|caps| caps.iter().any(|c| c.as_str() == Some("thinking"))) {
        return (vec!["off", "on"], Some("on"));
    }
    (Vec::new(), None)
}

fn parse_models(api: Api, body: &[u8]) -> Option<Vec<Model>> {
    let data: Value = serde_json::from_slice(body).ok()?;
    let (list, key) = match api {
        Api::Ollama | Api::Gemini => (data["models"].as_array()?, "name"),
        _ => (data["data"].as_array()?, "id"),
    };
    let mut models = list
        .iter()
        .filter(|m| m.get("remote_model").is_none() && m.get("remote_host").is_none())
        .filter(|m| m["capabilities"]["structured_outputs"]["supported"] != false)
        .filter_map(|m| Some((m, m[key].as_str()?)))
        .map(|(m, name)| (m, if api == Api::Gemini { name.strip_prefix("models/").unwrap_or(name) } else { name }))
        .filter(|(_, name)| {
            usable(name)
                && match api {
                    Api::OpenAi => openai_chat(name),
                    Api::Gemini => gemini_text(name),
                    _ => true,
                }
        })
        .map(|(m, name)| match api {
            Api::Anthropic => Model::from(name).with_efforts(&anthropic_efforts(m)).with_vision(true),
            Api::Gemini => Model::from(name).with_vision(true),
            Api::OpenAi => Model::from(name).with_vision(openai_vision(name)),
            Api::OpenRouter => Model::from(name).with_vision(openrouter_vision(m)),
            Api::LmStudio => Model::from(name).with_vision(lmstudio_vision(m, name)),
            Api::Ollama => Model::from(name),
        })
        .collect::<Vec<_>>();
    models.sort_by(|a, b| a.id.cmp(&b.id));
    models.dedup_by(|a, b| a.id == b.id);
    if api == Api::Gemini {
        // Newest versions first.
        models.reverse();
    }
    models.truncate(MODELS);
    Some(models)
}

pub fn models(api: Api, host: Host, key: Option<&str>, stop: &AtomicBool) -> Result<Vec<Model>> {
    let headers = api.headers(key);
    let headers = headers.iter().map(|(k, v)| (*k, v.as_str())).collect::<Vec<_>>();
    let (budget, limit) = if api.remote() { (DETECT_REMOTE, 8 << 20) } else { (DETECT_LOCAL, 1 << 20) };
    let (status, body) = http::send(host, "GET", api.paths().0, &headers, None, stop, budget)
        .and_then(|mut r| Ok((r.status, http::read_all(&mut r.body, limit)?)))
        .map_err(|e| api.describe(host, e))?;
    if status != 200 {
        return Err(api.failure(status, &body).into());
    }
    let mut models =
        parse_models(api, &body).ok_or_else(|| format!("{} sent an invalid model list.", api.name()))?;
    if api == Api::Ollama {
        probe_ollama_capabilities(host, &mut models, stop);
    }
    Ok(models)
}

/// Enriches detected Ollama models with thinking levels and vision support via `POST /api/show`.
/// Failures are ignored so model detection still succeeds on older or busy servers.
fn probe_ollama_capabilities(host: Host, models: &mut [Model], stop: &AtomicBool) {
    for model in models.iter_mut().take(SHOW_PROBES) {
        if stop.load(std::sync::atomic::Ordering::Relaxed) {
            break;
        }
        let Ok(payload) = serde_json::to_vec(&json!({"model": model.id})) else { continue };
        let response = http::send(host, "POST", "/api/show", &[], Some(&payload), stop, SHOW_BUDGET);
        match response {
            Ok(mut res) if res.status == 200 => {
                if let Ok(body) = http::read_all(&mut res.body, 1 << 20) {
                    let (efforts, default) = ollama_thinking(&body);
                    let vision = ollama_vision(&body);
                    let mut updated = model.clone().with_vision(vision);
                    if !efforts.is_empty() {
                        updated = updated.with_efforts(&efforts).with_default_effort(default);
                    }
                    *model = updated;
                }
            }
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::ConnectionRefused
                        | io::ErrorKind::ConnectionReset
                        | io::ErrorKind::TimedOut
                        | io::ErrorKind::WouldBlock
                ) =>
            {
                break;
            }
            _ => {}
        }
    }
}

/// Takes a field out of the reply schema.
pub fn without(schema: &mut Value, field: &str) {
    schema["properties"].as_object_mut().expect("reply schema has properties").remove(field);
    schema["required"].as_array_mut().expect("reply schema lists required fields").retain(|f| f != field);
}

/// What a reply contains. It can ask for a calculation only while another reply may follow.
pub fn reply(calculate: bool) -> Value {
    let mut schema = serde_json::from_str(include_str!("reply.json")).expect("valid reply schema");
    if !calculate {
        without(&mut schema, "calculate");
    }
    schema
}

/// The reply schema with local references expanded for grammar samplers.
pub fn schema(calculate: bool) -> Value {
    fn expand(value: &mut Value, defs: &Value) {
        match value {
            Value::Object(map) => {
                if let Some(target) = map.get("$ref").and_then(Value::as_str) {
                    let name = target.strip_prefix("#/$defs/").expect("local reference");
                    *value = defs[name].clone();
                    return expand(value, defs);
                }
                map.values_mut().for_each(|v| expand(v, defs));
            }
            Value::Array(list) => list.iter_mut().for_each(|v| expand(v, defs)),
            _ => {}
        }
    }
    let mut schema = reply(calculate);
    let defs = schema.as_object_mut().and_then(|s| s.remove("$defs")).unwrap_or_default();
    expand(&mut schema, &defs);
    schema
}

pub fn body(
    api: Api,
    model: &str,
    effort: Option<&str>,
    prompt: &str,
    images: &[ImagePart],
    calculate: bool,
) -> Value {
    let schema = schema(calculate);
    let openai_content = if images.is_empty() {
        json!(prompt)
    } else {
        let mut parts = Vec::with_capacity(images.len() + 1);
        parts.push(json!({"type": "text", "text": prompt}));
        for img in images {
            let url = format!("data:{};base64,{}", img.mime, base64_encode(&img.bytes));
            parts.push(json!({"type": "image_url", "image_url": {"url": url}}));
        }
        json!(parts)
    };
    let openai_messages = json!([{"role": "user", "content": openai_content}]);
    let openai_format = json!({"type": "json_schema",
        "json_schema": {"name": "siflux_reply", "strict": true, "schema": schema}});
    match api {
        Api::Ollama => {
            // Ollama truncates prompts beyond its default context window. Leave extra headroom
            // when thinking is active or images are attached so reasoning tokens and reply both fit.
            let headroom = if effort.is_some_and(|level| level != "off") { 16384 } else { 8192 };
            let tokens = prompt.len() / 3 + images.len() * 1024 + headroom;
            let context = tokens.div_ceil(4096).saturating_mul(4096).clamp(8192, 131072);
            let mut msg = json!({"role": "user", "content": prompt});
            if !images.is_empty() {
                let encoded: Vec<_> = images.iter().map(|img| base64_encode(&img.bytes)).collect();
                msg["images"] = json!(encoded);
            }
            let mut body = json!({"model": model, "messages": [msg], "stream": true, "format": schema,
                   "options": {"temperature": 0, "num_ctx": context}});
            match effort {
                Some("off") => body["think"] = json!(false),
                Some("on") => body["think"] = json!(true),
                Some(level) => body["think"] = json!(level),
                None => {}
            }
            body
        }
        Api::LmStudio => json!({"model": model, "messages": openai_messages, "stream": true, "temperature": 0,
            "response_format": openai_format}),
        // Reasoning models reject sampling parameters; keep provider defaults.
        Api::OpenAi => json!({"model": model, "messages": openai_messages, "stream": true,
            "response_format": openai_format}),
        Api::OpenRouter => json!({"model": model, "messages": openai_messages, "stream": true,
            "response_format": openai_format, "provider": {"require_parameters": true}}),
        Api::Anthropic => {
            let content = if images.is_empty() {
                json!(prompt)
            } else {
                let mut parts = Vec::with_capacity(images.len() + 1);
                parts.push(json!({"type": "text", "text": prompt}));
                for img in images {
                    parts.push(json!({
                        "type": "image",
                        "source": {
                            "type": "base64",
                            "media_type": img.mime,
                            "data": base64_encode(&img.bytes)
                        }
                    }));
                }
                json!(parts)
            };
            let messages = json!([{"role": "user", "content": content}]);
            let mut body = json!({"model": model, "max_tokens": 64000, "stream": true, "messages": messages,
                "output_config": {"format": {"type": "json_schema", "schema": schema}}});
            if let Some(effort) = effort {
                body["output_config"]["effort"] = json!(effort);
            }
            if FALLBACKS.contains(&model) {
                body["fallbacks"] = json!("default");
            }
            body
        }
        Api::Gemini => {
            // Google keeps requests for later turns unless told not to.
            let input = if images.is_empty() {
                json!(prompt)
            } else {
                let mut parts = Vec::with_capacity(images.len() + 1);
                parts.push(json!({"type": "text", "text": prompt}));
                for img in images {
                    parts.push(json!({
                        "type": "image",
                        "data": base64_encode(&img.bytes),
                        "mime_type": img.mime
                    }));
                }
                json!(parts)
            };
            let mut body = json!({"model": model, "input": input, "stream": true, "store": false,
                "response_format": {"type": "text", "mime_type": "application/json", "schema": schema}});
            if let Some(effort) = effort {
                body["generation_config"] = json!({"thinking_level": effort});
            }
            body
        }
    }
}

/// Accumulates streamed text and forwards live thinking and reply summary chunks.
struct Turn {
    name: &'static str,
    reply: String,
    stream: ReplyStream,
    done: bool,
    generating: bool,
    thinking: bool,
    writing_changes: bool,
}

impl Turn {
    fn new(api: Api) -> Self {
        Self {
            name: api.name(),
            reply: String::new(),
            stream: ReplyStream::new(),
            done: false,
            generating: false,
            thinking: false,
            writing_changes: false,
        }
    }

    fn invalid(&self) -> String {
        format!("{} sent an invalid stream.", self.name)
    }

    fn mark_thinking(&mut self, report: Report<'_>) {
        if !self.thinking && !self.generating {
            self.thinking = true;
            report(Progress::Stage("Thinking"));
        }
    }

    fn text(&mut self, content: Option<&str>, thinking: Option<&str>, report: Report<'_>) -> Result<()> {
        if let Some(thought) = thinking.filter(|t| !t.is_empty()) {
            self.mark_thinking(report);
            report(Progress::Thinking(thought));
        }
        if let Some(text) = content.filter(|t| !t.is_empty()) {
            if self.reply.len() + text.len() > REPLY {
                return Err("Reply exceeded 256 KiB. Ask for a smaller change.".into());
            }
            self.reply.push_str(text);
            let mut saw_thought = false;
            let mut saw_reply = false;
            self.stream.push(
                text,
                |thought| {
                    if !self.thinking && !self.generating && !saw_thought {
                        saw_thought = true;
                        report(Progress::Stage("Thinking"));
                    }
                    report(Progress::Thinking(thought));
                },
                |reply| {
                    if !self.generating && !saw_reply {
                        saw_reply = true;
                        report(Progress::Stage("Generating reply"));
                    }
                    report(Progress::Reply(reply));
                },
            );
            if saw_thought {
                self.thinking = true;
            }
            if saw_reply || (!self.generating && self.stream.in_json()) {
                if !self.generating && !saw_reply {
                    report(Progress::Stage("Generating reply"));
                }
                self.generating = true;
            }
            if !self.writing_changes && self.stream.writing_changes() {
                self.writing_changes = true;
                report(Progress::Stage("Writing changes"));
            }
        }
        Ok(())
    }

    fn finish(&mut self, reason: &str) -> Result<()> {
        match reason {
            "stop" | "end_turn" | "stop_sequence" | "completed" => {
                self.done = true;
                Ok(())
            }
            "length" | "max_tokens" | "model_context_window_exceeded" | "incomplete" | "requires_continuation" => {
                Err("The model hit its output or context limit. Start a new chat or pick a larger context.".into())
            }
            "refusal" | "content_filter" => {
                Err(format!("{} declined this request. Nothing applied.", self.name).into())
            }
            // Opus 5.6 and Sonnet 5.6 can end this way. A new request can succeed.
            "schema_enforcement_failed" => {
                Err(format!("{} could not finish a valid reply. Nothing applied. Send again.", self.name).into())
            }
            _ => Err(format!(
                "{} stopped unexpectedly ({}).",
                self.name,
                reason.chars().take(40).collect::<String>()
            )
            .into()),
        }
    }

    fn error(&self, data: &[u8]) -> Result<()> {
        let detail = server_error(data).map(|e| format!(": {e}")).unwrap_or_default();
        Err(format!("{} reported an error{detail}.", self.name).into())
    }

    /// One NDJSON object from Ollama's `/api/chat`.
    fn ollama(&mut self, line: &[u8], report: Report<'_>) -> Result<()> {
        let event: Value = serde_json::from_slice(line).map_err(|_| self.invalid())?;
        if event.get("error").is_some() {
            return self.error(line);
        }
        let message = &event["message"];
        self.text(message["content"].as_str(), message["thinking"].as_str(), report)?;
        if event["done"] == true {
            self.finish(event["done_reason"].as_str().unwrap_or("stop"))?;
        }
        Ok(())
    }

    /// The JSON payload of one server-sent event line, if any.
    fn data<'l>(&self, line: &'l [u8]) -> Result<Option<&'l str>> {
        let line = std::str::from_utf8(line).map_err(|_| self.invalid())?.trim_end();
        // Blank separators, `:` comments, event names and ids carry no payload.
        Ok(line.strip_prefix("data:").map(str::trim_start))
    }

    /// One line of an OpenAI-compatible chat completions stream.
    fn sse(&mut self, line: &[u8], report: Report<'_>) -> Result<()> {
        let Some(data) = self.data(line)? else { return Ok(()) };
        if data == "[DONE]" {
            self.done = true;
            return Ok(());
        }
        let event: Value = serde_json::from_str(data).map_err(|_| self.invalid())?;
        if event.get("error").is_some() {
            return self.error(data.as_bytes());
        }
        let choice = &event["choices"][0];
        let delta = &choice["delta"];
        if delta["refusal"].as_str().is_some_and(|t| !t.is_empty()) {
            return self.finish("refusal");
        }
        let reasoning = delta["reasoning_content"]
            .as_str()
            .filter(|t| !t.is_empty())
            .or_else(|| delta["reasoning"].as_str().filter(|t| !t.is_empty()));
        self.text(delta["content"].as_str(), reasoning, report)?;
        if let Some(reason) = choice["finish_reason"].as_str() {
            self.finish(reason)?;
        }
        Ok(())
    }

    /// One line of an Anthropic Messages stream.
    fn anthropic(&mut self, line: &[u8], report: Report<'_>) -> Result<()> {
        let Some(data) = self.data(line)? else { return Ok(()) };
        let event: Value = serde_json::from_str(data).map_err(|_| self.invalid())?;
        match event["type"].as_str().ok_or_else(|| self.invalid())? {
            "error" => return self.error(data.as_bytes()),
            "content_block_start" => match event["content_block"]["type"].as_str() {
                // A server-side fallback model starts the reply again.
                Some("fallback") => {
                    self.reply.clear();
                    self.stream.reset();
                    self.generating = false;
                    self.thinking = false;
                    self.writing_changes = false;
                    report(Progress::ResetStream);
                    report(Progress::Stage("Retrying with fallback model"));
                }
                Some("thinking" | "redacted_thinking") => self.mark_thinking(report),
                _ => {}
            },
            "content_block_delta" => match event["delta"]["type"].as_str() {
                Some("text_delta") => self.text(event["delta"]["text"].as_str(), None, report)?,
                Some("thinking_delta") => {
                    self.mark_thinking(report);
                    self.text(None, event["delta"]["thinking"].as_str(), report)?;
                }
                _ => {}
            },
            "message_delta" => {
                if let Some(reason) = event["delta"]["stop_reason"].as_str() {
                    self.finish(reason)?;
                    // Wait for message_stop before accepting the reply.
                    self.done = false;
                }
            }
            "message_stop" => self.done = true,
            _ => {}
        }
        Ok(())
    }

    /// One line of a Gemini Interactions stream. Unknown events are skipped as documented.
    fn gemini(&mut self, line: &[u8], report: Report<'_>) -> Result<()> {
        let Some(data) = self.data(line)?.filter(|data| *data != "[DONE]") else { return Ok(()) };
        let event: Value = serde_json::from_str(data).map_err(|_| self.invalid())?;
        match event["event_type"].as_str().ok_or_else(|| self.invalid())? {
            "error" => match event["error"]["code"].as_str() {
                Some(
                    "safety" | "recitation" | "language" | "prohibited_content" | "spii" | "blocklist"
                    | "content_blocked",
                ) => return self.finish("refusal"),
                _ => return self.error(data.as_bytes()),
            },
            "step.start" if event["step"]["type"] == "thought" => self.mark_thinking(report),
            "step.delta" if event["delta"]["type"] == "thought_summary" => {
                self.mark_thinking(report);
                self.text(None, event["delta"]["content"]["text"].as_str(), report)?;
            }
            "step.delta" if event["delta"]["type"] == "text" => {
                self.text(event["delta"]["text"].as_str(), None, report)?;
            }
            "interaction.completed" => {
                self.finish(event["interaction"]["status"].as_str().unwrap_or("no status"))?;
            }
            _ => {}
        }
        Ok(())
    }
}

/// Removes wrappers that some models add despite the schema.
pub(crate) fn unwrap_reply(text: &str) -> &str {
    let mut text = text.trim();
    if text.starts_with("<think>")
        && let Some((_, rest)) = text.split_once("</think>")
    {
        text = rest.trim();
    }
    if let Some(inner) = text.strip_prefix("```") {
        let inner = inner.strip_prefix("json").unwrap_or(inner);
        text = inner.strip_suffix("```").unwrap_or(inner).trim();
    }
    text
}

pub struct Request<'a> {
    pub api: Api,
    pub host: Host<'a>,
    pub key: Option<&'a str>,
    pub model: &'a str,
    pub effort: Option<&'a str>,
    pub prompt: &'a str,
    pub images: &'a [ImagePart],
    /// The reply may ask for a calculation.
    pub calculate: bool,
}

/// Key credit limit and recent spend from OpenRouter's `/api/v1/key` endpoint.
pub fn openrouter_usage(key: &str, stop: &AtomicBool) -> Result<String> {
    openrouter_usage_at(Api::OpenRouter.host(), key, stop)
}

fn openrouter_usage_at(host: Host, key: &str, stop: &AtomicBool) -> Result<String> {
    let api = Api::OpenRouter;
    let headers = api.headers(Some(key));
    let headers = headers.iter().map(|(k, v)| (*k, v.as_str())).collect::<Vec<_>>();
    let mut response = http::send(host, "GET", "/api/v1/key", &headers, None, stop, DETECT_REMOTE)
        .map_err(|e| api.describe(host, e))?;
    if response.status != 200 {
        let error = http::read_all(&mut response.body, 16384).unwrap_or_default();
        return Err(api.failure(response.status, &error).into());
    }
    let body = http::read_all(&mut response.body, 65536).map_err(|e| api.describe(host, e))?;
    Ok(String::from_utf8(body)?)
}

pub fn chat(request: &Request<'_>, stop: &AtomicBool, report: Report<'_>) -> Result<String> {
    let Request { api, host, key, model, effort, prompt, images, calculate } = *request;
    if api.remote() && key.is_none() {
        return Err(format!("Add your {} API key first.", api.name()).into());
    }
    let body = serde_json::to_vec(&body(api, model, effort, prompt, images, calculate))?;
    let mut headers = api.headers(key);
    if api == Api::Anthropic && FALLBACKS.contains(&model) {
        headers.push(("anthropic-beta", Zeroizing::new("server-side-fallback-2026-07-01".into())));
    }
    let headers = headers.iter().map(|(k, v)| (*k, v.as_str())).collect::<Vec<_>>();
    report(Progress::Stage(api.connecting()));
    let budget = if api.remote() { CHAT_REMOTE } else { CHAT_LOCAL };
    let mut response = http::send(host, "POST", api.paths().1, &headers, Some(&body), stop, budget)
        .map_err(|e| api.describe(host, e))?;
    if response.status != 200 {
        let error = http::read_all(&mut response.body, 16384).unwrap_or_default();
        return Err(api.failure(response.status, &error).into());
    }
    report(Progress::Stage("Waiting for model"));
    let mut turn = Turn::new(api);
    let mut stream = response.body.take(STREAM + 1);
    let mut line = Vec::new();
    while !turn.done {
        line.clear();
        if stream.read_until(b'\n', &mut line).map_err(|e| api.describe(host, e))? == 0 {
            break;
        }
        if stream.limit() == 0 {
            return Err(format!("{} stream exceeded 16 MiB.", api.name()).into());
        }
        if line.iter().all(u8::is_ascii_whitespace) {
            continue;
        }
        match api {
            Api::Ollama => turn.ollama(&line, report)?,
            Api::Anthropic => turn.anthropic(&line, report)?,
            Api::Gemini => turn.gemini(&line, report)?,
            _ => turn.sse(&line, report)?,
        }
    }
    if !turn.done {
        return Err(format!("{} ended the reply early.", api.name()).into());
    }
    report(Progress::Stage("Reply received"));
    Ok(unwrap_reply(&turn.reply).to_owned())
}

#[cfg(test)]
mod tests;
