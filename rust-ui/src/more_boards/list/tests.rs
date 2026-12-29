use super::*;
use serde_json::json;

/// A platform as it is in a list.
pub fn platform(architecture: &str, version: &str) -> Value {
    json!({"name":"µ  Boards","architecture":architecture,"version":version,"category":"Contributed",
        "url":"https://example.com/a.zip","archiveFileName":"a.zip","checksum":format!("SHA-256:{}", "0A".repeat(32)),
        "size":"12","boards":[{"name":"One"},{"name":"Two\nLines"}],
        "toolsDependencies":[{"packager":"arduino","name":"gcc","version":"7.3.0-a+1"}]})
}

pub fn list(packages: Value) -> Result<List> {
    List::read(json!({ "packages": packages }).to_string().as_bytes())
}

fn with(mut value: Value, key: &str, new: Value) -> Value {
    value[key] = new;
    value
}

#[test]
fn a_list_offers_its_platforms_with_the_newest_version_first() {
    let old = with(platform("avr", "9.0.0"), "name", json!("[DEPRECATED - use another] Old Boards"));
    let packages = json!([
        {"name":"maker","maintainer":"The µ\tMaker","platforms":[platform("avr", "1.9.0"), platform("avr", "1.10.0-rc.1"),
            platform("avr", "1.10.0"), platform("avr", "1.10.0"), platform("sam", "1")],"tools":[]},
        {"name":"tools only","tools":null},
        {"name":"other","platforms":null,"tools":null,"email":""},
        {"name":"maker","platforms":[platform("avr", "2.0.0+1.24"), old]},
    ]);
    let mut bytes = b"\xef\xbb\xbf".to_vec();
    bytes.extend(json!({"packages":packages,"extra":1}).to_string().replace(',', ",\r\n").bytes());
    let list = List::read(&bytes).unwrap();
    assert_eq!(list.offers.len(), 2);
    let offer = list.offer("maker", "avr").unwrap();
    let versions: Vec<_> = offer.releases.iter().map(|r| r.version.as_str()).collect();
    assert_eq!(versions, ["9.0.0", "2.0.0+1.24", "1.10.0", "1.10.0-rc.1", "1.9.0"]);
    assert_eq!(
        (offer.maker.as_str(), offer.newest().name.as_str(), offer.newest().old),
        ("The µ Maker", "Old Boards", true)
    );
    let release = &offer.releases[2];
    assert_eq!(
        (release.name.as_str(), release.old, release.boards.as_slice()),
        ("µ Boards", false, &["One".into(), "Two Lines".into()][..])
    );
    assert_eq!((release.file.size, release.file.name.as_str()), (12, "a.zip"));
    assert!(release.file.checksum == Checksum::Sha256("0a".repeat(32)));
    assert_eq!(release.tools[0].version, "7.3.0-a+1");
    assert!(list.offer("maker", "samd").is_none());
}

#[test]
fn entries_that_cannot_be_used_do_not_hide_the_others() {
    let good = platform("avr", "1.0.0");
    let newer = |key: &str, new: Value| with(platform("avr", "3.0.0"), key, new);
    let bad = [
        newer("architecture", json!("../avr")),
        newer("version", json!("2/..")),
        newer("url", json!("ftp://example.com/a.zip")),
        newer("checksum", json!("CRC:1234")),
        newer("size", json!("big")),
        newer("archiveFileName", json!("\n")),
        newer("toolsDependencies", json!([{"packager":"..","name":"gcc","version":"1"}])),
        newer("toolsDependencies", json!([1])),
        json!("text"),
    ];
    for bad in bad {
        let list = list(json!([{"name":"maker","platforms":[bad, good.clone()]}])).unwrap();
        assert_eq!((list.offers.len(), list.offers[0].releases.len()), (1, 1));
        assert_eq!(list.offers[0].newest().version, "1.0.0");
    }
    let unusual = with(good.clone(), "version", json!("2/.."));
    assert!(list(json!([{"name":"maker","platforms":[unusual]}])).is_err());
    assert!(list(json!([{"name":"a b","platforms":[good.clone()]}, 7, {"name":"x"}])).is_err());
    for text in ["", "<html>", "{}", r#"{"libraries":[]}"#, r#"{"packages":{}}"#, "[]"] {
        assert!(List::read(text.as_bytes()).unwrap_err().to_string().contains("not a list of boards"), "{text}");
    }
    let http = with(with(good, "url", json!("HTTP://example.com/b c.zip")), "size", json!(12));
    let list = list(json!([{"name":"maker","platforms":[http]}])).unwrap();
    assert_eq!(list.offers[0].newest().file.address, Address::parse("https://example.com/b%20c.zip").unwrap());
}

