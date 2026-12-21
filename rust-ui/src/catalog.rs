//! Arduino's library catalog: the signed index, search, versions and
//! dependencies. Nothing here touches the network; see `net`.
mod net;
mod signature;
mod view;

use crate::Result;
use embedded_lab::library as engine;
use flate2::bufread::GzDecoder;
use serde::Deserialize;
use std::{
    borrow::Cow,
    cmp::{Ordering, Reverse},
    collections::HashMap,
    io::Read,
};

pub use net::Fetched;
pub use view::Pane;

/// Every release in the index is served from here. Other locations are dropped.
const SITE: &str = "https://downloads.arduino.cc/";
/// The index is 63 MB today. This only stops a runaway response.
const MAX_INDEX: u64 = 1 << 30;

#[derive(Clone, Debug)]
pub struct Dependency {
    pub name: String,
    pub needs: String,
}

#[derive(Clone, Debug)]
pub struct Release {
    pub version: String,
    /// Path on the download host, starting with `/`.
    path: String,
    pub size: u64,
    sha256: String,
    pub dependencies: Vec<Dependency>,
}

/// One library, described by its newest stable release. Releases run newest first.
#[derive(Debug)]
pub struct Entry {
    pub name: String,
    pub author: String,
    pub sentence: String,
    pub paragraph: String,
    pub website: String,
    pub category: String,
    pub license: String,
    pub architectures: Vec<String>,
    pub includes: Vec<String>,
    pub retired: bool,
    pub releases: Vec<Release>,
    /// How many other libraries need this one.
    pub dependents: u32,
    name_key: String,
    text_key: String,
}

impl Entry {
    /// The newest stable release, or the newest one if all are previews.
    pub fn newest(&self) -> usize {
        self.releases.iter().position(|r| !Version::parse(&r.version).preview()).unwrap_or(0)
    }
    pub fn supports(&self, architecture: &str) -> bool {
        self.architectures.is_empty() || self.architectures.iter().any(|a| a == "*" || a == architecture)
    }
}

#[derive(Debug)]
pub struct Catalog {
    pub entries: Vec<Entry>,
    /// When Arduino signed the index, in Unix seconds.
    pub signed: u64,
    by_name: HashMap<String, usize>,
}

#[derive(Deserialize)]
struct Index<'a> {
    #[serde(borrow)]
    libraries: Vec<Raw<'a>>,
}

#[derive(Deserialize)]
struct Raw<'a> {
    #[serde(borrow)]
    name: Cow<'a, str>,
    #[serde(borrow)]
    version: Cow<'a, str>,
    #[serde(borrow, default)]
    author: Cow<'a, str>,
    #[serde(borrow, default)]
    sentence: Cow<'a, str>,
    #[serde(borrow, default)]
    paragraph: Cow<'a, str>,
    #[serde(borrow, default)]
    website: Cow<'a, str>,
    #[serde(borrow, default)]
    category: Cow<'a, str>,
    #[serde(borrow, default)]
    license: Cow<'a, str>,
    #[serde(borrow, default)]
    architectures: Vec<Cow<'a, str>>,
    #[serde(borrow, default)]
    types: Vec<Cow<'a, str>>,
    #[serde(borrow, default, rename = "providesIncludes")]
    includes: Vec<Cow<'a, str>>,
    #[serde(borrow, default)]
    dependencies: Vec<RawDependency<'a>>,
    #[serde(borrow)]
    url: Cow<'a, str>,
    size: u64,
    #[serde(borrow)]
    checksum: Cow<'a, str>,
}

#[derive(Deserialize)]
struct RawDependency<'a> {
    #[serde(borrow)]
    name: Cow<'a, str>,
    #[serde(borrow, default)]
    version: Cow<'a, str>,
}

/// One line of display text.
fn line(s: &str) -> String {
    s.split(|c: char| c.is_control() || c == ' ').filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ")
}

/// One line without the HTML some descriptions contain. Other text in angle brackets, such as a header, stays.
pub fn prose(s: &str) -> String {
    let (mut out, mut rest) = (String::new(), s);
    while let Some(at) = rest.find('<') {
        let tag = rest[at + 1..].trim_start_matches('/');
        let name = tag.split(|c: char| !c.is_ascii_alphanumeric()).next().unwrap_or_default();
        let (text, after) = rest.split_at(at);
        out.push_str(text);
        let known = ["a", "b", "i", "u", "em", "strong", "code", "sup", "sub", "span"];
        let breaks = ["br", "p", "li", "ul", "ol", "div", "h1", "h2", "h3", "h4"];
        let is = |all: &[&str]| all.iter().any(|t| name.eq_ignore_ascii_case(t));
        match after.find('>').filter(|_| is(&known) || is(&breaks)) {
            Some(end) => {
                out.push_str(if is(&breaks) { " " } else { "" });
                rest = &after[end + 1..];
            }
            None => {
                out.push('<');
                rest = &after[1..];
            }
        }
    }
    line(&(out + rest))
}

