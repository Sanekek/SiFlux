//! Lists of boards in Arduino's format. Each names packages with the files for some boards, called a platform,
//! and the compilers that they need. Everything in a list is text from elsewhere.
use crate::{Result, http::Address, libraries::catalog::Version, setup::stage::Checksum};
use embedded_lab::desktop::added::{is_name, is_version, label};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::Value;
use std::cmp::Reverse;

/// An archive somewhere on the web.
#[derive(Clone, Debug)]
pub struct File {
    pub name: String,
    pub address: Address,
    pub size: u64,
    pub checksum: Checksum,
}

/// A tool as a platform asks for it.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct ToolName {
    pub packager: String,
    pub name: String,
    pub version: String,
}

#[derive(Clone, Debug)]
pub struct Tool {
    pub name: ToolName,
    /// For each kind of computer.
    pub files: Vec<(String, File)>,
}

/// One version of a platform.
#[derive(Clone, Debug)]
pub struct Release {
    pub version: String,
    pub name: String,
    pub file: File,
    pub boards: Vec<String>,
    pub tools: Vec<ToolName>,
    pub old: bool,
}

/// A platform with all its versions, the newest first. There is at least one.
#[derive(Clone, Debug)]
pub struct Offer {
    pub packager: String,
    pub architecture: String,
    pub maker: String,
    pub releases: Vec<Release>,
}

impl Offer {
    pub fn newest(&self) -> &Release {
        &self.releases[0]
    }

    pub fn is(&self, packager: &str, architecture: &str) -> bool {
        self.packager == packager && self.architecture == architecture
    }
}

#[derive(Debug, Default)]
pub struct List {
    pub offers: Vec<Offer>,
    pub tools: Vec<Tool>,
}

#[derive(Deserialize)]
struct RawPackage {
    name: String,
    #[serde(default)]
    maintainer: Option<String>,
    #[serde(default)]
    platforms: Option<Vec<Value>>,
    #[serde(default)]
    tools: Option<Vec<Value>>,
}

#[derive(Deserialize)]
struct RawFile {
    url: String,
    #[serde(rename = "archiveFileName")]
    name: String,
    checksum: String,
    size: Value,
}

impl RawFile {
    fn read(self) -> Option<File> {
        // Some older lists still have links without encryption to servers that have it by now.
        let address = match self.url.split_at_checked(7) {
            Some((start, rest)) if start.eq_ignore_ascii_case("http://") => {
                Address::parse(&format!("https://{rest}"))?
            }
            _ => Address::parse(&self.url)?,
        };
        let size = self.size.as_u64().or_else(|| self.size.as_str()?.trim().parse().ok())?;
        // Its ending says what kind of archive it is.
        let name =
            Some(self.name).filter(|name| (1..=255).contains(&name.len()) && !name.contains(char::is_control))?;
        Some(File { name, address, size, checksum: Checksum::parse(&self.checksum)? })
    }
}

#[derive(Deserialize)]
struct RawPlatform {
    name: String,
    architecture: String,
    version: String,
    #[serde(default)]
    deprecated: bool,
    #[serde(default)]
    boards: Option<Vec<Value>>,
    #[serde(default, rename = "toolsDependencies")]
    tools: Option<Vec<Value>>,
    #[serde(flatten)]
    file: RawFile,
}

#[derive(Deserialize)]
struct RawNeed {
    packager: String,
    name: String,
    version: String,
}

impl RawNeed {
    fn read(self) -> Option<ToolName> {
        let Self { packager, name, version } = self;
        let safe = is_name(&packager) && is_name(&name) && is_version(&version);
        safe.then_some(ToolName { packager, name, version })
    }
}

impl RawPlatform {
    /// Nothing if SiFlux could not install it anyway.
    fn read(self) -> Option<(String, Release)> {
        if !is_name(&self.architecture) || !is_version(&self.version) {
            return None;
        }
        let needs = self.tools.unwrap_or_default();
        let tools = needs.into_iter().map(|need| entry::<RawNeed>(need)?.read()).collect::<Option<Vec<_>>>()?;
        let boards = self.boards.unwrap_or_default();
        let boards = boards.iter().filter_map(|board| Some(label(board["name"].as_str()?)));
        let mut name = label(&self.name);
        let mut old = self.deprecated;
        // Arduino has no other sign for this in older lists.
        if let Some((why, rest)) = name.strip_prefix('[').and_then(|name| name.split_once(']'))
            && why.to_ascii_lowercase().starts_with("deprecated")
        {
            old = true;
            name = rest.trim().into();
        }
        if name.is_empty() {
            name.clone_from(&self.architecture);
        }
        let boards = boards.filter(|name| !name.is_empty()).collect();
        let release = Release { version: self.version, name, file: self.file.read()?, boards, tools, old };
        Some((self.architecture, release))
    }
}

