//! On-demand `/usage` overlay card for the assistant panel.
//! Fetches only while open, refreshes silently every 30 seconds while visible,
//! and hides transient refresh errors unless usage stays unreachable for a long time.
use crate::{
    assistant::{
        api,
        clients::{antigravity, claude, codex, opencode},
        keys::Secret,
        provider::Provider,
    },
    theme::*,
};
use eframe::egui::*;
use serde_json::Value;
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

/// Silent background refresh cadence while the `/usage` overlay stays open and focused.
const AUTO_REFRESH: Duration = Duration::from_secs(30);
/// Only surface an error after cached usage has failed to update for this long.
const ERROR_AFTER: Duration = Duration::from_secs(120);
/// Wait before surfacing an error on initial open with no cached data yet.
const INITIAL_ERROR_AFTER: Duration = Duration::from_secs(20);

struct LimitBar {
    title: String,
    remaining: f64,
    detail: Option<String>,
    reset: Option<i64>,
    sort_key: u64,
}

struct UsageReport {
    plan: Option<String>,
    bars: Vec<LimitBar>,
    lines: Vec<(String, String)>,
    note: Option<String>,
}

enum FetchError {
    /// Immediate user-actionable state (signed out, missing binary, bad key).
    Actionable(String),
    /// Transient fetch/timeout/parse failure — stays silent until sustained outage.
    Transient,
}

fn live_supported(provider: Provider, has_key: bool) -> bool {
    match provider {
        Provider::Codex | Provider::ClaudeCode | Provider::Antigravity | Provider::OpenCode => true,
        Provider::OpenRouter => has_key,
        _ => false,
    }
}

fn is_actionable(msg: &str) -> bool {
    let lower = msg.to_ascii_lowercase();
    lower.contains("was not found")
        || lower.contains("signed out")
        || lower.contains("not logged in")
        || lower.contains("sign in")
        || lower.contains("check the api key")
        || lower.contains("add your ")
        || lower.contains("requires ")
        || lower.contains("unsupported claude code sign-in")
}

fn safe_label(text: &str, max_chars: usize) -> Option<String> {
    let trimmed = text.trim();
    if trimmed.is_empty()
        || trimmed.chars().count() > max_chars
        || trimmed.chars().any(char::is_control)
        || crate::assistant::sensitive(trimmed)
    {
        return None;
    }
    Some(trimmed.to_owned())
}

fn title_case_plan(raw: &str) -> Option<String> {
    let clean = safe_label(raw, 32)?;
    let normalized = clean.replace(['_', '-'], " ");
    let titled = normalized
        .split_whitespace()
        .map(|w| {
            let mut chars = w.chars();
            match chars.next() {
                Some(first) => format!("{}{}", first.to_uppercase(), chars.as_str().to_lowercase()),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ");
    (!titled.is_empty()).then_some(titled)
}

fn codex_title_for(key: &str, mins: Option<u64>) -> (String, u64) {
    match mins {
        Some(300) => ("Five Hour Limit Remaining".into(), 300),
        Some(10_080) => ("Weekly Limit Remaining".into(), 10_080),
        Some(43_200) => ("Monthly Limit Remaining".into(), 43_200),
        Some(m @ 1..=99_999) if m % 1440 == 0 => {
            let days = m / 1440;
            let unit = if days == 1 { "Day" } else { "Days" };
            (format!("{days}-{unit} Limit Remaining"), m)
        }
        Some(m @ 1..=99_999) if m % 60 == 0 => {
            let hours = m / 60;
            let unit = if hours == 1 { "Hour" } else { "Hours" };
            (format!("{hours}-{unit} Limit Remaining"), m)
        }
        Some(m @ 1..=99_999) => (format!("{m}-Minute Limit Remaining"), m),
        _ => (
            match key {
                "primary" => "Primary Limit Remaining".into(),
                "secondary" => "Secondary Limit Remaining".into(),
                _ => "Limit Remaining".into(),
            },
            0,
        ),
    }
}

fn days_in_month(year: i64, month: i64) -> i64 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if (year % 4 == 0 && year % 100 != 0) || year % 400 == 0 {
                29
            } else {
                28
            }
        }
        _ => 0,
    }
}