/// Search text: lower case, with `_` and `-` as spaces.
fn folded(s: &str) -> String {
    s.to_lowercase().replace(['_', '-'], " ")
}

impl Raw<'_> {
    fn release(&self) -> Option<Release> {
        let path = self.url.strip_prefix(SITE)?;
        let sha256 = self.checksum.strip_prefix("SHA-256:")?.to_ascii_lowercase();
        let safe = |c: u8| c.is_ascii_graphic() && !matches!(c, b'?' | b'#' | b'\\');
        if !path.bytes().all(safe) || sha256.len() != 64 || !sha256.bytes().all(|c| c.is_ascii_hexdigit()) {
            return None;
        }
        Some(Release {
            version: line(&self.version),
            path: format!("/{path}"),
            size: self.size,
            sha256,
            dependencies: self
                .dependencies
                .iter()
                .map(|d| Dependency { name: line(&d.name), needs: line(&d.version) })
                .collect(),
        })
    }
}

impl Catalog {
    /// Unpack, verify and read a compressed index. Nothing is parsed before the signature matches.
    fn read(packed: &[u8], signature: &[u8], key: &str) -> Result<Self> {
        let mut json = Vec::new();
        GzDecoder::new(packed)
            .take(MAX_INDEX + 1)
            .read_to_end(&mut json)
            .map_err(|_| "The library catalog download is damaged.")?;
        if json.len() as u64 > MAX_INDEX {
            return Err("The library catalog is unexpectedly large.".into());
        }
        let signed = signature::verify(&mut json, signature, key)?;
        Self::parse(&json, signed)
    }

    fn parse(json: &[u8], signed: u64) -> Result<Self> {
        let index: Index = serde_json::from_slice(json).map_err(|e| format!("Cannot read the catalog. {e}"))?;
        let mut grouped: HashMap<&str, Vec<(&Raw, Release)>> = HashMap::new();
        for raw in &index.libraries {
            if let Some(release) = raw.release() {
                grouped.entry(&raw.name).or_default().push((raw, release));
            }
        }
        let mut entries: Vec<Entry> = grouped
            .into_iter()
            .map(|(name, mut releases)| {
                releases.sort_by_cached_key(|(_, r)| Reverse(Version::parse(&r.version)));
                let stable = |(_, r): &&(&Raw, Release)| !Version::parse(&r.version).preview();
                let raw = releases.iter().find(stable).unwrap_or(&releases[0]).0;
                let lines = |all: &[Cow<str>]| all.iter().map(|s| line(s)).collect::<Vec<_>>();
                let includes: Vec<_> = lines(&raw.includes).into_iter().filter(|i| !i.is_empty()).collect();
                // Addresses in author fields help nobody search or choose.
                let author = line(raw.author.split('<').next().unwrap_or_default());
                let (sentence, paragraph) = (prose(&raw.sentence), prose(&raw.paragraph));
                Entry {
                    name_key: folded(name),
                    text_key: folded(&format!(
                        "{} {author} {sentence} {paragraph} {}",
                        includes.join(" "),
                        raw.category
                    )),
                    name: line(name),
                    author,
                    sentence,
                    paragraph,
                    website: line(&raw.website),
                    category: line(&raw.category),
                    license: line(&raw.license),
                    architectures: lines(&raw.architectures),
                    includes,
                    retired: raw.types.iter().any(|t| t == "Retired"),
                    releases: releases.into_iter().map(|(_, r)| r).collect(),
                    dependents: 0,
                }
            })
            .collect();
        entries.sort_by(|a, b| a.name.cmp(&b.name));
        let by_name: HashMap<_, _> = entries.iter().enumerate().map(|(i, e)| (e.name.clone(), i)).collect();
        let needed: Vec<usize> = entries
            .iter()
            .flat_map(|e| &e.releases[e.newest()].dependencies)
            .filter_map(|d| by_name.get(&d.name).copied())
            .collect();
        for i in needed {
            entries[i].dependents += 1;
        }
        Ok(Self { entries, signed, by_name })
    }