#[derive(Deserialize)]
struct RawTool {
    name: String,
    version: String,
    #[serde(default)]
    systems: Option<Vec<Value>>,
}

#[derive(Deserialize)]
struct RawSystem {
    host: String,
    #[serde(flatten)]
    file: RawFile,
}

/// One entry of a list. Real lists have a few that nobody can read, among many good ones.
fn entry<T: DeserializeOwned>(value: Value) -> Option<T> {
    serde_json::from_value(value).ok()
}

impl List {
    pub fn read(bytes: &[u8]) -> Result<Self> {
        const OTHER: &str = "This is not a list of boards. Look for a link that ends in index.json.";
        let mut all: Value =
            serde_json::from_slice(bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes)).map_err(|_| OTHER)?;
        let Some(Value::Array(packages)) = all.get_mut("packages").map(Value::take) else {
            return Err(OTHER.into());
        };
        let mut list = Self::default();
        for package in packages.into_iter().filter_map(entry::<RawPackage>).filter(|p| is_name(&p.name)) {
            let maker = package.maintainer.as_deref().map(label).filter(|maker| !maker.is_empty());
            let maker = maker.unwrap_or_else(|| package.name.clone());
            let platforms = package.platforms.unwrap_or_default().into_iter();
            for (architecture, release) in platforms.filter_map(|p| entry::<RawPlatform>(p)?.read()) {
                // The same package can be there twice.
                match list.offers.iter_mut().find(|offer| offer.is(&package.name, &architecture)) {
                    Some(offer) if offer.releases.iter().any(|r| r.version == release.version) => {}
                    Some(offer) => offer.releases.push(release),
                    None => list.offers.push(Offer {
                        packager: package.name.clone(),
                        architecture,
                        maker: maker.clone(),
                        releases: vec![release],
                    }),
                }
            }
            for tool in package.tools.unwrap_or_default().into_iter().filter_map(entry::<RawTool>) {
                let name = RawNeed { packager: package.name.clone(), name: tool.name, version: tool.version };
                let Some(name) = name.read() else { continue };
                let systems = tool.systems.unwrap_or_default().into_iter().filter_map(entry::<RawSystem>);
                let files = systems.filter_map(|system| Some((system.host, system.file.read()?))).collect();
                list.tools.push(Tool { name, files });
            }
        }
        for offer in &mut list.offers {
            offer.releases.sort_by_cached_key(|release| Reverse(Version::parse(&release.version)));
        }
        if list.offers.is_empty() {
            return Err("This list has no boards that SiFlux can add.".into());
        }
        Ok(list)
    }

    pub fn offer(&self, packager: &str, architecture: &str) -> Option<&Offer> {
        self.offers.iter().find(|offer| offer.is(packager, architecture))
    }

    pub fn tool(&self, name: &ToolName) -> Option<&Tool> {
        // Entries for more systems can come later.
        self.tools.iter().filter(|tool| tool.name == *name).max_by_key(|tool| tool.here().is_some())
    }
}

/// How well a tool for this kind of computer works on a computer with this system. The best is zero.
fn suits(host: &str, system: &str, chip: &str) -> Option<usize> {
    let [intel64, intel32] = [&["x86_64-", "amd64-"][..], &["i386-", "i486-", "i586-", "i686-"]];
    let kinds: &[(&[&str], &[&str])] = match (system, chip) {
        ("linux", "x86_64") => &[(intel64, &["linux-gnu"])],
        ("windows", "x86_64") => &[(intel64, &["mingw32", "cygwin"]), (intel32, &["mingw32", "cygwin"])],
        ("macos", "aarch64") => &[
            (&["arm64-", "aarch64-"], &["apple-darwin"]),
            // These need Rosetta, which macOS offers to install.
            (intel64, &["apple-darwin"]),
        ],
        _ => &[],
    };
    if host == "all" {
        return Some(kinds.len());
    }
    kinds.iter().position(|(chips, systems)| {
        chips.iter().any(|chip| host.starts_with(chip)) && systems.iter().any(|system| host.contains(system))
    })
}

impl Tool {
    /// The archive for this computer.
    pub fn here(&self) -> Option<&File> {
        let fit = |host: &str| suits(host, std::env::consts::OS, std::env::consts::ARCH);
        let files = self.files.iter().filter_map(|(host, file)| Some((fit(host)?, file)));
        files.min_by_key(|(fit, _)| *fit).map(|(_, file)| file)
    }
}

#[cfg(test)]
pub(super) mod tests {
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
            assert!(
                List::read(text.as_bytes()).unwrap_err().to_string().contains("not a list of boards"),
                "{text}"
            );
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
}
