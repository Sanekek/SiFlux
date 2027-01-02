//! Background update checker and atomic installer using `crate::http` and `crate::setup::unpack`.

use super::{
    AssetFlavor, BuildInfo, CHECKSUMS_ASSET, Channel, InstallKind, REPO, ReleaseInfo, find_update_with_extra,
    format_sha256, has_dev_release, macos_app_bundle, parse_sha256sums,
};
use crate::http::{self, Address, Budget};
use eframe::egui::Context;
use embedded_lab::platform;
use ring::digest;
use std::{
    fs::{self, File},
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc::{self, Receiver, Sender},
    },
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

static STAGE_SEQ: AtomicU64 = AtomicU64::new(0);

const MAX_REDIRECTS: usize = 5;
const MAX_JSON_BYTES: u64 = 2 * 1024 * 1024;
const MAX_SUMS_BYTES: u64 = 256 * 1024;
const MAX_ASSET_BYTES: u64 = 256 * 1024 * 1024;
const STARTUP_DELAY: Duration = Duration::from_secs(2);

const API_BUDGET: Budget =
    Budget { connect: Duration::from_secs(8), idle: Duration::from_secs(15), total: Duration::from_secs(25) };
const DOWNLOAD_BUDGET: Budget =
    Budget { connect: Duration::from_secs(10), idle: Duration::from_secs(30), total: Duration::from_secs(300) };

#[derive(Clone, Debug, PartialEq)]
pub enum State {
    Idle,
    Checking { manual: bool },
    UpToDate,
    Available(ReleaseInfo),
    Installing { release: ReleaseInfo, stage: String, downloaded: u64, total: Option<u64> },
    ReadyToRestart(ReleaseInfo),
    Error(String),
}

enum Event {
    Checked { manual: bool, result: Result<Option<ReleaseInfo>, String> },
    Progress { stage: String, downloaded: u64, total: Option<u64> },
    Installed(Result<ReleaseInfo, String>),
}

pub struct Manager {
    pub auto_check: bool,
    pub channel: Channel,
    pub skipped_tag: Option<String>,
    pub state: State,
    pub build: BuildInfo,
    pub install_kind: Option<InstallKind>,
    install_kind_checked: bool,
    startup_due: Option<Instant>,
    rx: Option<Receiver<Event>>,
    stop: Arc<AtomicBool>,
}

impl Default for Manager {
    fn default() -> Self {
        Self::new()
    }
}

impl Manager {
    pub fn new() -> Self {
        let build = BuildInfo::current();
        // Never hit the network automatically during `cargo test`.
        let startup_due = (!cfg!(test)).then(|| Instant::now() + STARTUP_DELAY);
        Self {
            auto_check: true,
            channel: build.channel,
            skipped_tag: None,
            state: State::Idle,
            build,
            install_kind: None,
            install_kind_checked: false,
            startup_due,
            rx: None,
            stop: Arc::new(AtomicBool::new(false)),
        }
    }

    pub fn ensure_install_kind(&mut self) -> Option<&InstallKind> {
        if !self.install_kind_checked {
            self.install_kind = InstallKind::detect();
            self.install_kind_checked = true;
        }
        self.install_kind.as_ref()
    }

    pub fn can_self_update(&self) -> bool {
        self.install_kind.as_ref().is_some_and(InstallKind::can_self_update)
    }

    pub fn busy(&self) -> bool {
        matches!(self.state, State::Checking { .. } | State::Installing { .. })
    }

    pub fn ready_to_restart(&self) -> bool {
        matches!(self.state, State::ReadyToRestart(_))
    }

    /// Short clickable label for the bottom status bar, or `None` when nothing should be shown.
    pub fn banner_label(&self) -> Option<String> {
        match &self.state {
            State::Available(rel) if self.skipped_tag.as_deref() != Some(rel.skip_key().as_str()) => {
                let ver = rel.display_version();
                if rel.prerelease || super::is_dev_tag(&rel.tag) {
                    Some(format!("Dev update: {ver}"))
                } else {
                    Some(format!("Update available: {ver}"))
                }
            }
            State::ReadyToRestart(rel) => Some(format!("Restart to update ({})", rel.display_version())),
            _ => None,
        }
    }