    pub fn find(&self, name: &str) -> Option<usize> {
        self.by_name.get(name).copied()
    }

    /// Entries matching every word of `query`, best first. An empty query lists the most needed libraries.
    /// `topic` keeps one category, or all when empty.
    pub fn search(&self, query: &str, topic: &str, architecture: &str) -> Vec<usize> {
        let query = folded(query);
        // `Servo.h` finds Servo even when the library does not list its headers.
        let words: Vec<_> = query.split_whitespace().map(|w| w.strip_suffix(".h").unwrap_or(w)).collect();
        let whole = words.join(" ");
        let mut hits: Vec<_> = self
            .entries
            .iter()
            .enumerate()
            .filter(|(_, e)| topic.is_empty() || e.category == topic)
            .filter_map(|(i, e)| {
                let named = words.iter().all(|w| e.name_key.contains(w));
                if !named && !words.iter().all(|w| e.name_key.contains(w) || e.text_key.contains(w)) {
                    return None;
                }
                let header = |i: &String| folded(i).strip_suffix(".h") == Some(&whole);
                let exact = e.name_key == whole || e.includes.iter().any(header);
                // Libraries others build on are usually the ones people mean, by name above all.
                let weight = (e.dependents + 1) * if named { 8 } else { 1 };
                let unfit = e.retired || !e.supports(architecture);
                Some((e.name_key != whole, !exact, unfit, Reverse(weight), !e.name_key.starts_with(&whole), i))
            })
            .collect();
        hits.sort_unstable();
        hits.into_iter().map(|hit| hit.5).collect()
    }

    /// Everything adding this release brings in. `present` lists the project's libraries.
    pub fn plan(&self, entry: usize, release: usize, present: &[(String, String)]) -> Plan {
        let here = |name: &str| {
            let dir = engine::dir_for(name);
            present.iter().find(|(n, _)| n == name || engine::dir_for(n) == dir).map(|(_, version)| version)
        };
        let mut picks = vec![(entry, release)];
        // Every condition met so far: who asks, for what, and which versions.
        let mut asked: Vec<(usize, &Dependency)> = vec![];
        let mut queue = vec![(entry, release)];
        while let Some((from, r)) = queue.pop() {
            for d in &self.entries[from].releases[r].dependencies {
                if asked.iter().any(|(f, old)| *f == from && old.name == d.name && old.needs == d.needs) {
                    continue;
                }
                asked.push((from, d));
                let Some(found) = self.find(&d.name).filter(|_| here(&d.name).is_none()) else { continue };
                if found == entry {
                    continue;
                }
                // The newest release that suits everyone who asked, stable if possible. Conditions only
                // accumulate, so choices only narrow and this ends.
                let wants: Vec<_> = asked
                    .iter()
                    .filter(|(_, a)| a.name == d.name)
                    .filter_map(|(_, a)| Needs::parse(&a.needs))
                    .collect();
                let releases = &self.entries[found].releases;
                let suits = |previews: bool| {
                    releases.iter().position(|r| {
                        let v = Version::parse(&r.version);
                        (previews || !v.preview()) && wants.iter().all(|w| w.allow(&v))
                    })
                };
                let best = suits(false).or_else(|| suits(true));
                let at = picks.iter().position(|(e, _)| *e == found);
                let pick = match (at, best) {
                    (Some(at), None) => picks[at].1,
                    (_, best) => best.unwrap_or_else(|| self.entries[found].newest()),
                };
                match at {
                    Some(at) if picks[at].1 == pick => {}
                    Some(at) => {
                        picks[at].1 = pick;
                        queue.push((found, pick));
                    }
                    None => {
                        picks.push((found, pick));
                        queue.push((found, pick));
                    }
                }
            }
        }
        let mut notes = Vec::new();
        for (from, d) in asked {
            let version = here(&d.name).cloned().or_else(|| {
                let found = self.find(&d.name)?;
                let (e, r) = picks.iter().find(|(e, _)| *e == found)?;
                Some(self.entries[*e].releases[*r].version.clone())
            });
            let note = match version {
                None => {
                    format!("{} is not in the catalog. It may come with the board or need adding by hand", d.name)
                }
                Some(v) if Needs::parse(&d.needs).is_some_and(|w| !w.allow(&Version::parse(&v))) => {
                    format!("{} asks for {} {}, not {v}", self.entries[from].name, d.name, d.needs)
                }
                Some(_) => continue,
            };
            if !notes.contains(&note) {
                notes.push(note);
            }
        }
        Plan { picks, notes }
    }
}

