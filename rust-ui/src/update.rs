//! Core update model: build identity, release channel selection, install-kind detection,
//! version comparison, and SHA-256 verification against GitHub Releases.
#![allow(dead_code)]

use ring::digest;
use serde::{Deserialize, Serialize};
use std::{
    cmp::Ordering,
    env, fs,
    path::{Path, PathBuf},
};

#[cfg(test)]
mod tests;
mod worker;

pub use worker::{Manager, State, cleanup_old_binary};

pub const REPO: &str = "Sanekek/SiFlux";
pub const CHECKSUMS_ASSET: &str = "SHA256SUMS.txt";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Channel {
    #[default]
    Stable,
    Dev,
}

impl Channel {
    pub fn label(self) -> &'static str {
        match self {
            Self::Stable => "Stable",
            Self::Dev => "Dev",
        }
    }

    pub fn from_str_lossy(s: &str) -> Self {
        if s.trim().eq_ignore_ascii_case("dev") { Self::Dev } else { Self::Stable }
    }
}

/// Compile-time identity of the running SiFlux binary.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BuildInfo {
    pub version: String,
    pub commit: String,
    pub channel: Channel,
}

impl BuildInfo {
    pub fn current() -> Self {
        Self {
            version: env!("SIFLUX_BUILD_VERSION").to_owned(),
            commit: env!("SIFLUX_BUILD_COMMIT").to_owned(),
            channel: Channel::from_str_lossy(env!("SIFLUX_BUILD_CHANNEL")),
        }
    }
}

/// How this copy of SiFlux is installed on disk, which determines whether we can
/// swap it in place or should direct the user to their package manager / release page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InstallKind {
    AppImage(PathBuf),
    SelfManaged(PathBuf),
    PackageManaged(PathBuf),
}

impl InstallKind {
    pub fn can_self_update(&self) -> bool {
        !matches!(self, Self::PackageManaged(_))
    }

    pub fn detect() -> Option<Self> {
        let exe = env::current_exe().ok()?;
        let appimage = env::var_os("APPIMAGE").filter(|s| !s.is_empty()).map(PathBuf::from);
        let probe_dir = appimage.as_deref().unwrap_or(&exe).parent()?;
        let writable = is_dir_writable(probe_dir);
        Some(classify_install_kind(&exe, appimage.as_deref(), writable))
    }
}

pub fn classify_install_kind(exe: &Path, appimage: Option<&Path>, dir_writable: bool) -> InstallKind {
    if let Some(path) = appimage {
        return if dir_writable {
            InstallKind::AppImage(path.to_path_buf())
        } else {
            InstallKind::PackageManaged(path.to_path_buf())
        };
    }
    if is_system_managed_path(exe) || !dir_writable {
        return InstallKind::PackageManaged(exe.to_path_buf());
    }
    InstallKind::SelfManaged(exe.to_path_buf())
}

fn is_system_managed_path(path: &Path) -> bool {
    let s = path.to_string_lossy();
    s.starts_with("/usr/")
        || s.starts_with("/nix/store/")
        || s.starts_with("/opt/")
        || s.starts_with("/snap/")
        || s.starts_with("/app/")
}

fn is_dir_writable(dir: &Path) -> bool {
    let probe = dir.join(format!(".siflux-update-probe-{}", std::process::id()));
    match fs::OpenOptions::new().write(true).create_new(true).open(&probe) {
        Ok(_) => {
            let _ = fs::remove_file(&probe);
            true
        }
        Err(_) => false,
    }
}

/// Target platform + package flavor expected in GitHub Release assets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AssetFlavor {
    LinuxAppImage,
    LinuxTarGz,
    WindowsZip,
    MacOsZip,
}

impl AssetFlavor {
    pub fn for_current_host(install: &InstallKind) -> Option<Self> {
        #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
        {
            Some(match install {
                InstallKind::AppImage(_) => Self::LinuxAppImage,
                _ => Self::LinuxTarGz,
            })
        }
        #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
        {
            let _ = install;
            Some(Self::WindowsZip)
        }
        #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
        {
            let _ = install;
            Some(Self::MacOsZip)
        }
        #[cfg(not(any(
            all(target_os = "linux", target_arch = "x86_64"),
            all(target_os = "windows", target_arch = "x86_64"),
            all(target_os = "macos", target_arch = "aarch64")
        )))]
        {
            let _ = install;
            None
        }
    }

    pub fn expected_name(self, tag: &str) -> String {
        match self {
            Self::LinuxAppImage => format!("SiFlux-{tag}-x86_64.AppImage"),
            Self::LinuxTarGz => format!("siflux-{tag}-linux-x86_64.tar.gz"),
            Self::WindowsZip => format!("siflux-{tag}-windows-x86_64.zip"),
            Self::MacOsZip => format!("siflux-{tag}-macos-arm64.zip"),
        }
    }
}