    /// Cancel any in-flight check or download.
    pub fn cancel(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        self.rx = None;
        if self.busy() {
            self.state = State::Idle;
        }
    }

    /// Reset cached check result (for example, after switching release channel).
    pub fn reset_for_channel_change(&mut self, ctx: &Context, auto_recheck: bool) {
        if self.ready_to_restart() {
            return;
        }
        self.cancel();
        self.state = State::Idle;
        if auto_recheck && self.auto_check && !cfg!(test) {
            self.start_check(ctx, false);
        }
    }

    /// Trigger a background check against GitHub Releases.
    pub fn start_check(&mut self, ctx: &Context, manual: bool) {
        if self.busy() || self.ready_to_restart() {
            return;
        }
        self.startup_due = None;
        self.stop = Arc::new(AtomicBool::new(false));
        let stop = self.stop.clone();
        let (tx, rx) = mpsc::channel();
        self.rx = Some(rx);
        self.state = State::Checking { manual };

        let channel = self.channel;
        let current = self.build.clone();
        let flavor = self.ensure_install_kind().and_then(AssetFlavor::for_current_host);
        let ctx = ctx.clone();

        thread::spawn(move || {
            let result = fetch_releases_json(&stop).and_then(|json| {
                let extra = if channel == Channel::Dev && !has_dev_release(&json) {
                    fetch_dev_release_json(&stop)
                } else {
                    None
                };
                find_update_with_extra(&json, extra.as_deref(), channel, &current, flavor)
            });
            let _ = tx.send(Event::Checked { manual, result });
            ctx.request_repaint();
        });
    }

    /// Download, verify SHA-256, and atomically swap the binary in place.
    pub fn start_install(&mut self, ctx: &Context, release: ReleaseInfo) {
        if self.busy() || self.ready_to_restart() {
            return;
        }
        let Some(kind) = self.ensure_install_kind().cloned() else {
            self.state = State::Error("Cannot locate the running SiFlux executable.".into());
            return;
        };
        if !kind.can_self_update() {
            self.state = State::Error(
                "This copy of SiFlux is managed by a package manager. Use the release page or your package manager."
                    .into(),
            );
            return;
        }
        self.stop = Arc::new(AtomicBool::new(false));
        let stop = self.stop.clone();
        let (tx, rx) = mpsc::channel();
        self.rx = Some(rx);
        self.state = State::Installing {
            release: release.clone(),
            stage: "Downloading checksums…".into(),
            downloaded: 0,
            total: None,
        };
        let ctx = ctx.clone();

        thread::spawn(move || {
            let result = perform_install(&release, &kind, &stop, &tx, &ctx).map(|()| release);
            let _ = tx.send(Event::Installed(result));
            ctx.request_repaint();
        });
    }

    /// Poll background worker events and schedule the one-shot startup auto-check.
    pub fn poll(&mut self, ctx: &Context) {
        if let Some(due) = self.startup_due {
            if !self.auto_check {
                self.startup_due = None;
            } else {
                let now = Instant::now();
                if now >= due {
                    self.start_check(ctx, false);
                } else {
                    ctx.request_repaint_after(due - now);
                }
            }
        }

        let Some(rx) = self.rx.as_ref() else {
            return;
        };
        let mut finished = false;
        while let Ok(event) = rx.try_recv() {
            match event {
                Event::Checked { manual, result } => {
                    finished = true;
                    match result {
                        Ok(Some(release)) => self.state = State::Available(release),
                        Ok(None) => self.state = State::UpToDate,
                        Err(e) => {
                            // Background auto-checks fail silently so offline users aren't disturbed.
                            self.state = if manual { State::Error(e) } else { State::Idle };
                        }
                    }
                }
                Event::Progress { stage, downloaded, total } => {
                    if let State::Installing { stage: s, downloaded: d, total: t, .. } = &mut self.state {
                        *s = stage;
                        *d = downloaded;
                        *t = total;
                    }
                }
                Event::Installed(result) => {
                    finished = true;
                    match result {
                        Ok(release) => self.state = State::ReadyToRestart(release),
                        Err(e) => self.state = State::Error(e),
                    }
                }
            }
        }
        if finished {
            self.rx = None;
        }
    }
}

