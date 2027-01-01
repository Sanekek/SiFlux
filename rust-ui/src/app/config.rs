//! Global configuration stored in the user's OS config directory, separate from any sketchbook.
use crate::Result;
use serde::{Deserialize, Serialize};
use std::{
    env, fs,
    path::{Path, PathBuf},
};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Config {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sketchbook: Option<PathBuf>,
}

/// Platform-standard config file location:
/// - Linux: `$XDG_CONFIG_HOME/siflux/config.json` or `~/.config/siflux/config.json`
/// - macOS: `~/Library/Application Support/SiFlux/config.json`
/// - Windows: `%APPDATA%\SiFlux\config.json` (fallback `%LOCALAPPDATA%\SiFlux\config.json`)
pub fn path() -> Option<PathBuf> {
    #[cfg(target_os = "macos")]
    {
        env::home_dir().map(|h| h.join("Library").join("Application Support").join("SiFlux").join("config.json"))
    }
    #[cfg(windows)]
    {
        env::var_os("APPDATA")
            .or_else(|| env::var_os("LOCALAPPDATA"))
            .filter(|v| !v.is_empty())
            .map(|base| PathBuf::from(base).join("SiFlux").join("config.json"))
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let base = env::var_os("XDG_CONFIG_HOME")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .or_else(|| env::home_dir().map(|h| h.join(".config")))?;
        Some(base.join("siflux").join("config.json"))
    }
}

/// Directory for per-sketch lock files, outside any sketchbook or external sketch folder.
pub fn locks_dir() -> Option<PathBuf> {
    path().and_then(|p| p.parent().map(|dir| dir.join("locks")))
}

/// Platform-standard keyboard shortcuts file location, alongside `config.json`.
/// Returns `None` in unit tests so tests stay isolated in their temporary fixture directories.
pub fn shortcuts_path() -> Option<PathBuf> {
    if cfg!(test) {
        return None;
    }
    path().and_then(|p| p.parent().map(|dir| dir.join(crate::shortcuts::FILE)))
}

pub fn load_shortcuts_from(path: &Path) -> Result<Option<String>> {
    use std::io::Read;
    match fs::File::open(path) {
        Ok(file) => {
            let mut text = String::new();
            file.take((64 << 10) + 1).read_to_string(&mut text)?;
            if text.len() > (64 << 10) {
                return Err("File too large".into());
            }
            Ok(Some(text))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}

pub fn save_shortcuts_to(path: &Path, text: &str) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension("txt.tmp");
    fs::write(&tmp, text.as_bytes())?;
    fs::rename(&tmp, path)?;
    Ok(())
}

pub fn load() -> Config {
    path().and_then(|p| load_from(&p).ok()).unwrap_or_default()
}

pub fn load_from(config_path: &Path) -> Result<Config> {
    match fs::read_to_string(config_path) {
        Ok(text) => Ok(serde_json::from_str(&text)?),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Config::default()),
        Err(e) => Err(e.into()),
    }
}

pub fn save_sketchbook(dir: &Path) -> Result<()> {
    let config_path = path().ok_or("Cannot determine config directory")?;
    save_sketchbook_to(&config_path, dir)
}

pub fn save_sketchbook_to(config_path: &Path, dir: &Path) -> Result<()> {
    let mut cfg = load_from(config_path).unwrap_or_default();
    cfg.sketchbook = Some(dir.to_path_buf());
    if let Some(parent) = config_path.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut bytes = serde_json::to_vec_pretty(&cfg)?;
    bytes.push(b'\n');
    let tmp = config_path.with_extension("json.tmp");
    fs::write(&tmp, &bytes)?;
    fs::rename(&tmp, config_path)?;
    Ok(())
}
