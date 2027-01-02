//! Core update model: build identity, release channel selection, install-kind detection,
//! version comparison, and SHA-256 verification against GitHub Releases.

use ring::digest;
use serde::{Deserialize, Serialize};
use std::{
    cmp::Ordering,
    env,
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
        let appimage = env::var_os("APPIMAGE")
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
            .filter(|p| p.is_absolute() && p.is_file());
        let probe_dir = if let Some(path) = appimage.as_deref() {
            path.parent()?.to_path_buf()
        } else if cfg!(target_os = "macos")
            && let Some(bundle) = macos_app_bundle(&exe)
        {
            bundle.parent()?.to_path_buf()
        } else {
            exe.parent()?.to_path_buf()
        };
        let writable = embedded_lab::platform::dir_writable(&probe_dir);
        Some(classify_install_kind(&exe, appimage.as_deref(), writable))
    }
}

/// If `exe` is `<dir>/<Name>.app/Contents/MacOS/<binary>`, returns `<dir>/<Name>.app`.
pub fn macos_app_bundle(exe: &Path) -> Option<PathBuf> {
    let macos_dir = exe.parent()?;
    if macos_dir.file_name().and_then(|n| n.to_str()) != Some("MacOS") {
        return None;
    }
    let contents_dir = macos_dir.parent()?;
    if contents_dir.file_name().and_then(|n| n.to_str()) != Some("Contents") {
        return None;
    }
    let bundle_dir = contents_dir.parent()?;
    if bundle_dir.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("app")) {
        Some(bundle_dir.to_path_buf())
    } else {
        None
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

/// Target platform + package flavor expected in GitHub Release assets.
#[allow(dead_code)]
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
    pub body: String,
    pub html_url: String,
    pub prerelease: bool,
    pub commit: Option<String>,
    pub asset_name: Option<String>,
    pub asset_url: Option<String>,
    pub checksums_url: Option<String>,
}

impl ReleaseInfo {
    /// Persistence key for "Skip": uses `dev-<commit>` for rolling `dev` builds so
    /// skipping one rolling build does not silence future `dev` commits.
    pub fn skip_key(&self) -> String {
        if is_dev_tag(&self.tag)
            && let Some(commit) = &self.commit
        {
            return format!("dev-{commit}");
        }
        self.tag.clone()
    }

    /// Human-readable version label, e.g. `dev (abcdef1)` for rolling `dev` builds.
    pub fn display_version(&self) -> String {
        if self.tag.trim().eq_ignore_ascii_case("dev")
            && let Some(commit) = &self.commit
        {
            return format!("dev ({commit})");
        }
        self.tag.clone()
    }
}

#[derive(Deserialize)]
struct GhRelease {
    tag_name: String,
    #[serde(default)]
    body: String,
    #[serde(default)]
    html_url: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    published_at: String,
    #[serde(default)]
    target_commitish: String,
    #[serde(default)]
    assets: Vec<GhAsset>,
}

#[derive(Deserialize)]
struct GhAsset {
    name: String,
    browser_download_url: String,
    #[serde(default)]
    updated_at: String,
}

/// Select the newest eligible release for `channel` from the GitHub `/releases` JSON payload
/// and report it only if it is newer than `current` (or represents a channel switch).
#[cfg(test)]
pub fn find_update(
    releases_json: &str,
    channel: Channel,
    current: &BuildInfo,
    flavor: Option<AssetFlavor>,
) -> Result<Option<ReleaseInfo>, String> {
    find_update_with_extra(releases_json, None, channel, current, flavor)
}

pub(crate) fn has_dev_release(releases_json: &str) -> bool {
    serde_json::from_str::<Vec<GhRelease>>(releases_json)
        .is_ok_and(|rels| rels.iter().any(|r| !r.draft && r.tag_name.trim().eq_ignore_ascii_case("dev")))
}

