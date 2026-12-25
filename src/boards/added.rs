//! Boards that others made. Arduino calls their files a platform. It is in a folder of its own in the tool
//! folder, together with its compilers. Its `boards.txt` says which boards there are and what each can have.
//! Everything in it is text from elsewhere.
mod recipe;

use super::{Board, Choice, Pins, Setting, Settings, settings::Menu};
use crate::{
    Result,
    live::{read, sha},
    platform::check_unlinked,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeSet, HashMap},
    fs,
    path::{Path, PathBuf},
    sync::{PoisonError, RwLock},
};

use recipe::Recipe;
#[cfg(all(test, target_os = "linux"))]
pub(crate) use recipe::SPEEDS;
#[cfg(target_os = "linux")]
pub(crate) use recipe::ports;
pub(crate) use recipe::upload_spec;

/// Starts the names of their folders. No package has a plus in its name.
const PREFIX: &str = "added+";
/// Says what a folder has.
const NOTE: &str = "added.json";
/// The biggest one today has 3 MB.
const MAX_BOARDS: u64 = 32 << 20;
/// Longer than any board with all its settings.
const MAX_ID: usize = 2048;
const MAX_LABEL: usize = 100;

/// The files of one maker for one kind of chip.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Platform {
    schema: u32,
    /// The first and second part of what Arduino calls its boards.
    pub packager: String,
    pub architecture: String,
    pub name: String,
    pub version: String,
    /// The link to the list that it comes from.
    pub source: String,
    /// Of the files that describe the boards and how to build for them.
    sha256: String,
}

/// What is special about an added board.
#[derive(Debug, PartialEq, Eq)]
pub struct Added {
    /// None if the files for this board, or for one of its settings, are not there.
    pub(super) platform: Option<&'static Platform>,
    pub(super) architecture: &'static str,
    pub(super) menus: Vec<Menu>,
    recipe: Recipe,
}

/// Whether Arduino allows this as a part of the name of a board. It then is a safe folder name too.
pub fn is_name(text: &str) -> bool {
    let plain = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.');
    (1..=64).contains(&text.len()) && text.bytes().all(plain) && !text.starts_with('.') && !text.ends_with('.')
}

/// Whether this is a version that can be a folder name.
pub fn is_version(text: &str) -> bool {
    is_name(&text.replace('+', "-"))
}

impl Platform {
    pub fn new(packager: &str, architecture: &str, name: &str, version: &str, source: &str) -> Result<Self> {
        if ![packager, architecture].iter().all(|part| is_name(part)) || !is_version(version) {
            return Err("The list has a package with an unusual name or version.".into());
        }
        Ok(Self {
            schema: 1,
            packager: packager.into(),
            architecture: architecture.into(),
            name: label(name),
            version: version.into(),
            source: source.into(),
            sha256: String::new(),
        })
    }

    /// Its folder in the tool folder.
    pub fn folder(&self) -> String {
        format!("{PREFIX}{}+{}", self.packager, self.architecture)
    }

    /// Where Arduino CLI looks for its files, in that folder.
    pub fn hardware(&self) -> String {
        format!("data/packages/{}/hardware/{}/{}", self.packager, self.architecture, self.version)
    }

    /// Of the files that say how to build. Those that are not there count too.
    fn digest(&self, folder: &Path) -> Result<String> {
        let mut all = String::new();
        for name in ["boards.txt", "platform.txt", "boards.local.txt", "platform.local.txt"] {
            let path = folder.join(self.hardware()).join(name);
            let sha = match path.symlink_metadata() {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound && name != "boards.txt" => "none".into(),
                _ => sha(&read(&path, MAX_BOARDS).map_err(|e| format!("{name}: {e}"))?),
            };
            all += &format!("{name} {sha}\n");
        }
        Ok(sha(all.as_bytes()))
    }

    /// Notes what a finished folder has. Returns how many boards that is.
    pub fn finish(mut self, folder: &Path) -> Result<usize> {
        self.sha256 = self.digest(folder)?;
        let count = self.clone().read(folder)?.1.len();
        if count == 0 {
            return Err("It has no boards.".into());
        }
        let mut note = serde_json::to_vec_pretty(&self)?;
        note.push(b'\n');
        fs::write(folder.join(NOTE), note)?;
        Ok(count)
    }