/// Parses an RFC 3339 timestamp (`YYYY-MM-DDTHH:MM:SS[.frac](Z|+HH:MM|-HH:MM)`) into Unix seconds.
fn parse_rfc3339_utc(s: &str) -> Option<i64> {
    let b = s.trim().as_bytes();
    if b.len() < 20 {
        return None;
    }
    let digits = |range: std::ops::Range<usize>| -> Option<i64> {
        let slice = b.get(range)?;
        if !slice.iter().all(u8::is_ascii_digit) {
            return None;
        }
        std::str::from_utf8(slice).ok()?.parse().ok()
    };
    if b[4] != b'-' || b[7] != b'-' || !matches!(b[10], b'T' | b't' | b' ') || b[13] != b':' || b[16] != b':' {
        return None;
    }
    let year = digits(0..4)?;
    let month = digits(5..7)?;
    let day = digits(8..10)?;
    let hour = digits(11..13)?;
    let min = digits(14..16)?;
    let sec = digits(17..19)?;
    if !(1970..=9999).contains(&year)
        || !(1..=12).contains(&month)
        || !(1..=days_in_month(year, month)).contains(&day)
        || !(0..=23).contains(&hour)
        || !(0..=59).contains(&min)
        || !(0..=60).contains(&sec)
    {
        return None;
    }
    let mut pos = 19;
    if b.get(pos) == Some(&b'.') {
        pos += 1;
        let start = pos;
        while b.get(pos).is_some_and(u8::is_ascii_digit) {
            pos += 1;
        }
        if pos == start {
            return None;
        }
    }
    let offset_secs = match b.get(pos).copied()? {
        b'Z' | b'z' if pos + 1 == b.len() => 0,
        sign @ (b'+' | b'-') if pos + 6 == b.len() && b[pos + 3] == b':' => {
            let off_h = digits(pos + 1..pos + 3)?;
            let off_m = digits(pos + 4..pos + 6)?;
            if !(0..=23).contains(&off_h) || !(0..=59).contains(&off_m) {
                return None;
            }
            let total = off_h * 3600 + off_m * 60;
            if sign == b'+' { total } else { -total }
        }
        _ => return None,
    };
    // Howard Hinnant's civil-to-days algorithm (days since 1970-01-01).
    let y = year - i64::from(month <= 2);
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let doy = (153 * (month + if month > 2 { -3 } else { 9 }) + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    let ts = days * 86_400 + hour * 3600 + min * 60 + sec.min(59) - offset_secs;
    (1..253_402_300_800).contains(&ts).then_some(ts)
}

fn parse_timestamp(val: &Value) -> Option<i64> {
    if let Some(s) = val.as_str() {
        return parse_rfc3339_utc(s);
    }
    let raw = val.as_i64().or_else(|| val.as_f64().filter(|f| f.is_finite()).map(|f| f as i64))?;
    let secs = if raw > 1_000_000_000_000 { raw / 1000 } else { raw };
    (1..253_402_300_800).contains(&secs).then_some(secs)
}

fn parse_codex(data: &str) -> Option<UsageReport> {
    let limits: Value = serde_json::from_str(data).ok()?;
    let mut bars = Vec::new();
    for key in ["primary", "secondary"] {
        let w = &limits[key];
        if w.is_null() {
            continue;
        }
        let used = w["usedPercent"].as_f64()?;
        if !used.is_finite() || !(0.0..=100.0).contains(&used) {
            return None;
        }
        let (title, sort_key) = codex_title_for(key, w["windowDurationMins"].as_u64());
        let reset = parse_timestamp(&w["resetsAt"]);
        bars.push(LimitBar { title, remaining: (100.0 - used).clamp(0.0, 100.0), detail: None, reset, sort_key });
    }
    if bars.is_empty() {
        return None;
    }
    bars.sort_by_key(|a| std::cmp::Reverse(a.sort_key));
    Some(UsageReport { plan: None, bars, lines: Vec::new(), note: None })
}

fn parse_claude(data: &str) -> Option<UsageReport> {
    let root: Value = serde_json::from_str(data).ok()?;
    if !root.is_object() {
        return None;
    }
    let mut bars = Vec::new();
    let plan = root["subscription_type"].as_str().and_then(title_case_plan);
    let limits = &root["rate_limits"];
    if limits.is_object() {
        let entries = [
            ("seven_day", "Weekly Limit Remaining", 10_080),
            ("five_hour", "Five Hour Limit Remaining", 300),
            ("seven_day_opus", "Weekly Opus Limit Remaining", 10_070),
            ("seven_day_sonnet", "Weekly Sonnet Limit Remaining", 10_060),
        ];
        for (key, title, sort_key) in entries {
            let w = &limits[key];
            if !w.is_object() {
                continue;
            }
            let used = w["utilization_precise"]
                .as_f64()
                .filter(|v| v.is_finite() && (0.0..=100.0).contains(v))
                .or_else(|| w["utilization"].as_f64().filter(|v| v.is_finite() && (0.0..=100.0).contains(v)));
            let Some(used) = used else { continue };
            let detail = match (w["remaining_dollars"].as_f64(), w["limit_dollars"].as_f64()) {
                (Some(rem), Some(lim)) if rem.is_finite() && lim.is_finite() && lim > 0.0 => {
                    Some(format!("${:.2} / ${:.2} left", rem.max(0.0), lim))
                }
                _ => None,
            };
            bars.push(LimitBar {
                title: title.into(),
                remaining: (100.0 - used).clamp(0.0, 100.0),
                detail,
                reset: parse_timestamp(&w["resets_at"]),
                sort_key,
            });
        }
        let extra = &limits["extra_usage"];
        if extra["is_enabled"].as_bool() == Some(true) {
            let pct = extra["utilization"]
                .as_f64()
                .filter(|v| v.is_finite() && (0.0..=100.0).contains(v))
                .or_else(|| {
                    let used = extra["used_credits"].as_f64()?;
                    let limit = extra["monthly_limit"].as_f64()?;
                    (used.is_finite() && limit.is_finite() && limit > 0.0)
                        .then_some((used / limit * 100.0).clamp(0.0, 100.0))
                });
            if let Some(used) = pct {
                let detail = match (extra["used_credits"].as_f64(), extra["monthly_limit"].as_f64()) {
                    (Some(u), Some(l)) if u.is_finite() && l.is_finite() && l > 0.0 => {
                        Some(format!("${:.2} / ${:.2} left", (l - u).max(0.0) / 100.0, l / 100.0))
                    }
                    _ => None,
                };
                bars.push(LimitBar {
                    title: "Extra Usage Remaining".into(),
                    remaining: (100.0 - used).clamp(0.0, 100.0),
                    detail,
                    reset: None,
                    sort_key: 100,
                });
            }
        }
    }
    bars.sort_by_key(|a| std::cmp::Reverse(a.sort_key));
    let note = if bars.is_empty() {
        if root["rate_limits_available"].as_bool() == Some(false) {
            Some("Rate limits are not reported for this Claude account (for example API-key billing).".into())
        } else {
            return None;
        }
    } else {
        None
    };
    Some(UsageReport { plan, bars, lines: Vec::new(), note })
}

fn extract_remaining_percent(obj: &Value) -> Option<f64> {
    for key in ["remainingFraction", "remaining_fraction"] {
        if let Some(v) = obj[key].as_f64().filter(|v| v.is_finite() && (0.0..=1.0).contains(v)) {
            return Some((v * 100.0).clamp(0.0, 100.0));
        }
    }
    for key in ["remainingPercent", "remaining_percent", "remaining"] {
        if let Some(v) = obj[key].as_f64().filter(|v| v.is_finite() && (0.0..=100.0).contains(v)) {
            return Some(v.clamp(0.0, 100.0));
        }
    }
    for key in ["usedFraction", "used_fraction"] {
        if let Some(v) = obj[key].as_f64().filter(|v| v.is_finite() && (0.0..=1.0).contains(v)) {
            return Some(((1.0 - v) * 100.0).clamp(0.0, 100.0));
        }
    }
    for key in ["usedPercent", "used_percent", "utilization", "used"] {
        if let Some(v) = obj[key].as_f64().filter(|v| v.is_finite() && (0.0..=100.0).contains(v)) {
            return Some((100.0 - v).clamp(0.0, 100.0));
        }
    }
    None
}

fn extract_reset(obj: &Value) -> Option<i64> {
    ["resetTime", "reset_time", "resetsAt", "resets_at", "resetAt", "reset_at"]
        .into_iter()
        .find_map(|k| parse_timestamp(&obj[k]))
}

fn parse_antigravity(data: &str) -> Option<UsageReport> {
    let value: Value = serde_json::from_str(data).ok()?;
    let root = value.get("data").or_else(|| value.get("usage")).unwrap_or(&value);
    let mut bars = Vec::new();
    let mut lines = Vec::new();
    let plan = ["plan", "tier", "planName", "subscriptionTier", "subscription_type"]
        .into_iter()
        .find_map(|k| root[k].as_str().or_else(|| value[k].as_str()))
        .and_then(title_case_plan);
    let list = root.as_array().or_else(|| {
        ["buckets", "quotas", "windows", "models", "limits", "tiers"].into_iter().find_map(|k| root[k].as_array())
    });
    if let Some(items) = list {
        for (idx, item) in items.iter().enumerate() {
            let Some(remaining) = extract_remaining_percent(item) else { continue };
            let name = ["label", "name", "title", "model", "modelId", "family", "bucket"]
                .into_iter()
                .find_map(|k| item[k].as_str())
                .and_then(|s| safe_label(s, 48))
                .unwrap_or_else(|| format!("Quota {}", idx + 1));
            if bars.iter().any(|b: &LimitBar| b.title == name) {
                continue;
            }
            bars.push(LimitBar {
                title: name,
                remaining,
                detail: None,
                reset: extract_reset(item),
                sort_key: (1000usize.saturating_sub(idx)) as u64,
            });
            if bars.len() >= 8 {
                break;
            }
        }
    } else if let Some(map) = root.as_object() {
        for (idx, (k, v)) in map.iter().enumerate() {
            if !v.is_object() {
                continue;
            }
            let Some(remaining) = extract_remaining_percent(v) else { continue };
            let Some(title) = safe_label(k, 48) else { continue };
            bars.push(LimitBar {
                title,
                remaining,
                detail: None,
                reset: extract_reset(v),
                sort_key: (1000usize.saturating_sub(idx)) as u64,
            });
            if bars.len() >= 8 {
                break;
            }
        }
    }
    if let Some(credits) = ["remainingCredits", "remaining_credits", "credits"]
        .into_iter()
        .find_map(|k| root[k].as_f64().filter(|v| v.is_finite() && *v >= 0.0))
    {
        lines.push(("Credits".into(), format_compact_f64(credits)));
    }
    if bars.is_empty() && lines.is_empty() && plan.is_none() {
        return None;
    }
    Some(UsageReport { plan, bars, lines, note: None })
}

fn format_compact_u64(n: u64) -> String {
    if n >= 1_000_000_000 {
        format!("{:.2}B", n as f64 / 1_000_000_000.0)
    } else if n >= 1_000_000 {
        format!("{:.2}M", n as f64 / 1_000_000.0)
    } else if n >= 1_000 {
        format!("{:.1}K", n as f64 / 1_000.0)
    } else {
        n.to_string()
    }
}

fn format_compact_f64(n: f64) -> String {
    if (n - n.round()).abs() < 0.01 && n < 1e15 { format_compact_u64(n.round() as u64) } else { format!("{n:.2}") }
}

fn parse_opencode(data: &str) -> Option<UsageReport> {
    let root: Value = serde_json::from_str(data).ok()?;
    if !root.is_object() {
        return None;
    }
    let sessions = root["sessions"].as_u64()?;
    let prompts = root["prompts"].as_u64().unwrap_or(0);
    let tokens = &root["tokens"];
    let input = tokens["input"].as_u64().unwrap_or(0);
    let output = tokens["output"].as_u64().unwrap_or(0);
    let cache_read = tokens["cache"]["read"].as_u64().unwrap_or(0);
    let cost = root["cost"].as_f64().filter(|c| c.is_finite() && *c >= 0.0).unwrap_or(0.0);

    let mut lines = Vec::new();
    let s_word = if sessions == 1 { "session" } else { "sessions" };
    let p_word = if prompts == 1 { "prompt" } else { "prompts" };
    lines.push(("Last 7 days".into(), format!("{sessions} {s_word} · {prompts} {p_word}")));
    if input > 0 || output > 0 {
        lines.push((
            "Tokens".into(),
            format!("{} in · {} out", format_compact_u64(input), format_compact_u64(output)),
        ));
    }
    if cache_read > 0 {
        lines.push(("Cache read".into(), format_compact_u64(cache_read)));
    }
    if cost > 0.005 {
        lines.push(("Spend (7d)".into(), format!("${cost:.2}")));
    }
    let note = (sessions == 0 && prompts == 0).then(|| "No OpenCode activity in the last 7 days.".into());
    Some(UsageReport { plan: None, bars: Vec::new(), lines, note })
}

fn parse_openrouter(data: &str) -> Option<UsageReport> {
    let root: Value = serde_json::from_str(data).ok()?;
    let info = root.get("data").filter(|v| v.is_object()).unwrap_or(&root);
    if !info.is_object() {
        return None;
    }
    let mut bars = Vec::new();
    let mut lines = Vec::new();

    if let (Some(limit), Some(remaining_usd)) = (
        info["limit"].as_f64().filter(|v| v.is_finite() && *v > 0.0),
        info["limit_remaining"].as_f64().filter(|v| v.is_finite()),
    ) {
        let title = match info["limit_reset"].as_str() {
            Some("daily") => "Daily Key Limit Remaining",
            Some("weekly") => "Weekly Key Limit Remaining",
            Some("monthly") => "Monthly Key Limit Remaining",
            _ => "Key Limit Remaining",
        };
        let remaining_pct = (remaining_usd / limit * 100.0).clamp(0.0, 100.0);
        bars.push(LimitBar {
            title: title.into(),
            remaining: remaining_pct,
            detail: Some(format!("${:.2} / ${:.2} left", remaining_usd.max(0.0), limit)),
            reset: None,
            sort_key: 100,
        });
    }

    for (key, label) in [("usage_daily", "Today"), ("usage_weekly", "This week"), ("usage_monthly", "This month")]
    {
        if let Some(v) = info[key].as_f64().filter(|v| v.is_finite() && *v >= 0.0) {
            lines.push((label.into(), format!("${v:.2}")));
        }
    }
    if lines.is_empty()
        && let Some(v) = info["usage"].as_f64().filter(|v| v.is_finite() && *v >= 0.0)
    {
        lines.push(("Total spend".into(), format!("${v:.2}")));
    }
    if info["is_free_tier"].as_bool() == Some(true) {
        lines.push(("Tier".into(), "Free tier".into()));
    }

    if bars.is_empty() && lines.is_empty() {
        return None;
    }
    let note = bars.is_empty().then(|| "No credit cap set on this API key.".into());
    Some(UsageReport { plan: None, bars, lines, note })
}

fn parse_for(provider: Provider, data: &str) -> Option<UsageReport> {
    match provider {
        Provider::Codex => parse_codex(data),
        Provider::ClaudeCode => parse_claude(data),
        Provider::Antigravity => parse_antigravity(data),
        Provider::OpenCode => parse_opencode(data),
        Provider::OpenRouter => parse_openrouter(data),
        _ => None,
    }
}

fn unix_now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs() as i64
}

