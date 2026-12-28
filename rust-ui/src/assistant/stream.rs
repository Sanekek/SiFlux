//! Incremental extraction of live thinking text and structured reply summaries from streamed
//! model output. Linear time and bounded memory; untrusted or malformed streams never panic.

const THINK_OPEN: &str = "<think>";
const THINK_CLOSE: &str = "</think>";
/// Empty `reply.json` fields after `"summary"` take ~132 bytes; more means edits/wiring are streaming.
const TRAILING_CHANGES: usize = 160;
/// Longest top-level key name we care about (`"summary"` is 7 bytes).
const MAX_KEY: usize = 16;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Escape {
    None,
    Backslash,
    Hex { digits: u8, value: u16, high_surrogate: Option<u16> },
    AfterHighSurrogate { high: u16 },
    AfterHighSurrogateSlash { high: u16 },
}

#[derive(Debug)]
enum JsonState {
    /// Skipping leading whitespace and an optional leading markdown code fence (` ```json\n `).
    Start { ticks: u8, in_fence_info: bool },
    /// Inside the top-level JSON object, expecting a key string or `}`.
    ObjKeyOrEnd,
    /// Reading a top-level JSON key string.
    Key { buf: String, escape: bool, overflow: bool },
    /// Saw top-level key, waiting for `:`.
    AfterKey { is_summary: bool },
    /// Saw `:`, waiting for the start of the field value.
    ValueStart { is_summary: bool },
    /// Streaming decoded characters out of the top-level `"summary"` string.
    InSummary { escape: Escape },
    /// Skipping a non-summary top-level value until `,` or `}` at depth 0.
    SkipValue { depth: usize, in_string: bool, escape: bool },
    /// Finished `"summary"` (or closed the top-level object).
    Done { summary_done: bool, trailing: usize },
}

/// Incrementally extracts the top-level `"summary"` string from a streamed JSON object.
#[derive(Debug)]
pub struct SummaryStream {
    state: JsonState,
}

impl Default for SummaryStream {
    fn default() -> Self {
        Self::new()
    }
}

impl SummaryStream {
    pub fn new() -> Self {
        Self { state: JsonState::Start { ticks: 0, in_fence_info: false } }
    }

    pub fn reset(&mut self) {
        *self = Self::new();
    }

    /// True once the stream has entered the top-level JSON object.
    pub fn in_json(&self) -> bool {
        !matches!(self.state, JsonState::Start { .. })
    }

    /// True once `"summary"` closed and substantial trailing JSON (e.g., file or wiring edits)
    /// is still streaming.
    pub fn writing_changes(&self) -> bool {
        matches!(self.state, JsonState::Done { summary_done: true, trailing } if trailing > TRAILING_CHANGES)
    }

    /// Feeds one chunk of JSON text, invoking `on_text` with newly decoded `"summary"` text.
    pub fn push(&mut self, chunk: &str, mut on_text: impl FnMut(&str)) {
        let mut out = String::new();
        for ch in chunk.chars() {
            self.step(ch, &mut out);
        }
        if !out.is_empty() {
            on_text(&out);
        }
    }

