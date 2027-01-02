use std::{env, fs, path::Path, process::Command};

const START_YEAR: u32 = 2026;
const FALLBACK_YEAR: u32 = 2027;

fn main() {
    println!("cargo::rerun-if-env-changed=SOURCE_DATE_EPOCH");
    for var in ["SIFLUX_BUILD_VERSION", "SIFLUX_BUILD_COMMIT", "SIFLUX_BUILD_CHANNEL"] {
        println!("cargo::rerun-if-env-changed={var}");
    }
    watch_git_head();

    let end_year = source_date_epoch_year().or_else(git_commit_year).unwrap_or(FALLBACK_YEAR).max(START_YEAR);
    let years = if end_year == START_YEAR { START_YEAR.to_string() } else { format!("{START_YEAR}–{end_year}") };
    println!("cargo::rustc-env=SIFLUX_COPYRIGHT_YEARS={years}");

    let version = env::var("SIFLUX_BUILD_VERSION")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| format!("v{}", env::var("CARGO_PKG_VERSION").unwrap_or_else(|_| "0.1.0".into())));
    let commit = env::var("SIFLUX_BUILD_COMMIT")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .or_else(git_short_head)
        .unwrap_or_else(|| "unknown".into());
    let channel = env::var("SIFLUX_BUILD_CHANNEL")
        .ok()
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| matches!(s.as_str(), "stable" | "dev"))
        .unwrap_or_else(|| infer_channel(&version).into());

    println!("cargo::rustc-env=SIFLUX_BUILD_VERSION={}", version.trim());
    println!("cargo::rustc-env=SIFLUX_BUILD_COMMIT={}", commit.trim());
    println!("cargo::rustc-env=SIFLUX_BUILD_CHANNEL={channel}");
}

fn infer_channel(version: &str) -> &'static str {
    let v = version.trim();
    if v.contains('-') || v.eq_ignore_ascii_case("dev") || v.starts_with("dev-") { "dev" } else { "stable" }
}

fn watch_git_head() {
    let git_dir = Path::new("../.git");
    let head = git_dir.join("HEAD");
    if !head.is_file() {
        return;
    }
    println!("cargo::rerun-if-changed={}", head.display());
    if let Ok(contents) = fs::read_to_string(&head)
        && let Some(reference) = contents.trim().strip_prefix("ref: ")
    {
        let ref_path = git_dir.join(reference);
        if ref_path.is_file() {
            println!("cargo::rerun-if-changed={}", ref_path.display());
        } else {
            let packed = git_dir.join("packed-refs");
            if packed.is_file() {
                println!("cargo::rerun-if-changed={}", packed.display());
            }
        }
    }
}

fn source_date_epoch_year() -> Option<u32> {
    let secs: i64 = env::var("SOURCE_DATE_EPOCH").ok()?.trim().parse().ok()?;
    year_from_unix_secs(secs)
}

fn git_commit_year() -> Option<u32> {
    let output = Command::new("git").args(["log", "-1", "--format=%cs"]).output().ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8(output.stdout).ok()?;
    text.trim().get(..4)?.parse().ok()
}

fn git_short_head() -> Option<String> {
    let output = Command::new("git").args(["rev-parse", "--short=7", "HEAD"]).output().ok()?;
    if !output.status.success() {
        return None;
    }
    let sha = String::from_utf8(output.stdout).ok()?;
    let sha = sha.trim();
    (!sha.is_empty()).then(|| sha.to_owned())
}

/// Convert Unix timestamp seconds to the UTC Gregorian calendar year.
fn year_from_unix_secs(secs: i64) -> Option<u32> {
    let days = secs.div_euclid(86_400);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + i64::from(m <= 2);
    u32::try_from(year).ok()
}