    fn read(self, folder: &Path) -> Result<(&'static Self, &'static [Board])> {
        let hardware = folder.join(self.hardware());
        let mut text = String::from_utf8_lossy(&read(&hardware.join("boards.txt"), MAX_BOARDS)?).into_owned();
        // Arduino reads this one afterwards.
        let local = hardware.join("boards.local.txt");
        if local.symlink_metadata().is_ok() {
            text = text + "\n" + &String::from_utf8_lossy(&read(&local, MAX_BOARDS)?);
        }
        let platform: &'static Self = Box::leak(Box::new(self));
        Ok((platform, Vec::leak(read_boards(&text, platform))))
    }

    /// What a folder says that it has.
    fn noted(folder: &Path) -> Result<Self> {
        let path = folder.join(NOTE);
        check_unlinked(&path)?;
        let platform: Self = serde_json::from_slice(&read(&path, 8192)?)?;
        let name = folder.file_name().and_then(|name| name.to_str());
        let known = [&platform.packager, &platform.architecture].iter().all(|part| is_name(part));
        if platform.schema != 1 || !known || !is_version(&platform.version) || name != Some(&platform.folder()) {
            return Err("It is from another version of SiFlux.".into());
        }
        check_unlinked(&folder.join(platform.hardware()))?;
        Ok(platform)
    }

    /// Fails unless the folder still has what was installed.
    pub(crate) fn check(&self, root: &Path) -> Result<()> {
        let (name, folder) = (&self.name, root.join(self.folder()));
        let noted = Self::noted(&folder).ok();
        if noted.as_ref().is_some_and(|noted| noted != self) {
            return Err(format!(
                "Another SiFlux window changed {name}. Open Tools → More boards here, then build again."
            )
            .into());
        }
        if noted.is_some() && self.digest(&folder).is_ok_and(|sha| sha == self.sha256) {
            return Ok(());
        }
        Err(format!("The files for {name} are damaged. Remove them in Tools → More boards, then add them again.")
            .into())
    }

    /// Changes with everything that a build could see.
    pub(crate) fn fingerprint(&self) -> String {
        format!("{} {} {}", self.folder(), self.version, self.sha256)
    }

    pub fn boards(&self) -> impl Iterator<Item = Board> {
        boards().iter().copied().filter(|board| board.platform() == Some(self))
    }
}

/// Text from a list or a board file for one line on the screen.
pub fn label(text: &str) -> String {
    let words = text.split(|c: char| c.is_control() || c.is_whitespace()).filter(|word| !word.is_empty());
    words.collect::<Vec<_>>().join(" ").chars().take(MAX_LABEL).collect()
}

/// Text that stays for as long as SiFlux runs, as that of fixed boards does. Each is only kept once per file.
fn keep(text: String) -> &'static str {
    Box::leak(text.into_boxed_str())
}

/// Properties of a file of Arduino, in its order. Some are only for one system.
fn properties(text: &str) -> impl Iterator<Item = (&str, &str)> {
    const SYSTEMS: [&str; 3] = [".linux", ".windows", ".macosx"];
    let here = if cfg!(windows) {
        ".windows"
    } else if cfg!(target_os = "macos") {
        ".macosx"
    } else {
        ".linux"
    };
    let lines = text.trim_start_matches('\u{feff}').lines().map(str::trim).filter(|line| !line.starts_with('#'));
    lines.filter_map(|line| line.split_once('=')).filter_map(move |(key, value)| {
        let key = key.trim();
        match SYSTEMS.iter().find(|system| key.ends_with(*system)) {
            Some(system) if *system != here => None,
            _ => Some((key.strip_suffix(here).unwrap_or(key), value.trim())),
        }
    })
}

/// A choice in a menu and its label, if it has one so far.
type Mention<'a> = (&'a str, Option<&'a str>);

#[derive(Default)]
struct Draft<'a> {
    name: &'a str,
    hidden: bool,
    /// Each with the names and labels of its choices. Arduino takes the first one that is mentioned.
    menus: Vec<(&'a str, Vec<Mention<'a>>)>,
    recipe: Recipe,
}

