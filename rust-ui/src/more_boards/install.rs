//! Downloads the files for some boards with their compilers and puts them into a folder of their own.
use super::{
    list::{File as Archive, List, Offer, Release, ToolName},
    store::{Lists, Store},
};
use crate::{
    Result,
    libraries::catalog::net::{self, Redirects, Remote},
    setup::{
        stage::{self, Expected, Job, Shared, Stage},
        unpack::unpack,
    },
};
use embedded_lab::{
    desktop::added::{self, Platform},
    platform,
};
use std::{
    collections::BTreeSet,
    fs::{self, File},
    path::Path,
    sync::{Arc, atomic::Ordering},
};

/// Where an archive is unpacked before anyone knows which folder in it counts.
const LOOSE: &str = ".unpacked";

/// What to add, and where it comes from.
#[derive(Clone)]
pub struct Choice {
    /// The link of the list, or that of Arduino.
    pub source: String,
    pub list: Arc<List>,
    pub offer: Offer,
    pub release: usize,
}

/// Archives with their places in the folder.
type Downloads<'a> = Vec<(String, &'a Archive)>;

impl Choice {
    pub fn release(&self) -> &Release {
        &self.offer.releases[self.release]
    }

    fn platform(&self) -> Result<Platform> {
        let release = self.release();
        Platform::new(
            &self.offer.packager,
            &self.offer.architecture,
            &release.name,
            &release.version,
            &self.source,
        )
    }

    /// How much there is to download, and whether that is all. Nothing if it does not work here.
    pub fn size(&self, arduino: Option<&List>) -> Result<(u64, bool)> {
        let lists = [Some(&*self.list), arduino];
        let mut size = self.release().file.size;
        let mut all = true;
        for tool in self.release().tools.iter().collect::<BTreeSet<_>>() {
            match find(tool, lists.into_iter().flatten()) {
                Ok(Some(archive)) => size = archive.size.saturating_add(size),
                // The list of Arduino comes with the first download that needs it.
                Ok(None) if arduino.is_none() => all = false,
                Ok(None) => return Err(unknown(tool)),
                Err(e) => return Err(e),
            }
        }
        Ok((size, all))
    }
}

fn unknown(tool: &ToolName) -> Box<dyn std::error::Error> {
    format!(
        "These boards need {} {} from {}, which is in no list that SiFlux knows. Tell the makers of the boards.",
        tool.name, tool.version, tool.packager
    )
    .into()
}

/// The archive of a tool for this computer.
fn find<'a>(name: &ToolName, mut lists: impl Iterator<Item = &'a List>) -> Result<Option<&'a Archive>> {
    let Some(tool) = lists.find_map(|list| list.tool(name)) else { return Ok(None) };
    let archive = tool
        .here()
        .ok_or_else(|| format!("The makers of these boards have no {} for this kind of computer.", name.name))?;
    Ok(Some(archive))
}