/// Parsed semantic version (e.g. `v0.1.0`, `v0.1.1-dev.2`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SemVer {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
    pub pre: Option<String>,
}

impl SemVer {
    pub fn parse(raw: &str) -> Option<Self> {
        let s = raw.trim().strip_prefix('v').or_else(|| raw.trim().strip_prefix('V')).unwrap_or(raw.trim());
        let (core, pre) = match s.split_once('-') {
            Some((c, p)) if !p.is_empty() => (c, Some(p.to_owned())),
            Some(_) => return None,
            None => (s, None),
        };
        let mut parts = core.split('.');
        let major = parts.next()?.parse().ok()?;
        let minor = parts.next()?.parse().ok()?;
        let patch = parts.next()?.parse().ok()?;
        if parts.next().is_some() {
            return None;
        }
        Some(Self { major, minor, patch, pre })
    }
}

impl Ord for SemVer {
    fn cmp(&self, other: &Self) -> Ordering {
        (self.major, self.minor, self.patch).cmp(&(other.major, other.minor, other.patch)).then_with(|| {
            match (&self.pre, &other.pre) {
                (None, None) => Ordering::Equal,
                (None, Some(_)) => Ordering::Greater,
                (Some(_), None) => Ordering::Less,
                (Some(a), Some(b)) => compare_pre(a, b),
            }
        })
    }
}

