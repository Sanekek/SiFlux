use super::*;

fn build(version: &str, commit: &str, channel: Channel) -> BuildInfo {
    BuildInfo { version: version.into(), commit: commit.into(), channel }
}

#[test]
fn semver_ordering_handles_prereleases_and_stable() {
    let a = SemVer::parse("v0.1.0-dev.1").unwrap();
    let b = SemVer::parse("v0.1.0-dev.2").unwrap();
    let c = SemVer::parse("v0.1.0-dev.10").unwrap();
    let d = SemVer::parse("v0.1.0").unwrap();
    let e = SemVer::parse("0.1.1-dev.1").unwrap();
    let f = SemVer::parse("v0.1.1").unwrap();
    assert!(a < b && b < c && c < d && d < e && e < f);
    assert!(SemVer::parse("dev-abc1234").is_none());
    assert!(SemVer::parse("v0.1").is_none());
}

#[test]
fn install_kind_detects_appimage_portable_and_package_managed() {
    assert_eq!(
        classify_install_kind(
            Path::new("/tmp/mount/usr/bin/siflux"),
            Some(Path::new("/home/u/SiFlux.AppImage")),
            true
        ),
        InstallKind::AppImage(PathBuf::from("/home/u/SiFlux.AppImage"))
    );
    assert_eq!(
        classify_install_kind(Path::new("/home/u/.local/bin/siflux"), None, true),
        InstallKind::SelfManaged(PathBuf::from("/home/u/.local/bin/siflux"))
    );
    assert_eq!(
        classify_install_kind(Path::new("/usr/bin/siflux"), None, true),
        InstallKind::PackageManaged(PathBuf::from("/usr/bin/siflux"))
    );
    assert_eq!(
        classify_install_kind(Path::new("/nix/store/abc-siflux/bin/siflux"), None, true),
        InstallKind::PackageManaged(PathBuf::from("/nix/store/abc-siflux/bin/siflux"))
    );
    assert_eq!(
        classify_install_kind(Path::new("/home/u/.local/bin/siflux"), None, false),
        InstallKind::PackageManaged(PathBuf::from("/home/u/.local/bin/siflux"))
    );
}

#[test]
fn stable_channel_ignores_prereleases_and_drafts() {
    let json = r#"[
        {"tag_name":"v0.2.0","name":"Draft","draft":true,"prerelease":false,"html_url":"https://example/draft","assets":[]},
        {"tag_name":"v0.1.2-dev.1","name":"Dev","draft":false,"prerelease":true,"html_url":"https://example/dev","assets":[]},
        {"tag_name":"v0.1.1","name":"SiFlux v0.1.1","body":"Bug fixes","draft":false,"prerelease":false,"html_url":"https://example/011","assets":[
            {"name":"SiFlux-v0.1.1-x86_64.AppImage","browser_download_url":"https://example/appimage"},
            {"name":"SHA256SUMS.txt","browser_download_url":"https://example/sums"}
        ]}
    ]"#;
    let found = find_update(
        json,
        Channel::Stable,
        &build("v0.1.0", "1111111", Channel::Stable),
        Some(AssetFlavor::LinuxAppImage),
    )
    .unwrap()
    .expect("should find v0.1.1");
    assert_eq!(found.tag, "v0.1.1");
    assert_eq!(found.asset_name.as_deref(), Some("SiFlux-v0.1.1-x86_64.AppImage"));
    assert_eq!(found.checksums_url.as_deref(), Some("https://example/sums"));

    let none = find_update(
        json,
        Channel::Stable,
        &build("v0.1.1", "1111111", Channel::Stable),
        Some(AssetFlavor::LinuxAppImage),
    )
    .unwrap();
    assert!(none.is_none());
}

#[test]
fn dev_channel_picks_newer_prerelease_or_rolling_dev_commit() {
    let json = r#"[
        {"tag_name":"v0.1.2-dev.3","name":"Dev 3","draft":false,"prerelease":true,"html_url":"https://example/dev3","assets":[]},
        {"tag_name":"v0.1.1","name":"Stable","draft":false,"prerelease":false,"html_url":"https://example/011","assets":[]}
    ]"#;
    let found = find_update(json, Channel::Dev, &build("v0.1.1", "1111111", Channel::Stable), None)
        .unwrap()
        .expect("dev channel should offer v0.1.2-dev.3");
    assert_eq!(found.tag, "v0.1.2-dev.3");

    let rolling = r#"[
        {"tag_name":"dev","name":"Dev","body":"Source code (commit `abcdef1234567`).","draft":false,"prerelease":true,"html_url":"https://example/dev","assets":[]}
    ]"#;
    let same = find_update(rolling, Channel::Dev, &build("dev-abcdef1", "abcdef1", Channel::Dev), None).unwrap();
    assert!(same.is_none());
    let newer = find_update(rolling, Channel::Dev, &build("dev-0000000", "0000000", Channel::Dev), None).unwrap();
    assert_eq!(newer.unwrap().commit.as_deref(), Some("abcdef1"));
}

#[test]
fn switching_from_dev_back_to_stable_offers_latest_stable() {
    let json = r#"[
        {"tag_name":"v0.1.0","name":"SiFlux v0.1.0","draft":false,"prerelease":false,"html_url":"https://example/010","assets":[]}
    ]"#;
    let found = find_update(json, Channel::Stable, &build("v0.1.1-dev.2", "aaaaaaa", Channel::Dev), None)
        .unwrap()
        .expect("switching back to stable should offer v0.1.0");
    assert_eq!(found.tag, "v0.1.0");
}