/// Everything that a release needs.
fn downloads<'a>(platform: String, release: &'a Release, lists: &[&'a List]) -> Result<Downloads<'a>> {
    let mut all = vec![(platform, &release.file)];
    for tool in release.tools.iter().collect::<BTreeSet<_>>() {
        let archive = find(tool, lists.iter().copied())?.ok_or_else(|| unknown(tool))?;
        all.push((format!("data/packages/{}/tools/{}/{}", tool.packager, tool.name, tool.version), archive));
    }
    Ok(all)
}

/// Takes the only folder of an archive, which holds everything else, or all of it.
fn settle(loose: &Path, to: &Path, shared: &Shared) -> Result<()> {
    let mut folders = vec![];
    for item in fs::read_dir(loose)? {
        let item = item?;
        // macOS notes things about files there.
        if item.file_type()?.is_dir() && item.file_name() != "__MACOSX" {
            folders.push(item.path());
        }
    }
    let from = if let [only] = folders.as_slice() { only } else { loose };
    fs::create_dir_all(to.parent().ok_or("No place for an archive")?)?;
    stage::patiently(shared, || fs::rename(from, to))?;
    if from != loose {
        stage::patiently(shared, || fs::remove_dir_all(loose))?;
    }
    Ok(())
}

/// Download archives and unpack them where they belong.
fn bring(stage: &Stage, downloads: &Downloads, shared: &Shared) -> Result<()> {
    for (to, archive) in downloads {
        let to = stage.path().join(to);
        // Two platforms can need the same tool.
        if to.symlink_metadata().is_ok() {
            shared.size.fetch_sub(archive.size, Ordering::Relaxed);
            continue;
        }
        let loose = stage.path().join(LOOSE);
        let expected = Expected { name: &archive.name, size: archive.size, checksum: &archive.checksum };
        let get = |out: &mut dyn std::io::Write| {
            shared.say(format!("Downloading {}…", archive.name));
            let (host, path) = (archive.address.host(), &archive.address.path);
            net::save(
                Remote { host, path, size: archive.size, redirects: Redirects::Https },
                &shared.transfer,
                out,
            )
        };
        let unpack = |file: &File| {
            platform::create_dir(&loose)?;
            unpack(&archive.name, file, &loose, false, &shared.transfer.stop)?;
            settle(&loose, &to, shared)
        };
        stage.receive(&expected, shared, get, unpack)?;
    }
    Ok(())
}

fn total(downloads: &Downloads) -> u64 {
    downloads.iter().fold(0, |sum, (_, archive)| archive.size.saturating_add(sum))
}

/// The lists to look in, after getting that of Arduino.
fn with_arduino(store: &Store, lists: &mut Lists, shared: &Shared) -> Result<()> {
    if lists.arduino.is_none() {
        shared.say("Getting Arduino’s list…".into());
        // The progress is only about the archives.
        let before = shared.transfer.received.load(Ordering::Relaxed);
        *lists = store.fetch_arduino(lists, &shared.transfer)?;
        shared.transfer.received.store(before, Ordering::Relaxed);
    }
    Ok(())
}

fn known<'a>(choice: &'a Choice, lists: &'a Lists) -> Vec<&'a List> {
    [Some(&*choice.list), lists.arduino.as_deref()].into_iter().flatten().collect()
}

fn install(root: &Path, choice: &Choice, mut lists: Lists, shared: &Shared) -> Result<()> {
    let store = Store::new(root);
    if !store.trusts(&choice.source)? {
        return Err("Allow the link of these boards first.".into());
    }
    platform::check_tool_support()?;
    platform::check_tool_path(root)?;
    let platform = choice.platform()?;
    let target = root.join(platform.folder());
    let (dir, name) = stage::hold(false, &target)?;
    let _lock = stage::lock(false, &dir)?;
    let release = choice.release();
    if release.tools.iter().any(|tool| choice.list.tool(tool).is_none()) {
        with_arduino(&store, &mut lists, shared)?;
    }
    let all = downloads(platform.hardware(), release, &known(choice, &lists))?;
    shared.size.store(total(&all), Ordering::Relaxed);
    let stage = Stage::new(&dir)?;
    stage.bring_tools(root, shared)?;
    bring(&stage, &all, shared)?;
    // Some makers only bring their boards and use the core of Arduino.
    for package in added::borrows(&platform, &stage.path())? {
        with_arduino(&store, &mut lists, shared)?;
        let known = known(choice, &lists);
        let Some(other) = known.iter().find_map(|list| list.offer(&package, &platform.architecture)) else {
            return Err(format!(
                "These boards use files from {package}, which are in no list that SiFlux knows. Tell the makers \
                 of the boards."
            )
            .into());
        };
        let release = other.newest();
        let place = Platform::new(&package, &platform.architecture, &release.name, &release.version, "")?;
        let more = downloads(place.hardware(), release, &known)?;
        shared.size.fetch_add(total(&more), Ordering::Relaxed);
        bring(&stage, &more, shared)?;
    }
    stage.close_lists()?;
    platform.finish(&stage.path())?;
    stage.replace(name, shared)
}

/// Add boards, or another version of them.
pub fn add(root: &Path, choice: Choice, lists: Lists) -> Result<Job<String>> {
    let size = choice.size(lists.arduino.as_deref())?.0;
    let root = root.to_owned();
    Job::start("Starting…", size, None, move |shared| install(&root, &choice, lists, shared))
}

/// Remove boards with everything that came with them.
pub fn remove(folder: &Path) -> Result<Job<String>> {
    let target = folder.to_owned();
    let name = folder.file_name().unwrap_or_default().to_string_lossy().into_owned();
    Job::start("Removing files…", 0, Some(name), move |shared| stage::remove(&target, shared))
}

#[cfg(test)]
mod tests;