impl PartialOrd for SemVer {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

fn compare_pre(a: &str, b: &str) -> Ordering {
    for (left, right) in a.split('.').zip(b.split('.')) {
        let ord = match (left.parse::<u64>(), right.parse::<u64>()) {
            (Ok(x), Ok(y)) => x.cmp(&y),
            (Ok(_), Err(_)) => Ordering::Less,
            (Err(_), Ok(_)) => Ordering::Greater,
            (Err(_), Err(_)) => left.cmp(right),
        };
        if ord != Ordering::Equal {
            return ord;
        }
    }
    a.split('.').count().cmp(&b.split('.').count())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReleaseInfo {
    pub tag: String,
    pub name: String,
    pub body: String,
    pub html_url: String,
    pub prerelease: bool,
    pub commit: Option<String>,
    pub asset_name: Option<String>,
    pub asset_url: Option<String>,
    pub checksums_url: Option<String>,
}

#[derive(Deserialize)]
struct GhRelease {
    tag_name: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    body: String,
    #[serde(default)]
    html_url: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    target_commitish: String,
    #[serde(default)]
    assets: Vec<GhAsset>,
}

#[derive(Deserialize)]
struct GhAsset {
    name: String,
    browser_download_url: String,
}

/// Select the newest eligible release for `channel` from the GitHub `/releases` JSON payload
/// and report it only if it is newer than `current` (or represents a channel switch).
pub fn find_update(
    releases_json: &str,
    channel: Channel,
    current: &BuildInfo,
    flavor: Option<AssetFlavor>,
) -> Result<Option<ReleaseInfo>, String> {
    let releases: Vec<GhRelease> =
        serde_json::from_str(releases_json).map_err(|e| format!("Invalid GitHub release data: {e}"))?;

    let mut best: Option<(Option<SemVer>, usize, GhRelease)> = None;
    for (idx, rel) in releases.into_iter().enumerate() {
        if rel.draft {
            continue;
        }
        if channel == Channel::Stable && rel.prerelease {
            continue;
        }
        let parsed = SemVer::parse(&rel.tag_name);
        // Rolling `dev` or `dev-<sha>` tags are eligible only on the Dev channel.
        if parsed.is_none() && (channel != Channel::Dev || !is_dev_tag(&rel.tag_name)) {
            continue;
        }
        let better = match &best {
            None => true,
            Some((best_ver, best_idx, _)) => match (&parsed, best_ver) {
                (Some(a), Some(b)) => a > b,
                (Some(_), None) => true,
                (None, Some(_)) => false,
                // GitHub returns releases newest-first; keep the earlier index for rolling dev tags.
                (None, None) => idx < *best_idx,
            },
        };
        if better {
            best = Some((parsed, idx, rel));
        }
    }

    let Some((_, _, chosen)) = best else {
        return Ok(None);
    };

    if !is_release_applicable(&chosen, channel, current) {
        return Ok(None);
    }

    let expected = flavor.map(|f| f.expected_name(&chosen.tag_name));
    let asset = expected.as_deref().and_then(|want| chosen.assets.iter().find(|a| a.name == want));
    let checksums = chosen.assets.iter().find(|a| a.name == CHECKSUMS_ASSET);
    let commit = extract_commit(&chosen);

    Ok(Some(ReleaseInfo {
        tag: chosen.tag_name.clone(),
        name: if chosen.name.trim().is_empty() { chosen.tag_name } else { chosen.name },
        body: chosen.body,
        html_url: chosen.html_url,
        prerelease: chosen.prerelease,
        commit,
        asset_name: asset.map(|a| a.name.clone()),
        asset_url: asset.map(|a| a.browser_download_url.clone()),
        checksums_url: checksums.map(|a| a.browser_download_url.clone()),
    }))
}

fn is_dev_tag(tag: &str) -> bool {
    let t = tag.trim();
    t.eq_ignore_ascii_case("dev") || t.starts_with("dev-")
}

fn extract_commit(rel: &GhRelease) -> Option<String> {
    if let Some(sha) = rel.tag_name.strip_prefix("dev-")
        && sha.len() >= 7
        && sha.bytes().all(|b| b.is_ascii_hexdigit())
    {
        return Some(sha[..7].to_ascii_lowercase());
    }
    let marker = "(commit `";
    if let Some(start) = rel.body.find(marker) {
        let rest = &rel.body[start + marker.len()..];
        if let Some(end) = rest.find('`') {
            let sha = rest[..end].trim();
            if sha.len() >= 7 && sha.bytes().all(|b| b.is_ascii_hexdigit()) {
                return Some(sha[..7].to_ascii_lowercase());
            }
        }
    }
    let tc = rel.target_commitish.trim();
    if tc.len() >= 7 && tc.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Some(tc[..7].to_ascii_lowercase());
    }
    None
}

fn is_release_applicable(rel: &GhRelease, channel: Channel, current: &BuildInfo) -> bool {
    // Switching from Dev back to Stable offers the latest Stable release even if the dev tag was higher.
    if current.channel == Channel::Dev && channel == Channel::Stable && !rel.prerelease {
        return rel.tag_name != current.version;
    }

    if let (Some(avail), Some(curr)) = (SemVer::parse(&rel.tag_name), SemVer::parse(&current.version)) {
        return avail > curr;
    }

    // Rolling dev release comparison by commit SHA or tag name.
    if let Some(avail_commit) = extract_commit(rel) {
        let curr_commit = current.commit.trim().to_ascii_lowercase();
        if !curr_commit.is_empty() && curr_commit != "unknown" {
            return !curr_commit.starts_with(&avail_commit) && !avail_commit.starts_with(&curr_commit);
        }
    }
    rel.tag_name != current.version
}

/// Look up the expected 64-character hex SHA-256 digest for `filename` in a `SHA256SUMS.txt` file.
pub fn parse_sha256sums(contents: &str, filename: &str) -> Option<String> {
    for line in contents.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let mut parts = trimmed.split_whitespace();
        let hash = parts.next()?;
        let name = parts.next()?.trim_start_matches('*');
        if name == filename && hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Some(hash.to_ascii_lowercase());
        }
    }
    None
}

/// Verify `data` against an expected 64-character hex SHA-256 digest.
pub fn verify_sha256(data: &[u8], expected_hex: &str) -> bool {
    let expected = expected_hex.trim();
    if expected.len() != 64 || !expected.bytes().all(|b| b.is_ascii_hexdigit()) {
        return false;
    }
    let actual = digest::digest(&digest::SHA256, data);
    let mut hex = String::with_capacity(64);
    for b in actual.as_ref() {
        use std::fmt::Write;
        let _ = write!(&mut hex, "{b:02x}");
    }
    hex.eq_ignore_ascii_case(expected)
}