fn local_time(seconds: i64) -> String {
    embedded_lab::platform::local_time(seconds).map_or("unknown".into(), |[_, month, day, hour, minute]| {
        format!("{month:02}-{day:02} {hour:02}:{minute:02}")
    })
}

fn format_countdown(reset: i64, now: i64) -> String {
    let diff = reset - now;
    if diff <= 0 {
        return "Refreshes now".into();
    }
    let total_mins = (diff + 59) / 60;
    let days = total_mins / 1440;
    let hours = (total_mins % 1440) / 60;
    let mins = total_mins % 60;
    if days > 0 {
        format!("Refreshes in {days}d {hours}h {mins}m")
    } else if hours > 0 {
        format!("Refreshes in {hours}h {mins}m")
    } else {
        format!("Refreshes in {mins}m")
    }
}

fn format_percent(remaining: f64) -> String {
    let rounded_whole = remaining.round();
    if (remaining - rounded_whole).abs() < 0.05 {
        format!("{rounded_whole:.0}%")
    } else {
        format!("{remaining:.1}%")
    }
}

struct Snapshot {
    report: UsageReport,
    updated: i64,
}

#[derive(Default)]
pub struct Usage {
    open: bool,
    provider: Option<Provider>,
    report: Option<UsageReport>,
    updated: Option<i64>,
    last_started: Option<Instant>,
    last_ok: Option<Instant>,
    failed_since: Option<Instant>,
    action_error: Option<String>,
    stop: Arc<AtomicBool>,
    job: Option<JoinHandle<std::result::Result<Snapshot, FetchError>>>,
    #[cfg(test)]
    pub scripted: Option<String>,
}

