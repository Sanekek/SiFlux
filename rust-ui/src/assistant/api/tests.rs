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
fn chat_with(api: Api, reply: String, key: Option<&str>, model: &str) -> (Result<String>, Vec<String>, String) {
    let (port, server) = serve(reply);
    let stop = AtomicBool::default();
    let (result, seen) = stages(|report| chat(&request(api, port, key, model), &stop, report));
    (result, seen, String::from_utf8(server.join().unwrap()).unwrap())
}

#[test]
fn model_lists_keep_chat_models_with_structured_output() {
    let ids_of =
        |api, body: &[u8]| parse_models(api, body).map(|list| list.into_iter().map(|m| m.id).collect::<Vec<_>>());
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
    assert_eq!(models(Api::Ollama, Host::Loopback(port), Some("unused"), &stop).unwrap(), ["smollm:135m".into()]);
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
    let (result, seen, request) = chat_with(Api::Anthropic, sse(events), Some("sk-ant-test"), "claude-opus-5-5");
    assert_eq!(result.unwrap(), r#"{"summary":"OK"}"#);
    assert!(seen.contains(&"Thinking".to_owned()) && seen.contains(&"Retrying with fallback model".to_owned()));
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
        (r#"{"interaction":{"status":"requires_continuation"},"event_type":"interaction.completed"}"#, "limit"),
        (r#"{"interaction":{"status":"failed"},"event_type":"interaction.completed"}"#, "unexpectedly (failed)"),
        (r#"{"interaction":{},"event_type":"interaction.completed"}"#, "unexpectedly"),
        (r#"{"error":{"message":"Blocked","code":"safety"},"event_type":"error"}"#, "declined"),
        (
            r#"{"error":{"message":"Deadline expired","code":"gateway_timeout"},"event_type":"error"}"#,
            "Deadline expired",
        ),
        (r#"{"unexpected":1}"#, "invalid stream"),
    ] {
        let error =
            Turn::new(Api::Gemini).gemini(format!("data: {line}").as_bytes(), &|_| {}).unwrap_err().to_string();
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
    assert_eq!(ollama_thinking(br#"{"capabilities":["completion","thinking"]}"#), (vec!["off", "on"], Some("on")));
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