    fn step(&mut self, ch: char, out: &mut String) {
        match &mut self.state {
            JsonState::Start { ticks, in_fence_info } => {
                if *in_fence_info {
                    if ch == '{' {
                        self.state = JsonState::ObjKeyOrEnd;
                    } else if ch == '\n' {
                        *in_fence_info = false;
                        *ticks = 0;
                    }
                    return;
                }
                if ch == '`' {
                    *ticks = ticks.saturating_add(1);
                    if *ticks >= 3 {
                        *in_fence_info = true;
                    }
                } else if ch == '{' {
                    self.state = JsonState::ObjKeyOrEnd;
                } else if !ch.is_ascii_whitespace() {
                    *ticks = 0;
                }
            }
            JsonState::ObjKeyOrEnd => match ch {
                '"' => {
                    self.state = JsonState::Key { buf: String::new(), escape: false, overflow: false };
                }
                '}' => {
                    self.state = JsonState::Done { summary_done: false, trailing: 0 };
                }
                _ => {}
            },
            JsonState::Key { buf, escape, overflow } => {
                if *escape {
                    *escape = false;
                    if buf.len() + ch.len_utf8() <= MAX_KEY {
                        buf.push(ch);
                    } else {
                        *overflow = true;
                    }
                } else if ch == '\\' {
                    *escape = true;
                } else if ch == '"' {
                    let is_summary = !*overflow && buf == "summary";
                    self.state = JsonState::AfterKey { is_summary };
                } else if buf.len() + ch.len_utf8() <= MAX_KEY {
                    buf.push(ch);
                } else {
                    *overflow = true;
                }
            }
            JsonState::AfterKey { is_summary } => {
                if ch == ':' {
                    let is_summary = *is_summary;
                    self.state = JsonState::ValueStart { is_summary };
                }
            }
            JsonState::ValueStart { is_summary } => {
                if ch.is_ascii_whitespace() {
                    return;
                }
                if *is_summary && ch == '"' {
                    self.state = JsonState::InSummary { escape: Escape::None };
                } else {
                    self.state = JsonState::SkipValue { depth: 0, in_string: false, escape: false };
                    self.step(ch, out);
                }
            }
            JsonState::InSummary { escape } => match *escape {
                Escape::None => match ch {
                    '\\' => *escape = Escape::Backslash,
                    '"' => {
                        self.state = JsonState::Done { summary_done: true, trailing: 0 };
                    }
                    _ => out.push(ch),
                },
                Escape::Backslash => {
                    *escape = Escape::None;
                    match ch {
                        '"' => out.push('"'),
                        '\\' => out.push('\\'),
                        '/' => out.push('/'),
                        'b' => out.push('\u{0008}'),
                        'f' => out.push('\u{000C}'),
                        'n' => out.push('\n'),
                        'r' => out.push('\r'),
                        't' => out.push('\t'),
                        'u' => {
                            *escape = Escape::Hex { digits: 0, value: 0, high_surrogate: None };
                        }
                        other => out.push(other),
                    }
                }
                Escape::Hex { digits, value, high_surrogate } => {
                    if let Some(d) = ch.to_digit(16) {
                        let next_val = (value << 4) | (d as u16);
                        let next_digits = digits + 1;
                        if next_digits < 4 {
                            *escape = Escape::Hex { digits: next_digits, value: next_val, high_surrogate };
                        } else if let Some(high) = high_surrogate {
                            if (0xDC00..=0xDFFF).contains(&next_val) {
                                *escape = Escape::None;
                                let cp = 0x10000
                                    + (((u32::from(high) - 0xD800) << 10) | (u32::from(next_val) - 0xDC00));
                                if let Some(c) = char::from_u32(cp) {
                                    out.push(c);
                                }
                            } else if (0xD800..=0xDBFF).contains(&next_val) {
                                out.push(char::REPLACEMENT_CHARACTER);
                                *escape = Escape::AfterHighSurrogate { high: next_val };
                            } else {
                                *escape = Escape::None;
                                out.push(char::REPLACEMENT_CHARACTER);
                                if let Some(c) = char::from_u32(u32::from(next_val)) {
                                    out.push(c);
                                }
                            }
                        } else if (0xD800..=0xDBFF).contains(&next_val) {
                            *escape = Escape::AfterHighSurrogate { high: next_val };
                        } else {
                            *escape = Escape::None;
                            out.push(char::from_u32(u32::from(next_val)).unwrap_or(char::REPLACEMENT_CHARACTER));
                        }
                    } else {
                        *escape = Escape::None;
                        out.push(char::REPLACEMENT_CHARACTER);
                        if ch == '"' {
                            self.state = JsonState::Done { summary_done: true, trailing: 0 };
                        } else if ch == '\\' {
                            *escape = Escape::Backslash;
                        } else {
                            out.push(ch);
                        }
                    }
                }
                Escape::AfterHighSurrogate { high } => {
                    if ch == '\\' {
                        *escape = Escape::AfterHighSurrogateSlash { high };
                    } else {
                        *escape = Escape::None;
                        out.push(char::REPLACEMENT_CHARACTER);
                        if ch == '"' {
                            self.state = JsonState::Done { summary_done: true, trailing: 0 };
                        } else {
                            out.push(ch);
                        }
                    }
                }
                Escape::AfterHighSurrogateSlash { high } => {
                    if ch == 'u' {
                        *escape = Escape::Hex { digits: 0, value: 0, high_surrogate: Some(high) };
                    } else {
                        out.push(char::REPLACEMENT_CHARACTER);
                        *escape = Escape::Backslash;
                        self.step(ch, out);
                    }
                }
            },
            JsonState::SkipValue { depth, in_string, escape } => {
                if *in_string {
                    if *escape {
                        *escape = false;
                    } else if ch == '\\' {
                        *escape = true;
                    } else if ch == '"' {
                        *in_string = false;
                    }
                } else {
                    match ch {
                        '"' => *in_string = true,
                        '{' | '[' => *depth += 1,
                        '}' => {
                            if *depth == 0 {
                                self.state = JsonState::Done { summary_done: false, trailing: 0 };
                            } else {
                                *depth -= 1;
                            }
                        }
                        ']' => {
                            *depth = depth.saturating_sub(1);
                        }
                        ',' if *depth == 0 => {
                            self.state = JsonState::ObjKeyOrEnd;
                        }
                        _ => {}
                    }
                }
            }
            JsonState::Done { summary_done, trailing } => {
                if *summary_done && !ch.is_ascii_whitespace() {
                    *trailing = trailing.saturating_add(ch.len_utf8());
                }
            }
        }
    }
}

