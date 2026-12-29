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
pub(super) mod tests;
