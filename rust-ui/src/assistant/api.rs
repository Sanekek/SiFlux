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
mod tests {
    use super::*;
    use crate::http::tests::serve;
    use std::sync::Mutex;

    fn stages(run: impl FnOnce(Report<'_>) -> Result<String>) -> (Result<String>, Vec<String>) {
        let seen = Mutex::new(Vec::new());
        let result = run(&|event| {
            if let Progress::Stage(s) = event {
                seen.lock().unwrap().push(s.to_owned());
            }
        });
        (result, seen.into_inner().unwrap())
    }

    fn ok(body: &str) -> String {
        format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{body}", body.len())
    }

    fn sse(events: &str) -> String {
        format!("HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\n\r\n{events}")
    }

    fn request<'a>(api: Api, port: u16, key: Option<&'a str>, model: &'a str) -> Request<'a> {
        Request {
            api,
            host: Host::Loopback(port),
            key,
            model,
            effort: None,
            prompt: "hello",
            images: &[],
            calculate: false,
        }
    }

    // Remote dialects are exercised over loopback; TLS is covered in http.rs.
    fn chat_with(
        api: Api,
        reply: String,
        key: Option<&str>,
        model: &str,
    ) -> (Result<String>, Vec<String>, String) {
        let (port, server) = serve(reply);
        let stop = AtomicBool::default();
        let (result, seen) = stages(|report| chat(&request(api, port, key, model), &stop, report));
        (result, seen, String::from_utf8(server.join().unwrap()).unwrap())
    }

    #[test]
    fn model_lists_keep_chat_models_with_structured_output() {
        let ids_of = |api, body: &[u8]| {
            parse_models(api, body).map(|list| list.into_iter().map(|m| m.id).collect::<Vec<_>>())
        };
        let tags = r#"{"models":[{"name":"qwen3.5:latest"},{"name":"nomic-embed-text:latest"},
            {"name":"gpt-oss:120b-cloud"},{"name":"kimi:cloud"},{"name":"remote","remote_host":"https://x"},
            {"name":"bad\nname"},{"name":"smollm:135m"},{"name":"qwen3.5:latest"}]}"#;
        assert_eq!(ids_of(Api::Ollama, tags.as_bytes()).unwrap(), ["qwen3.5:latest", "smollm:135m"]);
        let lmstudio = r#"{"object":"list","data":[{"id":"text-embedding-nomic"},{"id":"qwen/qwen3-8b"}]}"#;
        assert_eq!(ids_of(Api::LmStudio, lmstudio.as_bytes()).unwrap(), ["qwen/qwen3-8b"]);
        assert!(ids_of(Api::Ollama, lmstudio.as_bytes()).is_none());
        let ids = [
            "gpt-6.3-astra",
            "o4-mini",
            "gpt-image-2",
            "tts-1",
            "whisper-1",
            "text-embedding-3-large",
            "gpt-6-codex",
            "omni-moderation-latest",
            "dall-e-3",
            "gpt-realtime",
        ];
        let openai = json!({"data": ids.iter().map(|id| json!({"id": id})).collect::<Vec<_>>()});
        assert_eq!(ids_of(Api::OpenAi, openai.to_string().as_bytes()).unwrap(), ["gpt-6.3-astra", "o4-mini"]);
        let anthropic = r#"{"data":[{"id":"claude-opus-5-5","capabilities":{"structured_outputs":{"supported":true},
            "effort":{"supported":true,"low":{"supported":true},"high":{"supported":true},"max":{"supported":false},"xhigh":null}}},
            {"id":"claude-legacy","capabilities":{"structured_outputs":{"supported":false}}},{"id":"claude-haiku-5-5"}]}"#;
        assert_eq!(ids_of(Api::Anthropic, anthropic.as_bytes()).unwrap(), ["claude-haiku-5-5", "claude-opus-5-5"]);
        let models = parse_models(Api::Anthropic, anthropic.as_bytes()).unwrap();
        assert_eq!(models[0].default_level(), None, "no reported levels, none sent");
        assert!(models[1].accepts("low") && !models[1].accepts("max") && !models[1].accepts("xhigh"));
        let names = [
            "gemini-3.8-flash",
            "gemini-4-carbon",
            "gemini-helium",
            "gemini-4-live",
            "gemini-3.8-flash-tts",
            "gemini-3-pro-image",
            "gemini-nano-banana-3",
            "gemini-omni-1.2-flash",
            "gemini-robotics-er-2-preview",
            "gemini-transcribe-1",
            "gemini-embedding-001",
            "gemma-4-31b-it",
            "lyria-4",
        ];
        let gemini = json!({"models": names.map(|n| json!({"name": format!("models/{n}")}))});
        assert_eq!(
            ids_of(Api::Gemini, gemini.to_string().as_bytes()).unwrap(),
            ["gemini-helium", "gemini-4-carbon", "gemini-3.8-flash"]
        );
        let many = json!({"data": (0..700).map(|i| json!({"id": format!("m{i:03}")})).collect::<Vec<_>>()});
        assert_eq!(ids_of(Api::OpenRouter, many.to_string().as_bytes()).unwrap().len(), MODELS);
    }

    #[test]
    fn detection_sends_provider_auth_and_reports_errors() {
        let stop = AtomicBool::default();
        let (port, server) = serve(ok(r#"{"models":[{"name":"smollm:135m"}]}"#));
        assert_eq!(
            models(Api::Ollama, Host::Loopback(port), Some("unused"), &stop).unwrap(),
            ["smollm:135m".into()]
        );
        let request = String::from_utf8(server.join().unwrap()).unwrap();
        assert!(request.starts_with("GET /api/tags HTTP/1.1") && !request.contains("unused"), "{request}");
        for (api, path, auth) in [
            (Api::Anthropic, "/v1/models?limit=1000", "x-api-key: k-123\r\nanthropic-version: 2026-10-21\r\n"),
            (Api::OpenAi, "/v1/models", "Authorization: Bearer k-123\r\n"),
            (
                Api::OpenRouter,
                "/api/v1/models?supported_parameters=structured_outputs",
                "Authorization: Bearer k-123\r\n",
            ),
        ] {
            let (port, server) = serve(ok(r#"{"data":[]}"#));
            assert!(models(api, Host::Loopback(port), Some("k-123"), &stop).unwrap().is_empty());
            let request = String::from_utf8(server.join().unwrap()).unwrap();
            assert!(request.starts_with(&format!("GET {path} HTTP/1.1")) && request.contains(auth), "{request}");
        }
        let (port, server) =
            serve(ok(r#"{"error":{"message":"Token required"}}"#).replace("200 OK", "401 Unauthorized"));
        let error = models(Api::LmStudio, Host::Loopback(port), None, &stop).unwrap_err().to_string();
        assert!(error.contains("HTTP 401: Token required") && error.contains("authentication"), "{error}");
        server.join().unwrap();
        let body = r#"{"error":{"message":"Incorrect API key provided: sk-proj-****abcd"}}"#;
        let (port, server) = serve(ok(body).replace("200 OK", "401 Unauthorized"));
        let error = models(Api::OpenAi, Host::Loopback(port), Some("k"), &stop).unwrap_err().to_string();
        assert!(error.contains("Check the API key") && !error.contains("sk-proj"), "{error}");
        server.join().unwrap();
        let (port, server) = serve(ok(r#"{"models":[{"name":"models/gemini-helium"}]}"#));
        assert_eq!(
            models(Api::Gemini, Host::Loopback(port), Some("k-123"), &stop).unwrap(),
            [Model::from("gemini-helium").with_vision(true)]
        );
        let request = String::from_utf8(server.join().unwrap()).unwrap();
        assert!(
            request.starts_with("GET /v1/models?pageSize=1000 HTTP/1.1")
                && request.contains("x-goog-api-key: k-123\r\n")
                && !request.contains("Authorization"),
            "{request}"
        );
        // Recorded from the live service: the wrong key is a 400, and chat errors come in a list.
        let invalid = r#"{"error":{"code":400,"message":"API key not valid. Please pass a valid API key.","status":"INVALID_ARGUMENT","details":[{"@type":"type.googleapis.com/google.rpc.ErrorInfo","reason":"API_KEY_INVALID","domain":"googleapis.com"}]}}"#;
        for body in [invalid.to_owned(), format!("[{invalid}\n]")] {
            let error = Api::Gemini.failure(400, body.as_bytes());
            assert!(error.contains("API key not valid") && error.ends_with("Check the API key."), "{error}");
        }
        let error = Api::Gemini.failure(400, br#"{"error":{"code":"invalid_request","message":"Bad level"}}"#);
        assert_eq!(error, "Gemini returned HTTP 400: Bad level.");
        let (port, server) =
            serve(ok(r#"{"error":"/home/me/.ollama/models missing"}"#).replace("200 OK", "500 Error"));
        let error = models(Api::Ollama, Host::Loopback(port), None, &stop).unwrap_err().to_string();
        assert!(!error.contains("/home") && error.contains("HTTP 500"), "{error}");
        server.join().unwrap();
        let unused = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let error = models(Api::Ollama, Host::Loopback(unused), None, &stop).unwrap_err().to_string();
        assert!(error.contains("ollama serve"));
    }

    #[test]
    fn request_bodies_force_the_reply_schema() {
        let schema = schema(true);
        assert!(!schema.to_string().contains("$ref") && schema.get("$defs").is_none());
        assert_eq!(schema["properties"]["connect"]["items"]["required"], json!(["a", "b"]));
        let ollama = body(Api::Ollama, "smollm:135m", None, &"x".repeat(300_000), &[], true);
        assert_eq!((&ollama["model"], &ollama["stream"]), (&json!("smollm:135m"), &json!(true)));
        assert_eq!(ollama["format"], schema);
        assert!(ollama.get("think").is_none());
        assert_eq!(ollama["options"]["num_ctx"], 110592);
        assert_eq!(body(Api::Ollama, "m", None, "hi", &[], true)["options"]["num_ctx"], 8192);
        assert_eq!(body(Api::Ollama, "qwen3", Some("off"), "hi", &[], true)["think"], false);
        assert_eq!(body(Api::Ollama, "qwen3", Some("off"), "hi", &[], true)["options"]["num_ctx"], 8192);
        assert_eq!(body(Api::Ollama, "qwen3", Some("on"), "hi", &[], true)["think"], true);
        assert_eq!(body(Api::Ollama, "qwen3", Some("on"), "hi", &[], true)["options"]["num_ctx"], 16384);
        assert_eq!(body(Api::Ollama, "gpt-oss", Some("high"), "hi", &[], true)["think"], "high");
        assert_eq!(body(Api::Ollama, "gpt-oss", Some("high"), "hi", &[], true)["options"]["num_ctx"], 16384);
        let lmstudio = body(Api::LmStudio, "qwen", None, "hi", &[], true);
        assert_eq!(lmstudio["response_format"]["json_schema"]["schema"], schema);
        assert_eq!(lmstudio["messages"][0], json!({"role": "user", "content": "hi"}));
        let openai = body(Api::OpenAi, "gpt-6.3-astra", None, "hi", &[], true);
        assert_eq!(openai["response_format"]["json_schema"]["strict"], true);
        assert!(openai.get("temperature").is_none() && openai.get("provider").is_none());
        assert_eq!(body(Api::OpenRouter, "a/b", None, "hi", &[], true)["provider"]["require_parameters"], true);
        let claude = body(Api::Anthropic, "claude-opus-5-6", Some("high"), "hi", &[], true);
        assert_eq!(
            claude["output_config"],
            json!({"format": {"type": "json_schema", "schema": schema}, "effort": "high"})
        );
        assert_eq!(
            (&claude["max_tokens"], &claude["stream"], &claude["fallbacks"]),
            (&json!(64000), &json!(true), &json!("default"))
        );
        assert!(claude.get("temperature").is_none() && claude.get("thinking").is_none());
        let other = body(Api::Anthropic, "claude-haiku-5-5", None, "hi", &[], true);
        assert!(other.get("fallbacks").is_none() && other["output_config"].get("effort").is_none());
        let gemini = body(Api::Gemini, "gemini-helium", None, "hi", &[], true);
        assert_eq!(
            gemini,
            json!({"model": "gemini-helium", "input": "hi", "stream": true, "store": false,
                "response_format": {"type": "text", "mime_type": "application/json", "schema": schema}})
        );
        let gemini = body(Api::Gemini, "gemini-helium", Some("xhigh"), "hi", &[], true);
        assert_eq!(gemini["generation_config"], json!({"thinking_level": "xhigh"}));
        // The last request of a message offers no further calculation.
        let last = &body(Api::Ollama, "m", None, "hi", &[], false)["format"];
        assert!(schema["properties"]["calculate"].is_object() && last["properties"]["calculate"].is_null());
        assert_eq!(last["required"].as_array().unwrap().len() + 1, schema["required"].as_array().unwrap().len());
        assert!(!last.to_string().contains("calculate"));
    }

    #[test]
    fn multimodal_bodies_and_vision_detection_match_each_backend() {
        let img = ImagePart { mime: "image/png".into(), bytes: b"PNG".to_vec() };
        let b64 = base64_encode(b"PNG");
        let parts = [img];

        let anthropic = body(Api::Anthropic, "claude-opus-5-6", None, "check pinout", &parts, false);
        assert_eq!(
            anthropic["messages"][0]["content"],
            json!([
                {"type": "text", "text": "check pinout"},
                {"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": b64}}
            ])
        );

        for api in [Api::OpenAi, Api::OpenRouter, Api::LmStudio] {
            let req = body(api, "model", None, "check pinout", &parts, false);
            assert_eq!(
                req["messages"][0]["content"],
                json!([
                    {"type": "text", "text": "check pinout"},
                    {"type": "image_url", "image_url": {"url": format!("data:image/png;base64,{b64}")}}
                ])
            );
        }

        let gemini = body(Api::Gemini, "gemini-helium", None, "check pinout", &parts, false);
        assert_eq!(
            gemini["input"],
            json!([
                {"type": "text", "text": "check pinout"},
                {"type": "image", "data": b64, "mime_type": "image/png"}
            ])
        );

        let ollama = body(Api::Ollama, "qwen2.5-vl:7b", None, "check pinout", &parts, false);
        assert_eq!(ollama["messages"][0], json!({"role": "user", "content": "check pinout", "images": [b64]}));

        // Vision capability detection across providers.
        let or_json = json!({"data": [
            {"id": "a/text-only", "architecture": {"input_modalities": ["text"]}},
            {"id": "b/vision", "architecture": {"input_modalities": ["text", "image"]}}
        ]});
        let or_models = parse_models(Api::OpenRouter, or_json.to_string().as_bytes()).unwrap();
        assert!(!or_models[0].vision && or_models[1].vision);

        let lm_json = json!({"data": [
            {"id": "llama-3.1-8b"},
            {"id": "qwen2.5-vl-7b"},
            {"id": "custom-model", "capabilities": {"vision": true}}
        ]});
        let lm_models = parse_models(Api::LmStudio, lm_json.to_string().as_bytes()).unwrap();
        assert!(lm_models.iter().find(|m| m.id == "custom-model").unwrap().vision);
        assert!(!lm_models.iter().find(|m| m.id == "llama-3.1-8b").unwrap().vision);
        assert!(lm_models.iter().find(|m| m.id == "qwen2.5-vl-7b").unwrap().vision);

        assert!(ollama_vision(br#"{"capabilities":["completion","vision"]}"#));
        assert!(!ollama_vision(br#"{"capabilities":["completion","thinking"]}"#));
        assert!(openai_vision("gpt-6.3-astra") && !openai_vision("o3-mini"));
    }

    #[test]
    fn ollama_stream_assembles_one_reply() {
        let lines = [
            r#"{"message":{"role":"assistant","content":"","thinking":"hidden"},"done":false}"#,
            r#"{"message":{"role":"assistant","content":"{\"summary\":"},"done":false}"#,
            r#"{"message":{"role":"assistant","content":"\"µ\"}"},"done":false}"#,
            r#"{"message":{"role":"assistant","content":""},"done":true,"done_reason":"stop"}"#,
        ];
        let reply = format!(
            "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n{}0\r\n\r\n",
            lines.iter().map(|l| format!("{:x}\r\n{l}\n\r\n", l.len() + 1)).collect::<String>()
        );
        let (result, seen, request) = chat_with(Api::Ollama, reply, None, "smollm:135m");
        assert_eq!(result.unwrap(), r#"{"summary":"µ"}"#);
        assert_eq!(
            seen,
            ["Connecting to Ollama", "Waiting for model", "Thinking", "Generating reply", "Reply received"]
        );
        assert!(request.starts_with("POST /api/chat HTTP/1.1") && request.contains(r#""format":{"#));
    }

    #[test]
    fn openai_compatible_streams_assemble_one_reply() {
        let events = concat!(
            ": OPENROUTER PROCESSING\n\n",
            "data: {\"choices\":[{\"delta\":{\"reasoning_content\":\"hidden\"}}]}\n\n",
            "data: {\"choices\":[{\"delta\":{\"content\":\"<think>x</think>```json\\n{}\"}}]}\n\n",
            "data: {\"choices\":[{\"delta\":{\"content\":\"\\n```\"},\"finish_reason\":\"stop\"}]}\n\n",
            "data: {\"choices\":[{\"delta\":{\"content\":\"\"},\"finish_reason\":\"stop\"}],\"usage\":{}}\n\n",
            "data: [DONE]\n\n",
        );
        for (api, path, key) in [
            (Api::LmStudio, "/v1/chat/completions", None),
            (Api::OpenAi, "/v1/chat/completions", Some("k")),
            (Api::OpenRouter, "/api/v1/chat/completions", Some("k")),
        ] {
            let (result, seen, request) = chat_with(api, sse(events), key, "m");
            assert_eq!(result.unwrap(), "{}");
            assert!(seen.contains(&"Thinking".to_owned()));
            assert!(request.starts_with(&format!("POST {path} HTTP/1.1")), "{request}");
            assert_eq!(request.contains("Authorization: Bearer k"), key.is_some());
        }
    }

    #[test]
    fn anthropic_stream_keeps_only_the_final_text() {
        let events = concat!(
            "event: message_start\ndata: {\"type\":\"message_start\",\"message\":{\"id\":\"msg_1\"}}\n\n",
            "event: ping\ndata: {\"type\":\"ping\"}\n\n",
            "event: content_block_start\ndata: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"thinking\",\"thinking\":\"\"}}\n\n",
            "event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"thinking_delta\",\"thinking\":\"hidden\"}}\n\n",
            "event: content_block_start\ndata: {\"type\":\"content_block_start\",\"index\":1,\"content_block\":{\"type\":\"text\",\"text\":\"\"}}\n\n",
            "event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":1,\"delta\":{\"type\":\"text_delta\",\"text\":\"{\\\"partial\"}}\n\n",
            "event: content_block_start\ndata: {\"type\":\"content_block_start\",\"index\":2,\"content_block\":{\"type\":\"fallback\"}}\n\n",
            "event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":3,\"delta\":{\"type\":\"text_delta\",\"text\":\"{\\\"summary\\\":\\\"OK\\\"}\"}}\n\n",
            "event: message_delta\ndata: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"end_turn\"},\"usage\":{\"output_tokens\":12}}\n\n",
            "event: message_stop\ndata: {\"type\":\"message_stop\"}\n\n",
        );
        let (result, seen, request) =
            chat_with(Api::Anthropic, sse(events), Some("sk-ant-test"), "claude-opus-5-5");
        assert_eq!(result.unwrap(), r#"{"summary":"OK"}"#);
        assert!(
            seen.contains(&"Thinking".to_owned()) && seen.contains(&"Retrying with fallback model".to_owned())
        );
        assert!(request.starts_with("POST /v1/messages HTTP/1.1"));
        for header in [
            "x-api-key: sk-ant-test\r\n",
            "anthropic-version: 2026-10-21\r\n",
            "anthropic-beta: server-side-fallback-2026-07-01\r\n",
        ] {
            assert!(request.contains(header), "{header}");
        }
        // Without message_stop the reply is incomplete.
        let cut = events.split("event: message_stop").next().unwrap().to_owned();
        let (result, ..) = chat_with(Api::Anthropic, sse(&cut), Some("k"), "claude-haiku-5-5");
        assert!(result.unwrap_err().to_string().contains("early"));
    }

    #[test]
    fn gemini_stream_keeps_only_the_final_text() {
        let events = concat!(
            "event: interaction.created\ndata: {\"interaction\":{\"id\":\"v1_1\",\"status\":\"in_progress\"},\"event_type\":\"interaction.created\"}\n\n",
            "event: interaction.status_update\ndata: {\"status\":\"in_progress\",\"event_type\":\"interaction.status_update\"}\n\n",
            "event: step.start\ndata: {\"index\":0,\"step\":{\"type\":\"thought\"},\"event_type\":\"step.start\"}\n\n",
            "event: step.delta\ndata: {\"index\":0,\"delta\":{\"type\":\"thought_summary\",\"content\":{\"type\":\"text\",\"text\":\"hidden\"}},\"event_type\":\"step.delta\"}\n\n",
            "event: step.delta\ndata: {\"index\":0,\"delta\":{\"signature\":\"abc\",\"type\":\"thought_signature\"},\"event_type\":\"step.delta\"}\n\n",
            "event: step.stop\ndata: {\"index\":0,\"event_type\":\"step.stop\"}\n\n",
            "event: step.start\ndata: {\"index\":1,\"step\":{\"type\":\"model_output\"},\"event_type\":\"step.start\"}\n\n",
            "event: step.delta\ndata: {\"index\":1,\"delta\":{\"text\":\"{\\\"summary\\\":\",\"type\":\"text\"},\"event_type\":\"step.delta\"}\n\n",
            "event: step.delta\ndata: {\"index\":1,\"delta\":{\"text\":\"\\\"OK\\\"}\",\"type\":\"text\"},\"event_type\":\"step.delta\"}\n\n",
            "event: step.stop\ndata: {\"index\":1,\"event_type\":\"step.stop\"}\n\n",
            "event: interaction.completed\ndata: {\"interaction\":{\"id\":\"v1_1\",\"status\":\"completed\"},\"event_type\":\"interaction.completed\"}\n\n",
            "event: done\ndata: [DONE]\n\n",
        );
        let (result, seen, request) = chat_with(Api::Gemini, sse(events), Some("key-1"), "gemini-helium");
        assert_eq!(result.unwrap(), r#"{"summary":"OK"}"#);
        assert_eq!(
            seen,
            ["Connecting to Gemini", "Waiting for model", "Thinking", "Generating reply", "Reply received"]
        );
        assert!(request.starts_with("POST /v1/interactions HTTP/1.1"), "{request}");
        assert!(request.contains("x-goog-api-key: key-1\r\n") && request.contains(r#""store":false"#));
        // [DONE] alone does not complete a reply.
        let cut = events.replace("interaction.completed", "interaction.other");
        let (result, ..) = chat_with(Api::Gemini, sse(&cut), Some("key-1"), "gemini-helium");
        assert!(result.unwrap_err().to_string().contains("early"));
        for (line, expected) in [
            (
                r#"{"interaction":{"status":"incomplete"},"event_type":"interaction.completed"}"#,
                "output or context limit",
            ),
            (
                r#"{"interaction":{"status":"requires_continuation"},"event_type":"interaction.completed"}"#,
                "limit",
            ),
            (
                r#"{"interaction":{"status":"failed"},"event_type":"interaction.completed"}"#,
                "unexpectedly (failed)",
            ),
            (r#"{"interaction":{},"event_type":"interaction.completed"}"#, "unexpectedly"),
            (r#"{"error":{"message":"Blocked","code":"safety"},"event_type":"error"}"#, "declined"),
            (
                r#"{"error":{"message":"Deadline expired","code":"gateway_timeout"},"event_type":"error"}"#,
                "Deadline expired",
            ),
            (r#"{"unexpected":1}"#, "invalid stream"),
        ] {
            let error = Turn::new(Api::Gemini)
                .gemini(format!("data: {line}").as_bytes(), &|_| {})
                .unwrap_err()
                .to_string();
            assert!(error.contains(expected), "{line}: {error}");
        }
    }

    #[test]
    fn refusals_errors_and_truncation_return_nothing() {
        let mut turn = Turn::new(Api::Ollama);
        let error = turn.ollama(br#"{"error":"model requires more memory"}"#, &|_| {}).unwrap_err().to_string();
        assert!(error.contains("more memory"), "{error}");
        assert!(
            Turn::new(Api::Ollama)
                .ollama(br#"{"message":{"content":"{"},"done":true,"done_reason":"length"}"#, &|_| {})
                .is_err()
        );
        for line in [
            r#"data: {"choices":[{"delta":{},"finish_reason":"length"}]}"#,
            r#"data: {"choices":[{"delta":{},"finish_reason":"content_filter"}]}"#,
            r#"data: {"choices":[{"delta":{"refusal":"I can't help"}}]}"#,
            r#"data: {"error":{"code":502,"message":"Provider error"},"choices":[{"delta":{},"finish_reason":"error"}]}"#,
            r#"data: {"choices":[{"delta":{},"finish_reason":"tool_calls"}]}"#,
            "data: nope",
        ] {
            assert!(Turn::new(Api::OpenRouter).sse(line.as_bytes(), &|_| {}).is_err(), "{line}");
        }
        for line in [
            r#"data: {"type":"message_delta","delta":{"stop_reason":"refusal"}}"#,
            r#"data: {"type":"message_delta","delta":{"stop_reason":"max_tokens"}}"#,
            r#"data: {"type":"message_delta","delta":{"stop_reason":"schema_enforcement_failed"}}"#,
            r#"data: {"type":"error","error":{"type":"overloaded_error","message":"Overloaded"}}"#,
        ] {
            assert!(Turn::new(Api::Anthropic).anthropic(line.as_bytes(), &|_| {}).is_err(), "{line}");
        }
        let error = Turn::new(Api::Anthropic)
            .anthropic(br#"data: {"type":"message_delta","delta":{"stop_reason":"refusal"}}"#, &|_| {})
            .unwrap_err()
            .to_string();
        assert!(error.contains("declined"), "{error}");
        assert!(Turn::new(Api::Ollama).text(Some(&"x".repeat(REPLY + 1)), None, &|_| {}).is_err());
        for reply in [
            ok(r#"{"message":{"content":"{}"},"done":false}"#),
            ok(r#"{"error":"model 'x' not found"}"#).replace("200 OK", "404 Not Found"),
        ] {
            let (result, ..) = chat_with(Api::Ollama, reply, None, "x");
            let error = result.unwrap_err().to_string();
            assert!(error.contains("early") || error.contains("model 'x' not found"), "{error}");
        }
        // Remote APIs never send a request without a key.
        let stop = AtomicBool::default();
        let error = chat(&request(Api::Anthropic, 9, None, "m"), &stop, &|_| {}).unwrap_err().to_string();
        assert!(error.contains("API key"), "{error}");
    }

    #[test]
    #[ignore = "host: Ollama with a chat model"]
    fn live_ollama_returns_a_schema_reply() {
        let stop = AtomicBool::default();
        let names = models(Api::Ollama, Api::Ollama.host(), None, &stop).unwrap();
        let model = std::env::var("SIFLUX_OLLAMA_MODEL").unwrap_or_else(|_| names[0].id.clone());
        let prompt = "Reply with summary \"OK\" and no changes.";
        let request = Request {
            api: Api::Ollama,
            host: Api::Ollama.host(),
            key: None,
            model: &model,
            effort: None,
            prompt,
            images: &[],
            calculate: false,
        };
        let reply: Value = serde_json::from_str(&chat(&request, &stop, &|_| {}).unwrap()).unwrap();
        assert!(reply["summary"].is_string(), "{reply}");
    }

    #[test]
    #[ignore = "network: provider APIs without a key"]
    fn live_tls_reaches_each_provider_without_a_key() {
        let stop = AtomicBool::default();
        for api in [Api::Anthropic, Api::OpenAi] {
            // An unauthenticated list proves the verified TLS path and the error mapping.
            let error = models(api, api.host(), None, &stop).unwrap_err().to_string();
            assert!(error.contains("HTTP 401"), "{error}");
        }
        // Google answers 403 without a key, and 400 with a malformed one.
        let error = models(Api::Gemini, Api::Gemini.host(), None, &stop).unwrap_err().to_string();
        assert!(error.contains("HTTP 403"), "{error}");
        let error = models(Api::Gemini, Api::Gemini.host(), Some("not-a-key"), &stop).unwrap_err().to_string();
        assert!(error.contains("HTTP 400") && error.contains("Check the API key"), "{error}");
        let wrong = Request {
            api: Api::Gemini,
            host: Api::Gemini.host(),
            key: Some("not-a-key"),
            model: "gemini-helium",
            effort: None,
            prompt: "hello",
            images: &[],
            calculate: false,
        };
        let error = chat(&wrong, &stop, &|_| {}).unwrap_err().to_string();
        assert!(error.contains("HTTP 400") && error.contains("Check the API key"), "{error}");
        // OpenRouter's catalog is public.
        assert!(!models(Api::OpenRouter, Api::OpenRouter.host(), None, &stop).unwrap().is_empty());
    }

    #[test]
    fn openrouter_usage_fetches_key_endpoint_with_bearer_auth() {
        let payload = r#"{"data":{"limit":20.0,"limit_remaining":14.35,"usage_daily":0.42}}"#;
        let (port, server) = serve(ok(payload));
        let stop = AtomicBool::default();
        let got = openrouter_usage_at(Host::Loopback(port), "sk-or-test-key", &stop).unwrap();
        assert_eq!(got, payload);
        let req = String::from_utf8(server.join().unwrap()).unwrap();
        assert!(req.starts_with("GET /api/v1/key HTTP/1.1\r\n"), "{req}");
        let (port, _server) = serve("HTTP/1.1 401 Unauthorized\r\nContent-Length: 2\r\n\r\n{}");
        let err = openrouter_usage_at(Host::Loopback(port), "sk-or-bad", &stop).unwrap_err().to_string();
        assert!(err.contains("Check the API key"), "{err}");
    }

    #[test]
    fn reply_wrappers_are_removed() {
        assert_eq!(unwrap_reply(" {\"a\":1} "), "{\"a\":1}");
        assert_eq!(unwrap_reply("<think>\nplan\n</think>\n```json\n{}\n```"), "{}");
        assert_eq!(unwrap_reply("```\n{}\n```"), "{}");
    }

    #[test]
    fn ollama_thinking_parses_boolean_levels_and_capabilities() {
        assert_eq!(
            ollama_thinking(br#"{"thinking":{"values":[false,true],"default":true}}"#),
            (vec!["off", "on"], Some("on"))
        );
        assert_eq!(
            ollama_thinking(br#"{"thinking":{"values":[false,true],"default":false}}"#),
            (vec!["off", "on"], Some("off"))
        );
        assert_eq!(
            ollama_thinking(br#"{"thinking":{"values":["low","medium","high"],"default":"medium"}}"#),
            (vec!["low", "medium", "high"], Some("medium"))
        );
        assert_eq!(
            ollama_thinking(br#"{"thinking":{"values":[false,"low","high"],"default":"high"}}"#),
            (vec!["off", "low", "high"], Some("high"))
        );
        assert_eq!(
            ollama_thinking(br#"{"capabilities":["completion","thinking"]}"#),
            (vec!["off", "on"], Some("on"))
        );
        assert_eq!(ollama_thinking(br#"{"capabilities":["completion"]}"#), (vec![], None));
    }

    #[test]
    fn ollama_detection_probes_thinking_levels_from_show() {
        let (port, server) = crate::http::tests::serve_all(vec![
            ok(r#"{"models":[{"name":"gpt-oss:20b"},{"name":"qwen3:8b"},{"name":"smollm:135m"}]}"#).into_bytes(),
            ok(r#"{"thinking":{"values":["low","medium","high"],"default":"medium"}}"#).into_bytes(),
            ok(r#"{"capabilities":["completion","thinking"]}"#).into_bytes(),
            ok(r#"{"capabilities":["completion"]}"#).into_bytes(),
        ]);
        let stop = AtomicBool::default();
        let list = models(Api::Ollama, Host::Loopback(port), None, &stop).unwrap();
        let requests = server.join().unwrap();
        assert_eq!(requests.len(), 4);
        assert_eq!(list.len(), 3);
        assert_eq!(list[0].id, "gpt-oss:20b");
        assert!(list[0].accepts("low") && list[0].accepts("high") && !list[0].accepts("off"));
        assert_eq!(list[0].default_level(), Some("medium"));
        assert_eq!(list[1].id, "qwen3:8b");
        assert!(list[1].accepts("off") && list[1].accepts("on"));
        assert_eq!(list[1].default_level(), Some("on"));
        assert_eq!(list[2].id, "smollm:135m");
        assert_eq!(list[2].default_level(), None);
    }

    #[test]
    fn streams_emit_live_thinking_and_reply_summary_across_dialects() {
        let collect = |api: Api, wire: String| {
            let (port, server) = serve(wire);
            let stop = AtomicBool::default();
            let thinking = Mutex::new(String::new());
            let reply = Mutex::new(String::new());
            let out = chat(&request(api, port, Some("k"), "m"), &stop, &|event| match event {
                Progress::Thinking(t) => thinking.lock().unwrap().push_str(t),
                Progress::Reply(r) => reply.lock().unwrap().push_str(r),
                Progress::ResetReply => reply.lock().unwrap().clear(),
                Progress::ResetStream => {
                    thinking.lock().unwrap().clear();
                    reply.lock().unwrap().clear();
                }
                _ => {}
            })
            .unwrap();
            server.join().unwrap();
            (out, thinking.into_inner().unwrap(), reply.into_inner().unwrap())
        };

        // Ollama streams `message.thinking` and decoded `summary` from `message.content`.
        let ollama_lines = [
            r#"{"message":{"role":"assistant","content":"","thinking":"Plan "},"done":false}"#,
            r#"{"message":{"role":"assistant","content":"","thinking":"step 2"},"done":false}"#,
            r#"{"message":{"role":"assistant","content":"{\"summary\":\"Hi "},"done":false}"#,
            r#"{"message":{"role":"assistant","content":"µ\"}"},"done":false}"#,
            r#"{"message":{"role":"assistant","content":""},"done":true,"done_reason":"stop"}"#,
        ]
        .join("\n")
            + "\n";
        let (_, thought, live) = collect(Api::Ollama, ok(&ollama_lines));
        assert_eq!(thought, "Plan step 2");
        assert_eq!(live, "Hi µ");

        // Anthropic fallback resets previous partial thinking and reply cleanly.
        let anth = concat!(
            "data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"thinking_delta\",\"thinking\":\"old thought\"}}\n\n",
            "data: {\"type\":\"content_block_delta\",\"index\":1,\"delta\":{\"type\":\"text_delta\",\"text\":\"{\\\"summary\\\":\\\"old\"}}\n\n",
            "data: {\"type\":\"content_block_start\",\"index\":2,\"content_block\":{\"type\":\"fallback\"}}\n\n",
            "data: {\"type\":\"content_block_delta\",\"index\":3,\"delta\":{\"type\":\"thinking_delta\",\"thinking\":\"new thought\"}}\n\n",
            "data: {\"type\":\"content_block_delta\",\"index\":4,\"delta\":{\"type\":\"text_delta\",\"text\":\"{\\\"summary\\\":\\\"fresh\\\"}\"}}\n\n",
            "data: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"end_turn\"}}\n\n",
            "data: {\"type\":\"message_stop\"}\n\n",
        );
        let (_, thought, live) = collect(Api::Anthropic, sse(anth));
        assert_eq!(thought, "new thought");
        assert_eq!(live, "fresh");

        // Gemini streams `thought_summary` and `text`.
        let gem = concat!(
            "data: {\"event_type\":\"step.delta\",\"delta\":{\"type\":\"thought_summary\",\"content\":{\"type\":\"text\",\"text\":\"Checking pin\"}}}\n\n",
            "data: {\"event_type\":\"step.delta\",\"delta\":{\"type\":\"text\",\"text\":\"{\\\"summary\\\":\\\"Done\\\"}\"}}\n\n",
            "data: {\"event_type\":\"interaction.completed\",\"interaction\":{\"status\":\"completed\"}}\n\n",
        );
        let (_, thought, live) = collect(Api::Gemini, sse(gem));
        assert_eq!(thought, "Checking pin");
        assert_eq!(live, "Done");

        // OpenRouter empty reasoning_content must not shadow populated reasoning.
        let or_sse = concat!(
            "data: {\"choices\":[{\"delta\":{\"reasoning_content\":\"\",\"reasoning\":\"from openrouter\"}}]}\n\n",
            "data: {\"choices\":[{\"delta\":{\"content\":\"{\\\"summary\\\":\\\"Ok\\\"}\"},\"finish_reason\":\"stop\"}]}\n\n",
            "data: [DONE]\n\n",
        );
        let (_, thought, live) = collect(Api::OpenRouter, sse(or_sse));
        assert_eq!(thought, "from openrouter");
        assert_eq!(live, "Ok");
    }
}