/// Remove any stale `.old.exe` left behind by a previous Windows self-update.
pub fn cleanup_old_binary() {
    #[cfg(windows)]
    if let Ok(exe) = std::env::current_exe() {
        let old = old_exe_path(&exe);
        let _ = fs::remove_file(old);
    }
}

#[cfg(windows)]
fn old_exe_path(exe: &Path) -> PathBuf {
    let mut name = exe.file_name().unwrap_or_default().to_os_string();
    name.push(".old");
    exe.with_file_name(name)
}

const GITHUB_API_HEADERS: [(&str, &str); 2] =
    [("Accept", "application/vnd.github+json"), ("X-GitHub-Api-Version", "2022-11-28")];

fn fetch_releases_json(stop: &AtomicBool) -> Result<String, String> {
    let url = format!("https://api.github.com/repos/{REPO}/releases?per_page=15");
    let bytes = get_bytes(&url, &GITHUB_API_HEADERS, MAX_JSON_BYTES, API_BUDGET, stop)?;
    String::from_utf8(bytes).map_err(|_| "GitHub API returned invalid UTF-8.".into())
}

/// Fetch the rolling `dev` release directly so it cannot fall off `/releases?per_page=15`.
/// Returns `None` if no `dev` tag exists yet (HTTP 404) or the lookup fails.
fn fetch_dev_release_json(stop: &AtomicBool) -> Option<String> {
    let url = format!("https://api.github.com/repos/{REPO}/releases/tags/dev");
    let bytes = get_bytes(&url, &GITHUB_API_HEADERS, MAX_JSON_BYTES, API_BUDGET, stop).ok()?;
    String::from_utf8(bytes).ok()
}

fn get_bytes(
    url: &str,
    headers: &[(&str, &str)],
    limit: u64,
    budget: Budget,
    stop: &AtomicBool,
) -> Result<Vec<u8>, String> {
    let mut addr = Address::parse(url).ok_or_else(|| format!("Invalid HTTPS URL: {url}"))?;
    for _ in 0..=MAX_REDIRECTS {
        let mut resp = http::send(addr.host(), "GET", &addr.path, headers, None, stop, budget)
            .map_err(|e| format!("Network request failed: {e}"))?;
        if matches!(resp.status, 301 | 302 | 303 | 307 | 308) {
            let Some(loc) = resp.location else {
                return Err(format!("HTTP {} without redirect location.", resp.status));
            };
            addr = Address::follow(addr.host(), &loc).ok_or("Unsafe redirect URL.")?;
            continue;
        }
        if resp.status != 200 {
            return Err(format!("Server returned HTTP {}.", resp.status));
        }
        return http::read_all(resp.body.as_mut(), limit).map_err(|e| format!("Download failed: {e}"));
    }
    Err("Too many redirects.".into())
}

fn download_to_file(
    url: &str,
    dest: &Path,
    limit: u64,
    stop: &AtomicBool,
    tx: &Sender<Event>,
    ctx: &Context,
) -> Result<(u64, String), String> {
    let mut addr = Address::parse(url).ok_or_else(|| format!("Invalid HTTPS URL: {url}"))?;
    for _ in 0..=MAX_REDIRECTS {
        let mut resp = http::send(addr.host(), "GET", &addr.path, &[], None, stop, DOWNLOAD_BUDGET)
            .map_err(|e| format!("Download request failed: {e}"))?;
        if matches!(resp.status, 301 | 302 | 303 | 307 | 308) {
            let Some(loc) = resp.location else {
                return Err(format!("HTTP {} without redirect location.", resp.status));
            };
            addr = Address::follow(addr.host(), &loc).ok_or("Unsafe redirect URL.")?;
            continue;
        }
        if resp.status != 200 {
            return Err(format!("Download failed with HTTP {}.", resp.status));
        }
        let total = resp.content_length;
        if let Some(len) = total
            && len > limit
        {
            return Err("Release file exceeds maximum allowed size.".into());
        }
        let mut file = platform::create_file(dest).map_err(|e| format!("Cannot create staging file: {e}"))?;
        let mut hasher = digest::Context::new(&digest::SHA256);
        let mut buf = [0u8; 32 * 1024];
        let mut downloaded: u64 = 0;
        let mut last_ping = Instant::now();
        loop {
            let n = resp.body.read(&mut buf).map_err(|e| format!("Download interrupted: {e}"))?;
            if n == 0 {
                break;
            }
            downloaded += n as u64;
            if downloaded > limit {
                return Err("Release file exceeds maximum allowed size.".into());
            }
            file.write_all(&buf[..n]).map_err(|e| format!("Write failed: {e}"))?;
            hasher.update(&buf[..n]);
            if last_ping.elapsed() >= Duration::from_millis(80) {
                last_ping = Instant::now();
                let mb = downloaded as f64 / (1024. * 1024.);
                let stage = match total {
                    Some(t) => format!("Downloading… {mb:.1} / {:.1} MB", t as f64 / (1024. * 1024.)),
                    None => format!("Downloading… {mb:.1} MB"),
                };
                let _ = tx.send(Event::Progress { stage, downloaded, total });
                ctx.request_repaint();
            }
        }
        file.flush().map_err(|e| format!("Flush failed: {e}"))?;
        let sha256 = format_sha256(&hasher.finish());
        return Ok((downloaded, sha256));
    }
    Err("Too many redirects while downloading.".into())
}