/// The boards in a `boards.txt`, in its order. Leaves out what Arduino could not take on its command line.
fn read_boards(text: &str, platform: &'static Platform) -> Vec<Board> {
    let mut drafts: Vec<(&str, Draft)> = vec![];
    let mut places: HashMap<&str, usize> = HashMap::new();
    let mut titles: HashMap<&str, &str> = HashMap::new();
    for (key, value) in properties(text) {
        let Some((id, rest)) = key.split_once('.') else { continue };
        if id == "menu" {
            titles.insert(rest, value);
            continue;
        }
        let place = *places.entry(id).or_insert_with(|| {
            drafts.push((id, Draft::default()));
            drafts.len() - 1
        });
        let draft = &mut drafts[place].1;
        match rest {
            "name" => draft.name = value,
            "hide" => draft.hidden = true,
            _ => {
                let Some((menu, rest)) = rest.strip_prefix("menu.").and_then(|rest| rest.split_once('.')) else {
                    draft.recipe.add(rest, value);
                    continue;
                };
                // Longer keys say what a choice means.
                let (choice, value) = match rest.split_once('.') {
                    Some((choice, key)) => {
                        draft.recipe.add_for(menu, choice, key, value);
                        (choice, None)
                    }
                    None => (rest, Some(value)),
                };
                let at = draft.menus.iter().position(|(id, _)| *id == menu).unwrap_or_else(|| {
                    draft.menus.push((menu, vec![]));
                    draft.menus.len() - 1
                });
                let choices = &mut draft.menus[at].1;
                match choices.iter_mut().find(|(id, _)| *id == choice) {
                    Some((_, label)) => *label = value.or(*label),
                    None => choices.push((choice, value)),
                }
            }
        }
    }
    let board = |(id, draft): (&str, Draft)| {
        if draft.hidden || draft.name.is_empty() || !is_name(id) {
            return None;
        }
        let standard = draft.menus.iter().filter_map(|(menu, choices)| Some((*menu, choices.first()?.0)));
        let recipe = draft.recipe.finish(standard);
        // Without a name for the standard one there would be no way back to it.
        let menus = draft.menus.into_iter().filter_map(|(menu, mut choices)| {
            let usable = |(id, name): &Mention| is_choice(id) && name.is_some();
            let whole = is_name(menu) && choices.first().is_some_and(usable);
            choices.retain(usable);
            whole.then_some((menu, choices))
        });
        let menus = menus.take(Settings::SLOTS).enumerate();
        let menus = menus.map(|(slot, (id, choices))| Menu {
            slot,
            id: id.into(),
            name: label(titles.get(id).copied().unwrap_or(id)),
            // More than any board has. The place of each has to fit one byte.
            choices: choices
                .into_iter()
                .take(256)
                .map(|(id, name)| choice(id, name.unwrap_or_default()))
                .collect(),
        });
        let added = Added {
            platform: Some(platform),
            architecture: &platform.architecture,
            menus: menus.collect(),
            recipe,
        };
        let id = format!("{}:{}:{id}", platform.packager, platform.architecture);
        Some(profile(keep(id), keep(label(draft.name)), "", added))
    };
    drafts.into_iter().filter_map(board).collect()
}

fn choice(id: &str, name: &str) -> Choice {
    let name = label(name);
    let id = keep(id.into());
    Choice { id, label: if name.is_empty() { id } else { keep(name) }, hint: "" }
}

fn is_choice(text: &str) -> bool {
    let plain = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.' | b'=');
    (1..=128).contains(&text.len()) && text.bytes().all(plain)
}

fn profile(id: &'static str, name: &'static str, processor: &'static str, added: Added) -> Board {
    // The files of the board know how much fits.
    super::profile(id, name, processor, id, 0, Pins::Added(Box::leak(Box::new(added))))
}

/// The platforms that are there with their boards, and boards that projects name although they are not.
struct Known {
    platforms: Vec<(&'static Platform, &'static [Board])>,
    boards: &'static [Board],
    absent: Vec<(String, Board)>,
}

static KNOWN: RwLock<Known> = RwLock::new(Known { platforms: vec![], boards: &[], absent: vec![] });

pub(super) fn boards() -> &'static [Board] {
    KNOWN.read().unwrap_or_else(PoisonError::into_inner).boards
}

/// A folder for added boards. Without a platform it needs attention.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Installed {
    pub folder: PathBuf,
    pub platform: Option<&'static Platform>,
}