impl Drop for Usage {
    fn drop(&mut self) {
        if let Some(job) = self.job.take() {
            self.stop.store(true, Ordering::Relaxed);
            let _ = job.join();
        }
    }
}

impl Usage {
    pub fn is_open(&self) -> bool {
        self.open
    }

    pub fn open(&mut self, provider: Provider, key: Option<&Secret>, ctx: &Context) {
        if self.provider != Some(provider) {
            self.clear_state();
            self.provider = Some(provider);
        }
        self.open = true;
        if live_supported(provider, key.is_some()) {
            self.refresh(provider, key, ctx);
        }
    }

    pub fn close(&mut self) {
        self.open = false;
        if self.job.is_some() {
            self.stop.store(true, Ordering::Relaxed);
        }
    }

    fn clear_state(&mut self) {
        if self.job.is_some() {
            self.stop.store(true, Ordering::Relaxed);
        }
        self.report = None;
        self.updated = None;
        self.last_started = None;
        self.last_ok = None;
        self.failed_since = None;
        self.action_error = None;
    }

    pub fn reset(&mut self) {
        self.open = false;
        self.provider = None;
        self.clear_state();
    }

    fn refresh(&mut self, provider: Provider, key: Option<&Secret>, ctx: &Context) {
        if self.job.is_some() {
            return;
        }
        self.last_started = Some(Instant::now());
        let stop = self.stop.clone();
        let key = key.cloned();
        #[cfg(test)]
        let scripted = self.scripted.take();
        self.job = thread::Builder::new()
            .name("siflux-usage".into())
            .spawn(move || {
                let read = || -> crate::Result<String> {
                    match provider {
                        Provider::Codex => codex::limits(&stop),
                        Provider::ClaudeCode => claude::usage(&stop),
                        Provider::Antigravity => antigravity::usage(&stop),
                        Provider::OpenCode => opencode::usage(&stop),
                        Provider::OpenRouter => {
                            let Some(secret) = &key else {
                                return Err("Add your OpenRouter API key first.".into());
                            };
                            api::openrouter_usage(secret.expose(), &stop)
                        }
                        _ => Err("Unsupported provider".into()),
                    }
                };
                #[cfg(test)]
                let raw: crate::Result<String> = {
                    let _ = read;
                    scripted.ok_or_else(|| "no scripted usage".into())
                };
                #[cfg(not(test))]
                let raw = read();
                match raw {
                    Ok(data) => match parse_for(provider, &data) {
                        Some(report) => Ok(Snapshot { report, updated: unix_now() }),
                        None => Err(FetchError::Transient),
                    },
                    Err(e) => {
                        let msg = e.to_string();
                        if is_actionable(&msg) {
                            Err(FetchError::Actionable(msg))
                        } else {
                            Err(FetchError::Transient)
                        }
                    }
                }
            })
            .ok();
        if self.job.is_none() {
            self.failed_since.get_or_insert_with(Instant::now);
        }
        ctx.request_repaint();
    }