#[test]
fn tools_come_for_this_computer() {
    let best = |system: &str, chip: &str, hosts: &[&'static str]| {
        let fits = hosts.iter().filter_map(|host| Some((suits(host, system, chip)?, *host)));
        fits.min().map(|(_, host)| host)
    };
    let all = [
        "all",
        "i686-mingw32",
        "i386-apple-darwin11",
        "x86_64-pc-linux-gnu",
        "i686-pc-linux-gnu",
        "x86_64-apple-darwin14",
        "arm-linux-gnueabihf",
        "aarch64-linux-gnu",
        "arm64-mingw32",
    ];
    assert_eq!(best("linux", "x86_64", &all), Some("x86_64-pc-linux-gnu"));
    assert_eq!(best("windows", "x86_64", &all), Some("i686-mingw32"));
    assert_eq!(best("macos", "aarch64", &all), Some("x86_64-apple-darwin14"));
    assert_eq!(best("windows", "x86_64", &["i686-mingw32", "x86_64-mingw32"]), Some("x86_64-mingw32"));
    assert_eq!(
        best("macos", "aarch64", &["x86_64-apple-darwin", "arm64-apple-darwin"]),
        Some("arm64-apple-darwin")
    );
    assert_eq!(best("linux", "x86_64", &["i686-pc-linux-gnu", "x86_64-mingw32"]), None);
    assert_eq!(best("linux", "x86_64", &["all"]), Some("all"));
}

/// Set `SIFLUX_BOARD_LISTS` to a folder with lists from the web.
#[test]
#[ignore = "host: lists of boards in SIFLUX_BOARD_LISTS"]
fn real_lists() {
    let folder = std::env::var_os("SIFLUX_BOARD_LISTS").expect("set SIFLUX_BOARD_LISTS");
    for path in std::fs::read_dir(folder).unwrap().map(|item| item.unwrap().path()) {
        if path.extension().is_none_or(|e| e != "json") {
            continue;
        }
        let bytes = std::fs::read(&path).unwrap();
        let raw: Value = serde_json::from_slice(&bytes).unwrap();
        let list = List::read(&bytes).unwrap();
        let count = |of: &str| -> usize {
            raw["packages"].as_array().unwrap().iter().filter_map(|p| Some(p[of].as_array()?.len())).sum()
        };
        let releases: usize = list.offers.iter().map(|offer| offer.releases.len()).sum();
        eprintln!(
            "{}: {} of {} releases, {} of {} tools",
            path.display(),
            releases,
            count("platforms"),
            list.tools.len(),
            count("tools")
        );
        for offer in &list.offers {
            eprintln!(
                "  {}:{} {} {}",
                offer.packager,
                offer.architecture,
                offer.newest().version,
                offer.newest().name
            );
            for tool in &offer.newest().tools {
                match list.tool(tool) {
                    None => eprintln!("    elsewhere: {tool:?}"),
                    Some(found) if found.here().is_none() => eprintln!("    not for this computer: {tool:?}"),
                    _ => {}
                }
            }
        }
    }
}