/// Looks for added boards in the tool folder. From then on they are boards like all others.
pub fn load(root: &Path) -> Vec<Installed> {
    let names =
        fs::read_dir(root).into_iter().flatten().filter_map(|item| item.ok()?.file_name().into_string().ok());
    let mut names: Vec<_> = names.filter(|name| name.starts_with(PREFIX)).collect();
    names.sort();
    let mut known = KNOWN.write().unwrap_or_else(PoisonError::into_inner);
    let mut platforms = vec![];
    let mut found = vec![];
    for name in names {
        let folder = root.join(name);
        let platform = Platform::noted(&folder).and_then(|platform| {
            let before = known.platforms.iter().find(|(old, _)| **old == platform).copied();
            before.map_or_else(|| platform.read(&folder), Ok)
        });
        platforms.extend(platform.as_ref().ok().copied());
        found.push(Installed { folder, platform: platform.ok().map(|(platform, _)| platform) });
    }
    if platforms != known.platforms {
        known.boards = Vec::leak(platforms.iter().flat_map(|(_, boards)| boards.iter().copied()).collect());
        known.platforms = platforms;
    }
    found
}

/// Whether text names an added board, as in `rp2040:rp2040:rpipico:flash=2097152_0`.
pub(super) fn is_id(text: &str) -> bool {
    text.bytes().filter(|b| *b == b':').count() > 1
}

/// The added board with this name and these settings. If it is not there, it still has them, so that a project
/// keeps them. A build then says what is missing.
pub(super) fn parse(text: &str) -> Option<Board> {
    let mut parts = text.splitn(4, ':');
    let names = [parts.next()?, parts.next()?, parts.next()?];
    let settings = parts.next();
    if text.len() > MAX_ID || !names.iter().all(|name| is_name(name)) {
        return None;
    }
    let id = names.join(":");
    if let Some(board) = boards().iter().find(|board| board.id == id).and_then(|board| board.with_all(settings)) {
        return Some(board);
    }
    let mut menus: Vec<Menu> = vec![];
    for part in settings.iter().flat_map(|settings| settings.split(',')) {
        let (menu, value) = part.split_once('=')?;
        let twice = menus.iter().any(|other| other.id == menu);
        if twice || !is_name(menu) || !is_choice(value) || menus.len() == Settings::SLOTS {
            return None;
        }
        // The standard one is unknown, but this is not it.
        let choices = vec![Choice { id: "", label: "", hint: "" }, choice(value, value)];
        menus.push(Menu { slot: menus.len(), id: menu.into(), name: menu.into(), choices });
    }
    let mut known = KNOWN.write().unwrap_or_else(PoisonError::into_inner);
    if let Some((_, board)) = known.absent.iter().find(|(old, _)| old == text) {
        return Some(*board);
    }
    let [_, architecture, name] = names.map(|name| keep(name.into()));
    let board = profile(
        keep(id),
        name,
        "(not installed)",
        Added { platform: None, architecture, menus, recipe: Recipe::default() },
    );
    let board = board.with_all(settings)?;
    known.absent.push((text.into(), board));
    Some(board)
}

/// Says why there is no build for a board whose files are not there.
pub(crate) fn absent(board: Board) -> Box<dyn std::error::Error> {
    let known = KNOWN.read().unwrap_or_else(PoisonError::into_inner);
    let mut names = board.id.split(':');
    let (packager, architecture) = (names.next().unwrap_or_default(), names.next().unwrap_or_default());
    let mut platforms = known.platforms.iter().map(|(platform, _)| platform);
    match platforms.find(|platform| platform.packager == packager && platform.architecture == architecture) {
        Some(platform) => format!(
            "{} {} does not have this board with these settings. Choose the board again.",
            platform.name, platform.version
        ),
        None => format!(
            "The files for this board ({packager}:{architecture}) are not installed. Add them in Tools → More boards."
        ),
    }
    .into()
}

/// Packages whose files a platform uses for its own boards, such as the core of Arduino.
pub fn borrows(platform: &Platform, folder: &Path) -> Result<Vec<String>> {
    let text = read(&folder.join(platform.hardware()).join("boards.txt"), MAX_BOARDS)?;
    let text = String::from_utf8_lossy(&text);
    let uses =
        properties(&text).filter(|(key, _)| key.ends_with(".build.core") || key.ends_with(".build.variant"));
    let packages: BTreeSet<_> = uses.filter_map(|(_, value)| Some(value.split_once(':')?.0)).collect();
    Ok(packages.into_iter().filter(|name| *name != platform.packager && is_name(name)).map(Into::into).collect())
}

#[cfg(test)]
pub(crate) mod tests;