    fn poll(&mut self, ctx: &Context) {
        let Some(job) = &self.job else { return };
        if !job.is_finished() {
            ctx.request_repaint_after(Duration::from_millis(100));
            return;
        }
        let result = self.job.take().and_then(|job| job.join().ok());
        let cancelled = self.stop.swap(false, Ordering::Relaxed);
        if cancelled {
            return;
        }
        match result {
            Some(Ok(snapshot)) => {
                self.report = Some(snapshot.report);
                self.updated = Some(snapshot.updated);
                self.last_ok = Some(Instant::now());
                self.failed_since = None;
                self.action_error = None;
            }
            Some(Err(FetchError::Actionable(msg))) => {
                self.action_error = Some(msg);
                self.failed_since = None;
            }
            _ => {
                self.action_error = None;
                self.failed_since.get_or_insert_with(Instant::now);
            }
        }
    }

    /// True only when a live provider has failed to respond for a sustained outage.
    fn show_error(&self) -> bool {
        let Some(since) = self.failed_since else { return false };
        if self.report.is_none() {
            since.elapsed() >= INITIAL_ERROR_AFTER
        } else {
            self.last_ok.is_none_or(|ok| ok.elapsed() >= ERROR_AFTER) && since.elapsed() >= ERROR_AFTER
        }
    }