#[derive(Debug)]
enum WrapperState {
    /// Deciding whether the stream begins with `<think>` (ignoring leading whitespace).
    Leading { buf: String },
    /// Streaming inline `<think>...</think>` reasoning before the JSON reply.
    InThink { tail: String },
    /// Past any `<think>` block, feeding JSON chunks to `SummaryStream`.
    Json,
}

/// Splits optional inline `<think>...</think>` reasoning from a streamed JSON reply,
/// forwarding thinking tokens and decoded `"summary"` text separately.
#[derive(Debug)]
pub struct ReplyStream {
    wrapper: WrapperState,
    summary: SummaryStream,
}

impl Default for ReplyStream {
    fn default() -> Self {
        Self::new()
    }
}

impl ReplyStream {
    pub fn new() -> Self {
        Self { wrapper: WrapperState::Leading { buf: String::new() }, summary: SummaryStream::new() }
    }

    pub fn reset(&mut self) {
        *self = Self::new();
    }

    pub fn in_json(&self) -> bool {
        matches!(self.wrapper, WrapperState::Json) && self.summary.in_json()
    }

    pub fn writing_changes(&self) -> bool {
        self.summary.writing_changes()
    }

    pub fn push(&mut self, chunk: &str, mut on_thinking: impl FnMut(&str), mut on_reply: impl FnMut(&str)) {
        let mut rest = chunk;
        while !rest.is_empty() {
            match &mut self.wrapper {
                WrapperState::Leading { buf } => {
                    if buf.is_empty() {
                        let trimmed = rest.trim_start_matches(|c: char| c.is_ascii_whitespace());
                        if trimmed.is_empty() {
                            return;
                        }
                        rest = trimmed;
                    }
                    let mut chars = rest.chars();
                    let Some(ch) = chars.next() else { return };
                    buf.push(ch);
                    rest = chars.as_str();
                    if buf == THINK_OPEN {
                        self.wrapper = WrapperState::InThink { tail: String::new() };
                    } else if !THINK_OPEN.starts_with(buf.as_str()) {
                        let buffered = std::mem::take(buf);
                        self.wrapper = WrapperState::Json;
                        self.summary.push(&buffered, &mut on_reply);
                    }
                }
                WrapperState::InThink { tail } => {
                    tail.push_str(rest);
                    rest = "";
                    if let Some(pos) = tail.find(THINK_CLOSE) {
                        if pos > 0 {
                            on_thinking(&tail[..pos]);
                        }
                        let after = tail[pos + THINK_CLOSE.len()..].to_owned();
                        self.wrapper = WrapperState::Json;
                        if !after.is_empty() {
                            self.summary.push(&after, &mut on_reply);
                        }
                    } else {
                        // Hold back only a suffix that could still complete `</think>`.
                        let keep = suffix_prefix_len(tail, THINK_CLOSE);
                        let emit = tail.len() - keep;
                        if emit > 0 {
                            on_thinking(&tail[..emit]);
                            tail.drain(..emit);
                        }
                    }
                }
                WrapperState::Json => {
                    self.summary.push(rest, &mut on_reply);
                    return;
                }
            }
        }
    }
}

