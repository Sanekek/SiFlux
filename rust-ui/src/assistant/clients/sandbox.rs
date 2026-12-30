//! Restricted launching of separately installed command-line agents. Each
//! client is a fixed, root-owned package binary. It runs in a private temporary
//! directory with a cleared environment, its own process group and a Linux
//! Landlock ruleset that allows executing only that binary and its ELF loader
//! and limits files to system paths, the private directory and the client's
//! own data. Without such a confinement no client starts.
#[cfg_attr(target_os = "linux", path = "sandbox/linux.rs")]
#[cfg_attr(target_os = "macos", path = "sandbox/macos.rs")]
#[cfg_attr(windows, path = "sandbox/windows.rs")]
#[cfg_attr(not(any(target_os = "linux", target_os = "macos", windows)), path = "sandbox/unavailable.rs")]
mod system;
pub use system::*;

use std::io::{self, Read};

/// Finds `major.minor.patch` after an optional `v` in the first matching word.
pub fn version_at_least(output: &str, minimum: [u64; 3]) -> bool {
    output.split_whitespace().take(6).any(|word| {
        let core = word.strip_prefix('v').unwrap_or(word).trim_end_matches('.');
        let core = core.split_once(['-', '+']).map_or(core, |(core, _)| core);
        let parts = core.split('.').collect::<Vec<_>>();
        if parts.len() != 3 || !parts.iter().all(|p| !p.is_empty() && p.bytes().all(|c| c.is_ascii_digit())) {
            return false;
        }
        let numbers = parts.iter().map(|p| p.parse().unwrap_or(0)).collect::<Vec<u64>>();
        numbers.as_slice() >= minimum.as_slice()
    })
}

pub struct Finished {
    /// The client exited with status zero.
    pub success: bool,
    /// What `read` returned from standard output.
    pub output: io::Result<Vec<u8>>,
    /// The first 16 KiB of diagnostics. Never show them: they may hold private data.
    pub diagnostics: Vec<u8>,
    pub input: io::Result<()>,
}

/// Reads at most `limit` bytes; one more byte marks an overflow.
pub fn bounded(output: impl Read, limit: u64) -> io::Result<Vec<u8>> {
    let mut buf = Vec::new();
    output.take(limit + 1).read_to_end(&mut buf)?;
    Ok(buf)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_compare_numerically() {
        for (output, ok) in [
            ("2.1.353 (Claude Code)", true),
            ("2.1.400 (Claude Code)", true),
            ("2.1.99 (Claude Code)", false),
            ("opencode v2.6.4", true),
            ("v2.10.0", true),
            ("2.6", false),
            ("2.6.x", false),
            ("2.6.4-beta.1", true),
        ] {
            assert_eq!(
                version_at_least(output, [2, 1, 353]) || version_at_least(output, [2, 6, 4]),
                ok,
                "{output}"
            );
        }
        assert!(!version_at_least("2.6.3", [2, 6, 4]));
        assert!(version_at_least("GitHub Copilot CLI 1.0.129.\nRun 'copilot update'", [1, 0, 129]));
        assert!(!version_at_least("GitHub Copilot CLI 1.0.128.", [1, 0, 129]));
    }
}