/// Releases to add together, the chosen one first, and dependencies that need a look.
#[derive(Debug)]
pub struct Plan {
    pub picks: Vec<(usize, usize)>,
    pub notes: Vec<String>,
}

/// A version with Arduino's relaxed rules: missing parts are zero.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Version {
    parts: [u64; 3],
    pre: Vec<String>,
}

impl Version {
    pub fn parse(s: &str) -> Self {
        let s = s.trim().split('+').next().unwrap_or_default();
        let (numbers, pre) = s.split_once('-').unwrap_or((s, ""));
        let mut parts = [0; 3];
        for (part, n) in parts.iter_mut().zip(numbers.split('.')) {
            *part = n.parse().unwrap_or(0);
        }
        Self { parts, pre: pre.split('.').filter(|p| !p.is_empty()).map(Into::into).collect() }
    }
    pub fn preview(&self) -> bool {
        !self.pre.is_empty()
    }
}

impl Ord for Version {
    fn cmp(&self, other: &Self) -> Ordering {
        let part = |a: &String, b: &String| match (a.parse::<u64>(), b.parse::<u64>()) {
            (Ok(a), Ok(b)) => a.cmp(&b),
            (Ok(_), Err(_)) => Ordering::Less,
            (Err(_), Ok(_)) => Ordering::Greater,
            _ => a.cmp(b),
        };
        // A preview comes before its release.
        self.parts.cmp(&other.parts).then_with(|| self.pre.is_empty().cmp(&other.pre.is_empty())).then_with(|| {
            let differ = self.pre.iter().zip(&other.pre).map(|(a, b)| part(a, b)).find(|o| o.is_ne());
            differ.unwrap_or_else(|| self.pre.len().cmp(&other.pre.len()))
        })
    }
}