fn perform_install(
    release: &ReleaseInfo,
    kind: &InstallKind,
    stop: &AtomicBool,
    tx: &Sender<Event>,
    ctx: &Context,
) -> Result<(), String> {
    let asset_name = release.asset_name.as_deref().ok_or("No matching release file for this platform.")?;
    let asset_url = release.asset_url.as_deref().ok_or("Release asset URL is missing.")?;
    let sums_url = release
        .checksums_url
        .as_deref()
        .ok_or_else(|| format!("Release is missing {CHECKSUMS_ASSET}; refusing unverified install."))?;

    let target_bundle = if cfg!(target_os = "macos")
        && let InstallKind::SelfManaged(exe) = kind
    {
        macos_app_bundle(exe)
    } else {
        None
    };
    let parent = match (&target_bundle, kind) {
        (Some(bundle), _) => bundle.parent().ok_or("Cannot determine install directory.")?,
        (None, InstallKind::AppImage(p) | InstallKind::SelfManaged(p)) => {
            p.parent().ok_or("Cannot determine install directory.")?
        }
        (None, InstallKind::PackageManaged(_)) => {
            return Err("Cannot self-update a package-managed install.".into());
        }
    };

    let _ = tx.send(Event::Progress { stage: "Downloading checksums…".into(), downloaded: 0, total: None });
    ctx.request_repaint();
    let sums_bytes = get_bytes(sums_url, &[], MAX_SUMS_BYTES, API_BUDGET, stop)?;
    let sums_text = String::from_utf8(sums_bytes).map_err(|_| "SHA256SUMS.txt is not valid UTF-8.".to_owned())?;
    let expected_sha = parse_sha256sums(&sums_text, asset_name)
        .ok_or_else(|| format!("Checksum for {asset_name} not found in {CHECKSUMS_ASSET}."))?;

    let stage = StageGuard::new(parent)?;
    let archive_path = stage.path().join("download.bin");
    let _ = tx.send(Event::Progress { stage: "Downloading update…".into(), downloaded: 0, total: None });
    ctx.request_repaint();
    let (downloaded, actual_sha) = download_to_file(asset_url, &archive_path, MAX_ASSET_BYTES, stop, tx, ctx)?;

    let _ = tx.send(Event::Progress { stage: "Verifying SHA-256…".into(), downloaded, total: Some(downloaded) });
    ctx.request_repaint();
    if !actual_sha.eq_ignore_ascii_case(&expected_sha) {
        return Err("SHA-256 verification failed. The download may be corrupted.".into());
    }

    let _ = tx.send(Event::Progress { stage: "Installing update…".into(), downloaded, total: Some(downloaded) });
    ctx.request_repaint();

    match kind {
        InstallKind::AppImage(appimage_path) => {
            set_executable(&archive_path)?;
            if stop.load(Ordering::Relaxed) {
                return Err("Update canceled.".into());
            }
            replace_file(&archive_path, appimage_path)
        }
        InstallKind::SelfManaged(exe_path) => {
            let unpacked = stage.path().join("unpacked");
            platform::create_dir(&unpacked).map_err(|e| e.to_string())?;
            let file = File::open(&archive_path).map_err(|e| e.to_string())?;
            crate::setup::unpack::unpack(asset_name, &file, &unpacked, true, stop).map_err(|e| e.to_string())?;
            let new_app = unpacked.join("SiFlux.app");
            if let Some(bundle_target) = target_bundle
                && new_app.is_dir()
            {
                let new_bin = new_app.join("Contents/MacOS/siflux");
                if !new_bin.is_file() {
                    return Err("Updated executable was not found inside the release archive.".into());
                }
                set_executable(&new_bin)?;
                if stop.load(Ordering::Relaxed) {
                    return Err("Update canceled.".into());
                }
                let backup = stage.path().join("previous.app");
                replace_bundle(&new_app, &bundle_target, &backup)
            } else {
                let new_bin = locate_binary(&unpacked)?;
                set_executable(&new_bin)?;
                if stop.load(Ordering::Relaxed) {
                    return Err("Update canceled.".into());
                }
                replace_file(&new_bin, exe_path)
            }
        }
        InstallKind::PackageManaged(_) => unreachable!(),
    }
}