/// Length of the longest suffix of `text` that is a non-empty prefix of `needle` (ASCII).
fn suffix_prefix_len(text: &str, needle: &str) -> usize {
    let max = text.len().min(needle.len().saturating_sub(1));
    for len in (1..=max).rev() {
        if text.as_bytes().ends_with(&needle.as_bytes()[..len]) {
            return len;
        }
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn streams_summary_across_arbitrary_chunk_boundaries_and_escapes() {
        let json =
            r#"{"summary":"Hello \"world\"\nLine 2 \u00b5 \uD83D\uDE00 \\ end","files":[],"action":"none"}"#;
        for step in [1, 2, 3, 5, 13, json.len()] {
            let mut stream = SummaryStream::new();
            let mut got = String::new();
            let bytes = json.as_bytes();
            let mut i = 0;
            while i < bytes.len() {
                let end = (i + step).min(bytes.len());
                stream.push(&json[i..end], |t| got.push_str(t));
                i = end;
            }
            assert_eq!(got, "Hello \"world\"\nLine 2 µ 😀 \\ end", "step={step}");
            assert!(!stream.writing_changes());
        }
    }

    #[test]
    fn skips_earlier_fields_nested_summaries_and_code_fences() {
        let json = concat!(
            "```json\n",
            r#"{"files":[{"name":"a.ino","text":"{\"summary\":\"not this\"}"}],"action":"build","summary":"Real reply","parts":[]}"#,
            "\n```"
        );
        let mut stream = SummaryStream::new();
        let mut got = String::new();
        for ch in json.chars() {
            let mut buf = [0u8; 4];
            stream.push(ch.encode_utf8(&mut buf), |t| got.push_str(t));
        }
        assert_eq!(got, "Real reply");
        let mut single = SummaryStream::new();
        let mut single_out = String::new();
        single.push("```json{\"summary\":\"single-line \\uD83D\\uD83D\\uDE00\"}```", |t| single_out.push_str(t));
        assert_eq!(single_out, "single-line \u{FFFD}😀");
    }

    #[test]
    fn flags_writing_changes_when_large_edits_follow_summary() {
        let mut stream = SummaryStream::new();
        let mut got = String::new();
        stream.push(r#"{"summary":"Updated blink speed.","files":[{"name":"Blink.ino","text":""#, |t| {
            got.push_str(t)
        });
        assert_eq!(got, "Updated blink speed.");
        assert!(!stream.writing_changes());
        stream.push(&format!("{}\"}}]}}", "void loop() {}\n".repeat(20)), |t| got.push_str(t));
        assert!(stream.writing_changes());
    }

    #[test]
    fn reply_stream_splits_inline_think_tags_across_chunks() {
        let payload = "  <think>Checking pin D13</think>\n```json\n{\"summary\":\"Use 220 ohms\"}\n```";
        for step in [1, 2, 4, 7, payload.len()] {
            let mut stream = ReplyStream::new();
            let (mut thought, mut reply) = (String::new(), String::new());
            let mut i = 0;
            while i < payload.len() {
                let end = (i + step).min(payload.len());
                stream.push(&payload[i..end], |t| thought.push_str(t), |r| reply.push_str(r));
                i = end;
            }
            assert_eq!(thought, "Checking pin D13", "step={step}");
            assert_eq!(reply, "Use 220 ohms", "step={step}");
        }
    }

    #[test]
    fn reply_stream_handles_plain_json_without_think_tags() {
        let mut stream = ReplyStream::new();
        let (mut thought, mut reply) = (String::new(), String::new());
        for part in ["  {", "\"sum", "mary\":\"Hi ", "there\"}"] {
            stream.push(part, |t| thought.push_str(t), |r| reply.push_str(r));
        }
        assert!(thought.is_empty());
        assert_eq!(reply, "Hi there");
    }
}