    /// Renders the dismissible `/usage` card floating at the top of the chat panel.
    /// Returns `true` when the user closed it via its close button.
    pub fn show(
        &mut self,
        ctx: &Context,
        stream_rect: Rect,
        provider: Provider,
        key: Option<&Secret>,
        model_label: &str,
        message_count: usize,
    ) -> bool {
        self.poll(ctx);
        if !self.open {
            return false;
        }
        if self.provider != Some(provider) {
            self.clear_state();
            self.provider = Some(provider);
        }
        let live = live_supported(provider, key.is_some());
        if live && self.job.is_none() && ctx.input(|i| i.focused) {
            match self.last_started.map(|t| t.elapsed()) {
                Some(elapsed) if elapsed >= AUTO_REFRESH => self.refresh(provider, key, ctx),
                Some(elapsed) => ctx.request_repaint_after(AUTO_REFRESH - elapsed),
                None => self.refresh(provider, key, ctx),
            }
        }
        let now = unix_now();
        let width = (stream_rect.width() - 20.).clamp(220., 440.);
        let pos = pos2(stream_rect.left() + 10., stream_rect.top() + 8.);
        let mut close = false;

        Area::new(Id::new("chat-usage-overlay"))
            .order(Order::Foreground)
            .fixed_pos(pos)
            .show(ctx, |ui| {
                let mut frame = chat_popup_frame(ui.style());
                frame.inner_margin = Margin::ZERO;
                frame.shadow = Shadow {
                    offset: [0, 6],
                    blur: 16,
                    spread: 0,
                    color: Color32::from_black_alpha(120),
                };
                frame.show(ui, |ui| {
                    ui.set_width(width);
                    ui.spacing_mut().item_spacing.y = 0.;

                    // Card header: provider icon + "Usage · Provider [· Plan]" on left; × close button on right.
                    let plan_label = self.report.as_ref().and_then(|r| r.plan.as_deref());
                    Frame::new().inner_margin(Margin::symmetric(10, 5)).fill(rgb(0x1f232c)).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 5.;
                            let (icon_rect, _) = ui.allocate_exact_size(vec2(14., 14.), Sense::hover());
                            paint_chat_icon(ui.painter(), icon_rect.center(), ChatIcon::Provider(provider), INK);
                            ui.label(
                                RichText::new("Usage")
                                    .font(FontId::new(12., bold_family()))
                                    .color(Color32::WHITE),
                            );
                            let sub = match plan_label {
                                Some(plan) => format!("· {} · {plan}", provider.label()),
                                None => format!("· {}", provider.label()),
                            };
                            ui.label(RichText::new(sub).size(11.).color(MUTED));
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                let close_btn = chat_footer_button_id(
                                    ui,
                                    Id::new(("chat", "usage-close")),
                                    "×",
                                    ChatBtnStyle::Quiet,
                                    true,
                                    20.,
                                    None,
                                    false,
                                    None,
                                );
                                close_btn
                                    .widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, "Close usage"));
                                if close_btn.on_hover_text("Close (Esc)").clicked() {
                                    close = true;
                                }
                            });
                        });
                    });
                    ui.painter().hline(
                        ui.max_rect().x_range(),
                        ui.cursor().top(),
                        Stroke::new(1_f32, rgb(0x2d3342)),
                    );

                    // Card body (explicit spacing to avoid egui double-spacing around add_space)
                    Frame::new().inner_margin(Margin::symmetric(10, 8)).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.spacing_mut().item_spacing.y = 0.;
                        if live {
                            let show_error = self.show_error();
                            if let Some(report) = &self.report {
                                for (idx, bar) in report.bars.iter().enumerate() {
                                    if idx > 0 {
                                        ui.add_space(8.);
                                    }
                                    paint_limit_block(ui, bar, now, show_error);
                                }
                                if !report.lines.is_empty() {
                                    if !report.bars.is_empty() {
                                        ui.add_space(6.);
                                        ui.painter().hline(
                                            ui.max_rect().x_range(),
                                            ui.cursor().top(),
                                            Stroke::new(1_f32, rgb(0x262b38)),
                                        );
                                        ui.add_space(5.);
                                    }
                                    for (idx, (label, value)) in report.lines.iter().enumerate() {
                                        if idx > 0 {
                                            ui.add_space(3.);
                                        }
                                        ui.horizontal(|ui| {
                                            ui.label(RichText::new(label).size(11.).color(MUTED));
                                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                                ui.label(
                                                    RichText::new(value)
                                                        .size(11.)
                                                        .color(if show_error { MUTED } else { rgb(0xd0d8ea) }),
                                                );
                                            });
                                        });
                                    }
                                }
                                if let Some(note) = &report.note {
                                    if !report.bars.is_empty() || !report.lines.is_empty() {
                                        ui.add_space(5.);
                                    }
                                    ui.add(Label::new(RichText::new(note).size(11.5).color(MUTED)).wrap());
                                }
                                if let Some(err) = &self.action_error {
                                    ui.add_space(5.);
                                    ui.add(Label::new(RichText::new(err).size(11.).color(AMBER)).wrap());
                                } else if show_error {
                                    ui.add_space(5.);
                                    ui.add(
                                        Label::new(
                                            RichText::new(format!(
                                                "{} has not responded recently. Showing last values.",
                                                provider.label()
                                            ))
                                            .size(10.5)
                                            .color(AMBER),
                                        )
                                        .wrap(),
                                    );
                                }
                            } else if let Some(err) = &self.action_error {
                                ui.add(Label::new(RichText::new(err).size(11.5).color(rgb(0xf0b4b6))).wrap());
                            } else if show_error {
                                ui.add(
                                    Label::new(
                                        RichText::new(format!(
                                            "{} did not respond. Check sign-in and connectivity.",
                                            provider.label()
                                        ))
                                        .size(11.5)
                                        .color(rgb(0xf0b4b6)),
                                    )
                                    .wrap(),
                                );
                            } else {
                                ui.label(
                                    RichText::new(format!("Checking {} usage…", provider.label()))
                                        .size(11.5)
                                        .color(MUTED),
                                );
                            }
                            ui.add_space(7.);
                            ui.horizontal(|ui| {
                                if let Some(t) = self.updated {
                                    ui.label(
                                        RichText::new(format!("Updated {}", local_time(t)))
                                            .size(10.)
                                            .color(rgb(0x7c8294)),
                                    );
                                }
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    ui.label(RichText::new("Esc to close").size(10.).color(rgb(0x6b7182)));
                                });
                            });
                        } else {
                            let hint = match provider {
                                Provider::Ollama | Provider::LmStudio => {
                                    "Local server — no cloud rate limits apply.".to_owned()
                                }
                                Provider::OpenRouter => {
                                    "Add your OpenRouter API key to view credit limits and spend.".to_owned()
                                }
                                Provider::Copilot => {
                                    "GitHub Copilot CLI does not expose account usage non-interactively. Run `copilot` and use `/usage` in a terminal, or check GitHub billing.".to_owned()
                                }
                                _ => format!(
                                    "Standard {} API keys do not expose account usage. Check your provider dashboard for billing and limits.",
                                    provider.label()
                                ),
                            };
                            ui.add(Label::new(RichText::new(hint).size(11.5).color(MUTED)).wrap());
                            ui.add_space(6.);
                            let turns = if message_count == 1 {
                                "1 message".into()
                            } else {
                                format!("{message_count} messages")
                            };
                            let summary = if model_label.is_empty() {
                                turns
                            } else {
                                format!("{model_label} · {turns}")
                            };
                            ui.horizontal(|ui| {
                                ui.label(RichText::new(summary).size(10.5).color(rgb(0x9aa4bd)));
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    ui.label(RichText::new("Esc to close").size(10.).color(rgb(0x6b7182)));
                                });
                            });
                        }
                    });
                });
            });

        if close {
            self.close();
        }
        close
    }
}