#[test]
fn rolling_dev_release_matches_platform_assets() {
    let json = r#"[
        {"tag_name":"dev","name":"SiFlux Dev (1234567)","body":"Source code (commit `1234567890abcdef`).","draft":false,"prerelease":true,"html_url":"https://example/dev","assets":[
            {"name":"SiFlux-dev-x86_64.AppImage","browser_download_url":"https://example/dev.AppImage"},
            {"name":"siflux-dev-windows-x86_64.zip","browser_download_url":"https://example/dev.zip"},
            {"name":"SHA256SUMS.txt","browser_download_url":"https://example/SHA256SUMS.txt"}
        ]}
    ]"#;
    let found = find_update(
        json,
        Channel::Dev,
        &build("dev-0000000", "0000000", Channel::Dev),
        Some(AssetFlavor::LinuxAppImage),
    )
    .unwrap()
    .expect("should match rolling dev release");
    assert_eq!(found.tag, "dev");
    assert_eq!(found.commit.as_deref(), Some("1234567"));
    assert_eq!(found.asset_name.as_deref(), Some("SiFlux-dev-x86_64.AppImage"));
    assert_eq!(found.checksums_url.as_deref(), Some("https://example/SHA256SUMS.txt"));
}

#[test]
fn dev_channel_prefers_rolling_dev_over_stable_semver_and_never_downgrades() {
    let json = r#"[
        {"tag_name":"v0.1.0","draft":false,"prerelease":false,"published_at":"2026-05-01T12:00:00Z","html_url":"https://example/010","assets":[]},
        {"tag_name":"dev","body":"Source code (commit `abcdef1234567`).","draft":false,"prerelease":true,"published_at":"2026-04-01T00:00:00Z","html_url":"https://example/dev","assets":[
            {"name":"SiFlux-dev-x86_64.AppImage","browser_download_url":"https://example/dev.AppImage","updated_at":"2026-05-02T08:00:00Z"}
        ]}
    ]"#;

    // (a) A user on v0.1.0 switching to Dev gets offered the rolling dev build.
    let offered = find_update(
        json,
        Channel::Dev,
        &build("v0.1.0", "1111111", Channel::Stable),
        Some(AssetFlavor::LinuxAppImage),
    )
    .unwrap()
    .expect("switching from v0.1.0 to Dev should offer rolling dev");
    assert_eq!(offered.tag, "dev");
    assert_eq!(offered.commit.as_deref(), Some("abcdef1"));
    assert_eq!(offered.display_version(), "dev (abcdef1)");
    assert_eq!(offered.skip_key(), "dev-abcdef1");

    // (b) A user already on dev-abcdef1 is up to date (never downgraded to v0.1.0).
    let same = find_update(json, Channel::Dev, &build("dev-abcdef1", "abcdef1", Channel::Dev), None).unwrap();
    assert!(same.is_none());

    // (c) Rolling dev fetched separately via /releases/tags/dev is merged when absent from /releases.
    let stable_only =
        r#"[{"tag_name":"v0.1.0","draft":false,"prerelease":false,"html_url":"https://example/010","assets":[]}]"#;
    let extra_dev = r#"{"tag_name":"dev","body":"Source code (commit `abcdef1234567`).","draft":false,"prerelease":true,"html_url":"https://example/dev","assets":[]}"#;
    let merged = find_update_with_extra(
        stable_only,
        Some(extra_dev),
        Channel::Dev,
        &build("v0.1.0", "1111111", Channel::Stable),
        None,
    )
    .unwrap()
    .expect("extra rolling dev release should be offered");
    assert_eq!(merged.tag, "dev");
    assert_eq!(merged.commit.as_deref(), Some("abcdef1"));
}

#[test]
fn skipping_rolling_dev_commit_only_silences_that_commit() {
    let dev_release = |sha: &str| ReleaseInfo {
        tag: "dev".into(),
        body: String::new(),
        html_url: "https://example/dev".into(),
        prerelease: true,
        commit: Some(sha.into()),
        asset_name: None,
        asset_url: None,
        checksums_url: None,
    };

    let mut manager = Manager::new();
    let first = dev_release("1111111");
    assert_eq!(first.skip_key(), "dev-1111111");
    assert_eq!(first.display_version(), "dev (1111111)");

    manager.skipped_tag = Some(first.skip_key());
    manager.state = State::Available(first);
    assert!(manager.banner_label().is_none());

    let second = dev_release("2222222");
    manager.state = State::Available(second);
    assert_eq!(manager.banner_label().as_deref(), Some("Dev update: dev (2222222)"));
}

#[test]
fn sha256sums_parsing_and_verification() {
    let data = b"hello siflux";
    // echo -n "hello siflux" | sha256sum
    let digest = ring::digest::digest(&ring::digest::SHA256, data);
    let mut expected = String::new();
    for b in digest.as_ref() {
        use std::fmt::Write;
        let _ = write!(&mut expected, "{b:02x}");
    }
    let sums = format!(
        "# checksums\n0000000000000000000000000000000000000000000000000000000000000000  other.zip\n{expected}  SiFlux-v0.1.0-x86_64.AppImage\n"
    );
    let parsed = parse_sha256sums(&sums, "SiFlux-v0.1.0-x86_64.AppImage").unwrap();
    assert_eq!(parsed, expected);
    assert!(verify_sha256(data, &parsed));
    assert!(!verify_sha256(b"tampered", &parsed));
    assert!(parse_sha256sums(&sums, "missing.zip").is_none());
}