/// Same as [`find_update`], optionally merging a separately fetched single-release JSON payload
/// (such as `/releases/tags/dev` so a long-lived rolling `dev` release never falls off the list).
pub fn find_update_with_extra(
    releases_json: &str,
    extra_release_json: Option<&str>,
    channel: Channel,
    current: &BuildInfo,
    flavor: Option<AssetFlavor>,
) -> Result<Option<ReleaseInfo>, String> {
    let mut releases: Vec<GhRelease> =
        serde_json::from_str(releases_json).map_err(|e| format!("Invalid GitHub release data: {e}"))?;
    if let Some(extra) = extra_release_json
        && let Ok(extra_rel) = serde_json::from_str::<GhRelease>(extra)
        && !releases.iter().any(|r| r.tag_name == extra_rel.tag_name)
    {
        releases.push(extra_rel);
    }

    // Track SemVer releases (total order) and rolling `dev` releases separately so selection
    // is transitive and independent of the order returned by the GitHub API.
    let mut best_semver: Option<(SemVer, GhRelease)> = None;
    let mut best_rolling: Option<(usize, GhRelease)> = None;

    for (idx, rel) in releases.into_iter().enumerate() {
        if rel.draft {
            continue;
        }
        if channel == Channel::Stable && rel.prerelease {
            continue;
        }
        if let Some(ver) = SemVer::parse(&rel.tag_name) {
            if best_semver.as_ref().is_none_or(|(best_ver, _)| ver > *best_ver) {
                best_semver = Some((ver, rel));
            }
        } else if channel == Channel::Dev && is_dev_tag(&rel.tag_name) {
            let better = best_rolling.as_ref().is_none_or(|(best_idx, best_rel)| {
                let (cand_ts, best_ts) = (release_timestamp(&rel), release_timestamp(best_rel));
                if !cand_ts.is_empty() && !best_ts.is_empty() && cand_ts != best_ts {
                    cand_ts > best_ts
                } else {
                    idx < *best_idx
                }
            });
            if better {
                best_rolling = Some((idx, rel));
            }
        }
    }

    let chosen = match (best_semver, best_rolling) {
        (Some((_, sem)), None) => sem,
        (None, Some((_, dev))) => dev,
        (Some((_, sem)), Some((_, dev))) => {
            // On Channel::Dev, rolling `dev` is preferred over stable `vX.Y.Z` releases;
            // a tagged SemVer prerelease `vX.Y.Z-*` only beats `dev` when its timestamp is strictly newer.
            let (sem_ts, dev_ts) = (release_timestamp(&sem), release_timestamp(&dev));
            if sem.prerelease && !sem_ts.is_empty() && !dev_ts.is_empty() && sem_ts > dev_ts { sem } else { dev }
        }
        (None, None) => return Ok(None),
    };

    if !is_release_applicable(&chosen, channel, current) {
        return Ok(None);
    }

    let expected = flavor.map(|f| f.expected_name(&chosen.tag_name));
    let asset = expected.as_deref().and_then(|want| chosen.assets.iter().find(|a| a.name == want));
    let checksums = chosen.assets.iter().find(|a| a.name == CHECKSUMS_ASSET);
    let commit = extract_commit(&chosen);

    Ok(Some(ReleaseInfo {
        tag: chosen.tag_name,
        body: chosen.body,
        html_url: chosen.html_url,
        prerelease: chosen.prerelease,
        commit,
        asset_name: asset.map(|a| a.name.clone()),
        asset_url: asset.map(|a| a.browser_download_url.clone()),
        checksums_url: checksums.map(|a| a.browser_download_url.clone()),
    }))
}

fn release_timestamp(rel: &GhRelease) -> &str {
    rel.assets
        .iter()
        .map(|a| a.updated_at.trim())
        .filter(|s| !s.is_empty())
        .max()
        .unwrap_or_else(|| rel.published_at.trim())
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

    // Do not downgrade a rolling dev build to a stable release while staying on the Dev channel.
    if channel == Channel::Dev && is_dev_tag(&current.version) && !rel.prerelease {
        return false;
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

/// Format a SHA-256 digest as a 64-character lowercase hex string.
pub fn format_sha256(actual: &digest::Digest) -> String {
    let mut hex = String::with_capacity(64);
    for b in actual.as_ref() {
        use std::fmt::Write;
        let _ = write!(&mut hex, "{b:02x}");
    }
    hex
}

/// Verify `data` against an expected 64-character hex SHA-256 digest.
#[cfg(test)]
pub fn verify_sha256(data: &[u8], expected_hex: &str) -> bool {
    let expected = expected_hex.trim();
    if expected.len() != 64 || !expected.bytes().all(|b| b.is_ascii_hexdigit()) {
        return false;
    }
    format_sha256(&digest::digest(&digest::SHA256, data)).eq_ignore_ascii_case(expected)
}