fn paint_limit_block(ui: &mut Ui, bar: &LimitBar, now: i64, stale: bool) {
    let bar_color = if stale {
        MUTED
    } else if bar.remaining <= 10.0 {
        rgb(0xe6555d)
    } else if bar.remaining <= 25.0 {
        rgb(0xeb8b4c)
    } else if bar.remaining <= 50.0 {
        rgb(0xe6c84f)
    } else {
        rgb(0x52dc99)
    };
    let pct = format_percent(bar.remaining);
    ui.horizontal(|ui| {
        ui.label(RichText::new(&bar.title).size(11.5).color(rgb(0xc8d2e8)));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.label(RichText::new(&pct).size(11.5).color(if stale { rgb(0xeb8b4c) } else { Color32::WHITE }));
        });
    });
    ui.add_space(3.);
    let bar_w = ui.available_width();
    let (bar_rect, bar_res) = ui.allocate_exact_size(vec2(bar_w, 7.), Sense::hover());
    let p = ui.painter();
    p.rect(bar_rect, 2., rgb(0x252a38), Stroke::new(1_f32, rgb(0x333a4d)), StrokeKind::Inside);
    let inner = bar_rect.shrink(1.);
    let fill_w = (inner.width() * (bar.remaining as f32 / 100.0)).clamp(0., inner.width());
    if fill_w > 0.5 {
        let fill_rect = Rect::from_min_size(inner.min, vec2(fill_w, inner.height()));
        p.rect_filled(fill_rect, 1., bar_color);
    }
    if let Some(reset) = bar.reset {
        let tip = format!("{} left · resets {}", pct, local_time(reset));
        bar_res.on_hover_text(tip);
    } else if let Some(detail) = &bar.detail {
        bar_res.on_hover_text(detail);
    }
    if bar.reset.is_some() || bar.detail.is_some() {
        ui.add_space(3.);
        ui.horizontal(|ui| {
            if let Some(reset) = bar.reset {
                let countdown = format_countdown(reset, now);
                let sub_color = if stale { MUTED } else { rgb(0x88c9a8) };
                ui.label(RichText::new(countdown).size(10.5).color(sub_color));
            }
            if let Some(detail) = &bar.detail {
                if bar.reset.is_some() {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.label(RichText::new(detail).size(10.5).color(rgb(0x8d96ad)));
                    });
                } else {
                    ui.label(RichText::new(detail).size(10.5).color(rgb(0x88c9a8)));
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_rfc3339_timestamps_accurately() {
        assert_eq!(parse_rfc3339_utc("1970-01-01T00:00:01Z"), Some(1));
        assert_eq!(parse_rfc3339_utc("2026-12-25T17:50:00+00:00"), Some(1_798_221_000));
        assert_eq!(parse_rfc3339_utc("2026-12-25T19:50:00+02:00"), Some(1_798_221_000));
        assert_eq!(parse_rfc3339_utc("2026-12-25T12:50:00.500-05:00"), Some(1_798_221_000));
        assert_eq!(parse_rfc3339_utc("2024-02-29T00:00:00Z"), Some(1_709_164_800));
        for bad in ["", "2025-02-29T00:00:00Z", "not-a-date", "2026-13-01T00:00:00Z", "2026-12-25T25:00:00Z"] {
            assert!(parse_rfc3339_utc(bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn parses_codex_limits_and_formats_countdowns() {
        let data = r#"{
            "primary": {"usedPercent": 38.14, "windowDurationMins": 300, "resetsAt": 7900},
            "secondary": {"usedPercent": 10.37, "windowDurationMins": 10080, "resetsAt": 160000}
        }"#;
        let report = parse_codex(data).unwrap();
        assert_eq!(report.bars.len(), 2);
        assert_eq!(report.bars[0].title, "Weekly Limit Remaining");
        assert_eq!(report.bars[1].title, "Five Hour Limit Remaining");
        assert_eq!(format_percent(report.bars[0].remaining), "89.6%");
        assert_eq!(format_percent(report.bars[1].remaining), "61.9%");
        assert_eq!(format_percent(65.0), "65%");
        assert_eq!(format_countdown(1000 + 86400 + 20 * 3600 + 5 * 60, 1000), "Refreshes in 1d 20h 5m");
        assert_eq!(format_countdown(1000 + 3600 + 55 * 60, 1000), "Refreshes in 1h 55m");
        assert_eq!(format_countdown(1000 + 14 * 60, 1000), "Refreshes in 14m");
        assert_eq!(format_countdown(1000, 1000), "Refreshes now");
        for bad in ["{}", "null", r#"{"primary":{"usedPercent":101}}"#, r#"{"primary":{"usedPercent":"35"}}"#] {
            assert!(parse_codex(bad).is_none());
        }
    }

    #[test]
    fn parses_claude_code_usage_payload() {
        let data = r#"{
            "subscription_type": "pro",
            "rate_limits_available": true,
            "rate_limits": {
                "five_hour": {"utilization": 45, "utilization_precise": 45, "resets_at": "2026-12-25T17:50:00+00:00"},
                "seven_day": {"utilization": 11, "utilization_precise": 10.1, "resets_at": "2026-12-26T04:00:00+00:00"},
                "seven_day_opus": null,
                "extra_usage": {"is_enabled": true, "monthly_limit": 2000, "used_credits": 500, "utilization": 25}
            }
        }"#;
        let report = parse_claude(data).unwrap();
        assert_eq!(report.bars.len(), 3);
        assert_eq!(report.bars[0].title, "Weekly Limit Remaining");
        assert_eq!(format_percent(report.bars[0].remaining), "89.9%");
        assert_eq!(report.bars[1].title, "Five Hour Limit Remaining");
        assert_eq!(format_percent(report.bars[1].remaining), "55%");
        assert_eq!(report.bars[1].reset, Some(1_798_221_000));
        assert_eq!(report.bars[2].title, "Extra Usage Remaining");
        assert_eq!(report.bars[2].detail.as_deref(), Some("$15.00 / $20.00 left"));
        assert_eq!(report.plan.as_deref(), Some("Pro"));

        let api_key_only = r#"{"rate_limits_available": false, "rate_limits": {}}"#;
        let note_report = parse_claude(api_key_only).unwrap();
        assert!(note_report.bars.is_empty() && note_report.note.is_some());
    }

    #[test]
    fn parses_antigravity_opencode_and_openrouter_usage() {
        let agy = r#"{
            "plan": "pro",
            "buckets": [
                {"label": "Gemini Pro", "remainingFraction": 0.82, "resetTime": "2026-12-25T17:50:00Z"},
                {"label": "Gemini Flash", "usedPercent": 15.0}
            ]
        }"#;
        let agy_report = parse_antigravity(agy).unwrap();
        assert_eq!(agy_report.bars.len(), 2);
        assert_eq!(agy_report.bars[0].title, "Gemini Pro");
        assert_eq!(format_percent(agy_report.bars[0].remaining), "82%");
        assert_eq!(agy_report.bars[0].reset, Some(1_798_221_000));
        assert_eq!(format_percent(agy_report.bars[1].remaining), "85%");
        assert_eq!(agy_report.plan.as_deref(), Some("Pro"));

        let oc = r#"{
            "sessions": 41,
            "prompts": 62,
            "tokens": {"input": 1965227, "output": 135242, "cache": {"read": 43392000}},
            "cost": 1.25
        }"#;
        let oc_report = parse_opencode(oc).unwrap();
        assert!(oc_report.bars.is_empty());
        assert_eq!(oc_report.lines[0], ("Last 7 days".into(), "41 sessions · 62 prompts".into()));
        assert_eq!(oc_report.lines[1], ("Tokens".into(), "1.97M in · 135.2K out".into()));
        assert_eq!(oc_report.lines[2], ("Cache read".into(), "43.39M".into()));
        assert_eq!(oc_report.lines[3], ("Spend (7d)".into(), "$1.25".into()));

        let or = r#"{
            "data": {
                "label": "sk-or-secret-prefix",
                "limit": 20.0,
                "limit_remaining": 14.35,
                "limit_reset": "monthly",
                "usage_daily": 0.42,
                "usage_weekly": 2.10,
                "usage_monthly": 5.65,
                "is_free_tier": false
            }
        }"#;
        let or_report = parse_openrouter(or).unwrap();
        assert_eq!(or_report.bars.len(), 1);
        assert_eq!(or_report.bars[0].title, "Monthly Key Limit Remaining");
        assert_eq!(or_report.bars[0].detail.as_deref(), Some("$14.35 / $20.00 left"));
        assert_eq!(or_report.lines[0], ("Today".into(), "$0.42".into()));
        assert!(!or_report.lines.iter().any(|(_, v)| v.contains("sk-or")));
    }

    #[test]
    fn transient_failure_stays_silent_until_sustained_outage() {
        let mut usage = Usage::default();
        usage.report = parse_codex(r#"{"primary":{"usedPercent":20,"windowDurationMins":300}}"#);
        usage.last_ok = Some(Instant::now());
        usage.failed_since = Some(Instant::now());
        assert!(!usage.show_error(), "single failed refresh should stay silent");
        usage.last_ok = Some(Instant::now() - ERROR_AFTER - Duration::from_secs(1));
        usage.failed_since = Some(Instant::now() - ERROR_AFTER - Duration::from_secs(1));
        assert!(usage.show_error(), "sustained outage surfaces an error");
    }
}
