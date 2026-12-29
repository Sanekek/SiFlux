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