impl PartialOrd for Version {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// A dependency's version condition, such as `>=1.2.0 && <2.0.0`.
struct Needs(Vec<Vec<(&'static str, Version)>>);

impl Needs {
    /// `None` for an empty or unreadable condition, which any version satisfies.
    fn parse(s: &str) -> Option<Self> {
        let one = |s: &str| {
            let s = s.trim().trim_matches(['(', ')']).trim();
            let op = ["<=", ">=", "<", ">", "=", "^", "~"].into_iter().find(|op| s.starts_with(op));
            let version = s[op.map_or(0, str::len)..].trim();
            let readable = version.starts_with(|c: char| c.is_ascii_digit()) && !version.contains([' ', '(', ')']);
            readable.then(|| (op.unwrap_or("="), Version::parse(version)))
        };
        s.split("||").map(|all| all.split("&&").map(one).collect()).collect::<Option<_>>().map(Self)
    }
    fn allow(&self, v: &Version) -> bool {
        self.0.iter().any(|all| {
            all.iter().all(|(op, want)| match *op {
                "=" => v == want,
                ">" => v > want,
                ">=" => v >= want,
                "<" => v < want,
                "<=" => v <= want,
                op => {
                    // `^` keeps the first nonzero part, `~` keeps major and minor.
                    let keep = if op == "~" { 1 } else { want.parts.iter().position(|&n| n != 0).unwrap_or(2) };
                    v >= want && v.parts[..=keep] == want.parts[..=keep]
                }
            })
        })
    }
}

/// `21 Dec 2026` for a time in Unix seconds, in UTC.
fn date(seconds: u64) -> String {
    const MONTHS: [&str; 12] =
        ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    let mut days = seconds / 86_400;
    let mut year = 1970;
    let leap = |y: u64| y.is_multiple_of(4) && (!y.is_multiple_of(100) || y.is_multiple_of(400));
    while days >= 365 + u64::from(leap(year)) {
        days -= 365 + u64::from(leap(year));
        year += 1;
    }
    let lengths = [31, 28 + u64::from(leap(year)), 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
    let mut month = 0;
    while days >= lengths[month] {
        days -= lengths[month];
        month += 1;
    }
    format!("{} {} {year}", days + 1, MONTHS[month])
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use flate2::{Compression, write::GzEncoder};
    use std::io::Write;

    /// A small index signed with a throwaway key made only for these tests.
    pub const INDEX: &[u8] = include_bytes!("catalog/testdata/index.json");
    pub const SIGNATURE: &[u8] = include_bytes!("catalog/testdata/index.json.sig");
    pub const KEY: &str = include_str!("catalog/testdata/key.hex");

    pub fn packed(json: &[u8]) -> Vec<u8> {
        let mut gz = GzEncoder::new(Vec::new(), Compression::default());
        gz.write_all(json).unwrap();
        gz.finish().unwrap()
    }

    pub fn catalog() -> Catalog {
        Catalog::read(&packed(INDEX), SIGNATURE, KEY).unwrap()
    }

    fn names(c: &Catalog, query: &str, arch: &str) -> Vec<String> {
        c.search(query, "", arch).into_iter().map(|i| c.entries[i].name.clone()).collect()
    }

    #[test]
    fn reads_only_signed_indexes() {
        let c = catalog();
        assert_eq!(date(c.signed), "14 Nov 2023");
        assert_eq!((date(0), date(951_782_400)), ("1 Jan 1970".into(), "29 Feb 2000".into()));
        assert!(Catalog::read(b"not gzip", SIGNATURE, KEY).unwrap_err().to_string().contains("damaged"));
        let forged = String::from_utf8(INDEX.to_vec()).unwrap().replace("1.3.0", "1.3.1");
        let error = Catalog::read(&packed(forged.as_bytes()), SIGNATURE, KEY).unwrap_err().to_string();
        assert!(error.contains("not signed by Arduino"), "{error}");
    }

    #[test]
    fn groups_releases_and_drops_unsafe_ones() {
        let c = catalog();
        let servo = &c.entries[c.find("Servo").unwrap()];
        let versions: Vec<_> = servo.releases.iter().map(|r| r.version.as_str()).collect();
        assert_eq!(versions, ["2.0.0-beta.1", "1.10.0", "1.3.0"], "numeric order, newest first");
        assert_eq!(servo.releases[servo.newest()].version, "1.10.0", "previews are never the default");
        assert_eq!((servo.author.as_str(), servo.sentence.as_str()), ("Arduino", "Moves servos."));
        assert_eq!(servo.releases[1].path, "/libraries/github.com/arduino-libraries/Servo-1.10.0.zip");
        for dropped in ["Elsewhere", "Insecure", "Weak Checksum", "Query"] {
            assert!(c.find(dropped).is_none(), "{dropped}");
        }
    }

    #[test]
    fn search_ranks_names_headers_and_boards() {
        let c = catalog();
        assert_eq!(names(&c, "servo", "avr"), ["Servo", "ServoEasing", "Robot Arm"]);
        assert_eq!(names(&c, "SERVO easing", "avr"), ["ServoEasing"]);
        assert_eq!(names(&c, "adafruit_gfx.h", "avr"), ["Adafruit GFX Library"], "by header");
        assert_eq!(names(&c, "servoeasing.h", "avr"), ["ServoEasing"], "by name when no header is listed");
        assert_eq!(names(&c, "adafruit", "avr")[0], "Adafruit BusIO", "most needed first");
        assert_eq!(names(&c, "wifi", "esp32"), ["WiFi Kit", "Old WiFi"], "retired last");
        assert_eq!(c.search("", "", "avr").len(), c.entries.len());
        assert!(names(&c, "nothing here", "avr").is_empty());
        let kit = &c.entries[c.find("WiFi Kit").unwrap()];
        assert!(kit.supports("esp32") && !kit.supports("avr"));
    }

    #[test]
    fn plans_dependencies_once_with_their_conditions() {
        let c = catalog();
        let plan = |name: &str, present: &[(&str, &str)]| {
            let present: Vec<_> = present.iter().map(|(n, v)| (n.to_string(), v.to_string())).collect();
            let entry = c.find(name).unwrap();
            let plan = c.plan(entry, c.entries[entry].newest(), &present);
            let picks: Vec<_> = plan
                .picks
                .iter()
                .map(|&(e, r)| format!("{} {}", c.entries[e].name, c.entries[e].releases[r].version))
                .collect();
            (picks, plan.notes)
        };
        let (picks, notes) = plan("Display", &[]);
        assert_eq!(picks, ["Display 1.0.0", "Adafruit GFX Library 1.12.0", "Adafruit BusIO 1.9.0"]);
        assert_eq!(notes, ["Wire is not in the catalog. It may come with the board or need adding by hand"]);
        let (picks, notes) = plan("Display", &[("Adafruit GFX Library", "1.0.0")]);
        assert_eq!(picks, ["Display 1.0.0", "Adafruit BusIO 2.0.0"], "the present release sets no limit");
        assert!(notes.contains(&"Display asks for Adafruit GFX Library >=1.11.0, not 1.0.0".into()), "{notes:?}");
        // Libraries that need each other end instead of looping.
        assert_eq!(plan("Loop A", &[]).0, ["Loop A 1.0.0", "Loop B 1.0.0"]);
    }

    #[test]
    fn versions_and_conditions_follow_arduino() {
        let v = Version::parse;
        for (a, b) in [
            ("1.2", "1.10.0"),
            ("1.0.0-beta", "1.0.0"),
            ("1.0.0-beta.2", "1.0.0-beta.11"),
            ("1.0.0-1", "1.0.0-rc"),
            ("1.0.0-rc", "1.0.0-rc.1"),
        ] {
            assert!(v(a) < v(b), "{a} < {b}");
        }
        assert_eq!(v("1.2"), v("1.2.0+build"));
        let ok = |needs: &str, version: &str| Needs::parse(needs).unwrap().allow(&v(version));
        assert!(ok(">=1.0.0 && <2.0.0", "1.9.9") && !ok(">=1.0.0 && <2.0.0", "2.0.0"));
        assert!(ok("=1.2.3", "1.2.3") && ok("1.2.3", "1.2.3") && !ok("=1.2.3", "1.2.4"));
        assert!(ok("^1.2.0", "1.9.0") && !ok("^1.2.0", "2.0.0") && !ok("^0.2.0", "0.3.0"));
        assert!(ok("~1.2.0", "1.2.9") && !ok("~1.2.0", "1.3.0"));
        assert!(ok("<1.0.0 || >=2.0.0", "2.1.0") && !ok("<1.0.0 || >=2.0.0", "1.5.0"));
        assert!(ok("(>=1.0.0)", "1.0.0") && ok(">1.0", "1.0.1") && ok("<=1.0", "1.0.0"));
        for unreadable in ["", "latest", ">=1.0.0) (>=2.0.0", ">="] {
            assert!(Needs::parse(unreadable).is_none(), "{unreadable}");
        }
    }

    #[test]
    #[ignore = "reads an installed Arduino IDE index named by SIFLUX_ARDUINO_INDEX"]
    fn installed_index() {
        let path = std::env::var("SIFLUX_ARDUINO_INDEX").unwrap();
        let (json, sig) = (std::fs::read(&path).unwrap(), std::fs::read(path + ".sig").unwrap());
        let gz = packed(&json);
        let start = std::time::Instant::now();
        let c = Catalog::read(&gz, &sig, signature::ARDUINO).unwrap();
        println!("{} libraries, {}, read in {:?}", c.entries.len(), date(c.signed), start.elapsed());
        for query in ["", "servo", "dht", "ssd1306", "mqtt", "json", "neopixel", "PubSubClient.h"] {
            let start = std::time::Instant::now();
            let hits = names(&c, query, "avr");
            println!("{query:?}: {} in {:?}: {:?}", hits.len(), start.elapsed(), &hits[..hits.len().min(6)]);
        }
        let releases: usize = c.entries.iter().map(|e| e.releases.len()).sum();
        println!("{releases} releases");
        let start = std::time::Instant::now();
        let plans: Vec<_> = (0..c.entries.len()).map(|e| c.plan(e, c.entries[e].newest(), &[])).collect();
        let largest = plans.iter().max_by_key(|p| p.picks.len()).unwrap();
        println!(
            "plans in {:?}, largest {} for {}",
            start.elapsed(),
            largest.picks.len(),
            c.entries[largest.picks[0].0].name
        );
    }

    #[test]
    fn descriptions_lose_markup_but_keep_headers() {
        assert_eq!(prose("One.<br />Two <b>bold</b> <A href='x'>link</a>"), "One. Two bold link");
        assert_eq!(prose("Use <Wire.h> when a < b, <br"), "Use <Wire.h> when a < b, <br");
    }

    #[test]
    fn topics_narrow_results() {
        let c = catalog();
        let topic = c.entries.iter().find(|e| !e.category.is_empty()).unwrap().category.clone();
        let hits = c.search("", &topic, "avr");
        assert!(!hits.is_empty() && hits.iter().all(|&i| c.entries[i].category == topic));
        assert!(c.search("", "No such topic", "avr").is_empty());
    }
}