pub(super) struct StageGuard(PathBuf);

impl StageGuard {
    pub(super) fn new(parent: &Path) -> Result<Self, String> {
        let pid = std::process::id();
        for _ in 0..32 {
            let seq = STAGE_SEQ.fetch_add(1, Ordering::Relaxed);
            let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos() as u64);
            let candidate = parent.join(format!(".siflux-update-{pid}-{seq}-{nanos:x}"));
            match platform::create_dir(&candidate) {
                Ok(()) => return Ok(Self(candidate)),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(format!("Cannot create staging folder: {e}")),
            }
        }
        Err("Cannot create a unique staging folder.".into())
    }

    pub(super) fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for StageGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

pub(super) fn replace_bundle(new_app: &Path, target_app: &Path, backup_app: &Path) -> Result<(), String> {
    fs::rename(target_app, backup_app).map_err(|e| format!("Cannot move current app bundle aside: {e}"))?;
    if let Err(e) = fs::rename(new_app, target_app) {
        let _ = fs::rename(backup_app, target_app);
        return Err(format!("Cannot place updated app bundle: {e}"));
    }
    Ok(())
}

fn locate_binary(unpacked_dir: &Path) -> Result<PathBuf, String> {
    let candidates = if cfg!(windows) {
        vec![unpacked_dir.join("siflux.exe")]
    } else if cfg!(target_os = "macos") {
        vec![unpacked_dir.join("SiFlux.app/Contents/MacOS/siflux"), unpacked_dir.join("siflux")]
    } else {
        vec![unpacked_dir.join("siflux")]
    };
    candidates
        .into_iter()
        .find(|p| p.is_file())
        .ok_or_else(|| "Updated executable was not found inside the release archive.".into())
}

fn set_executable(path: &Path) -> Result<(), String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        platform::open_file(path)
            .and_then(|f| f.set_permissions(fs::Permissions::from_mode(0o755)))
            .map_err(|e| format!("Cannot mark update executable: {e}"))?;
    }
    #[cfg(not(unix))]
    {
        let _ = path;
    }
    Ok(())
}

fn replace_file(new_file: &Path, target: &Path) -> Result<(), String> {
    #[cfg(windows)]
    {
        let backup = old_exe_path(target);
        let _ = fs::remove_file(&backup);
        fs::rename(target, &backup).map_err(|e| format!("Cannot move current executable aside: {e}"))?;
        if let Err(e) = fs::rename(new_file, target) {
            let _ = fs::rename(&backup, target);
            return Err(format!("Cannot place updated executable: {e}"));
        }
        Ok(())
    }
    #[cfg(not(windows))]
    {
        fs::rename(new_file, target).map_err(|e| {
            if e.kind() == std::io::ErrorKind::CrossesDevices {
                format!("Cannot swap executable across filesystems: {e}")
            } else {
                format!("Cannot replace executable: {e}")
            }
        })
    }
}
