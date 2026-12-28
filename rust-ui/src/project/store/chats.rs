//! Saved assistant chats in a private folder of the sketchbook, never in a project.
//! One JSON Lines file per chat: a header line for listing, then one line per message.
use super::{Book, open, private_child};
use crate::{
    Result,
    assistant::images::{Attachment, MAX_ENCODED_BYTES},
    project::{Edit, Suggestion, check_name},
};
use embedded_lab::platform::{Dir, open_own_file};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeSet,
    fs,
    io::{BufRead, BufReader, ErrorKind, Read},
};

/// Recent chats kept per project. Pinned chats are kept on top of these.
pub const LIMIT: usize = 128;
/// Chats of a project that has not been saved yet. Not a valid project name.
pub const UNSAVED: &str = ".unsaved";
const ROOT: &str = ".siflux-chats";
const SCHEMA: u32 = 1;
/// SiFlux writes headers itself and shortens titles, so real ones are far smaller.
const MAX_HEADER: u64 = 8192;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Header {
    schema: u32,
    pub title: String,
    pub provider: String,
    pub chat_only: bool,
    pub pinned: bool,
    /// Milliseconds since the Unix epoch.
    pub used: u64,
    /// When the project was opened. Finds an unsaved project's own chats when it is first saved.
    pub opened: u64,
    pub messages: usize,
}

impl Header {
    pub fn new(first: &str) -> Self {
        let words = first.split(|c: char| c.is_whitespace() || c.is_control()).filter(|w| !w.is_empty());
        Self {
            schema: SCHEMA,
            title: words.collect::<Vec<_>>().join(" ").chars().take(120).collect(),
            provider: String::new(),
            chat_only: false,
            pinned: false,
            used: 0,
            opened: 0,
            messages: 0,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Message {
    pub role: String,
    pub text: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub commands: Vec<Suggestion>,
    /// This reply changed the project.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub edited: bool,
    /// What it changed. Missing in chats from before SiFlux kept it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edit: Option<Edit>,
    /// Whether the project built with this reply's changes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub build: Option<Build>,
    /// Asked in Chat only, on the user's messages. Without it the mode of the whole chat counts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chat_only: Option<bool>,
    /// Reasoning/thinking text kept with a reply when enabled in Preferences. Never sent to assistants.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thinking: Option<String>,
    /// Whole seconds spent thinking, when kept with a reply.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thinking_secs: Option<u64>,
    /// Normalized image attachments stored as sidecar files under `images/<hash>.<ext>`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub images: Vec<Attachment>,
}

/// The last build of a reply's changes, with a short detail for the user.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Build {
    Waiting,
    Built(String),
    Failed(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub id: u64,
    pub header: Header,
}

#[derive(Default)]
pub struct List {
    /// Pinned chats first, then most recently used.
    pub entries: Vec<Entry>,
    /// Damaged or newer files. They are left alone and do not count.
    pub unreadable: usize,
}

fn file_name(id: u64) -> String {
    format!("{id}.jsonl")
}

/// Loads a normalized image sidecar from a pinned sketchbook `Dir` off the UI thread,
/// pinning every directory level so symlinks are never followed.
pub fn load_chat_image_from(book_root: &Dir, folder: &str, attachment: &Attachment) -> Result<Vec<u8>> {
    if folder != UNSAVED {
        check_name(folder)?;
    }
    let name = attachment.file_name().ok_or("Invalid image attachment metadata")?;
    let root = open(&book_root.join(ROOT))?;
    let chat_dir = open(&root.join(folder))?;
    let img_dir = open(&chat_dir.join("images"))?;
    let file = open_own_file(&img_dir.join(&name))?;
    let mut bytes = Vec::new();
    file.take(MAX_ENCODED_BYTES as u64 + 1).read_to_end(&mut bytes)?;
    if bytes.len() > MAX_ENCODED_BYTES {
        return Err("Stored image exceeds size limit".into());
    }
    Ok(bytes)
}

fn header(reader: &mut impl BufRead) -> Result<Header> {
    let mut line = String::new();
    reader.take(MAX_HEADER).read_line(&mut line)?;
    let header: Header = serde_json::from_str(&line)?;
    if header.schema != SCHEMA {
        return Err("This chat was saved by another SiFlux version".into());
    }
    Ok(header)
}

impl Book {
    fn chat_folder(&self, folder: &str, create: bool) -> Result<Option<Dir>> {
        if folder != UNSAVED {
            check_name(folder)?;
        }
        if create {
            return private_child(&private_child(&self.0, ROOT)?, folder).map(Some);
        }
        let path = self.0.join(ROOT).join(folder);
        match path.symlink_metadata() {
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e.into()),
            // Pin both levels, so neither can be a link.
            Ok(_) => {
                let root = open(&self.0.join(ROOT))?;
                open(&root.join(folder)).map(Some)
            }
        }
    }
    pub fn chats(&self, folder: &str) -> Result<List> {
        let mut list = List::default();
        let Some(dir) = self.chat_folder(folder, false)? else { return Ok(list) };
        for item in fs::read_dir(dir.path())? {
            let name = item?.file_name();
            let id = name.to_str().and_then(|n| n.strip_suffix(".jsonl")).and_then(|n| n.parse().ok());
            // Only exact names SiFlux writes, so an entry always leads back to its file.
            let Some(id) = id.filter(|id| name.to_str() == Some(&file_name(*id))) else { continue };
            match open_own_file(&dir.join(&name)).map_err(Into::into).and_then(|f| header(&mut BufReader::new(f)))
            {
                Ok(header) => list.entries.push(Entry { id, header }),
                Err(_) => list.unreadable += 1,
            }
        }
        list.entries.sort_by_key(|e| std::cmp::Reverse((e.header.pinned, e.header.used, e.id)));
        Ok(list)
    }
    pub fn chat(&self, folder: &str, id: u64) -> Result<(Header, Vec<Message>)> {
        let dir = self.chat_folder(folder, false)?.ok_or("This chat no longer exists")?;
        let mut reader = BufReader::new(open_own_file(&dir.join(file_name(id)))?);
        let header = header(&mut reader)?;
        let messages =
            reader.lines().map(|line| Ok(serde_json::from_str(&line?)?)).collect::<Result<Vec<Message>>>()?;
        // A shortened file must not replace a longer chat on the next save.
        if messages.len() != header.messages {
            return Err("This chat file is damaged".into());
        }
        Ok((header, messages))
    }
    /// Writes a whole chat atomically. Without an ID it becomes a new chat.
    pub fn save_chat(&self, folder: &str, id: Option<u64>, header: &Header, messages: &[Message]) -> Result<u64> {
        let dir = self.chat_folder(folder, true)?.ok_or("Missing chat folder")?;
        let id = match id {
            Some(id) => id,
            None => {
                let mut id = header.used;
                while dir.join(file_name(id)).symlink_metadata().is_ok() {
                    id += 1;
                }
                id
            }
        };
        let mut bytes = serde_json::to_vec(header)?;
        bytes.push(b'\n');
        for message in messages {
            serde_json::to_writer(&mut bytes, message)?;
            bytes.push(b'\n');
        }
        self.replace_record(".siflux-chat.tmp", &dir.join(file_name(id)), &bytes)?;
        dir.sync()?;
        Ok(id)
    }
    pub fn pin_chat(&self, folder: &str, id: u64, pinned: bool) -> Result<()> {
        let (mut header, messages) = self.chat(folder, id)?;
        header.pinned = pinned;
        self.save_chat(folder, Some(id), &header, &messages)?;
        Ok(())
    }
    fn images_folder(&self, folder: &str, create: bool) -> Result<Option<Dir>> {
        let Some(chat_dir) = self.chat_folder(folder, create)? else { return Ok(None) };
        if create {
            return private_child(&chat_dir, "images").map(Some);
        }
        let path = chat_dir.join("images");
        match path.symlink_metadata() {
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e.into()),
            Ok(_) => open(&path).map(Some),
        }
    }

    /// Saves a content-addressed normalized image sidecar under `.siflux-chats/<folder>/images/<sha256>.<ext>`.
    pub fn save_chat_image(&self, folder: &str, attachment: &Attachment, bytes: &[u8]) -> Result<()> {
        let name = attachment.file_name().ok_or("Invalid image attachment metadata")?;
        if bytes.is_empty() || bytes.len() > MAX_ENCODED_BYTES {
            return Err("Image attachment size out of bounds".into());
        }
        let dir = self.images_folder(folder, true)?.ok_or("Missing chat images folder")?;
        let target = dir.join(&name);
        if target.symlink_metadata().is_ok() {
            return Ok(());
        }
        self.replace_record(".siflux-img.tmp", &target, bytes)?;
        dir.sync()?;
        Ok(())
    }

    /// Clones the pinned sketchbook directory handle for off-thread sidecar image loading.
    pub fn chat_image_root(&self) -> Result<Dir> {
        self.0.try_clone().map_err(Into::into)
    }

    /// Loads a normalized image sidecar without following symlinks.
    pub fn load_chat_image(&self, folder: &str, attachment: &Attachment) -> Result<Vec<u8>> {
        load_chat_image_from(&self.0, folder, attachment)
    }

    /// Copies referenced image sidecars from `from` to `to` (best-effort for missing files).
    pub fn copy_chat_images(&self, from: &str, to: &str, attachments: &[Attachment]) -> Result<()> {
        if from == to || attachments.is_empty() {
            return Ok(());
        }
        for att in attachments {
            if let Ok(bytes) = self.load_chat_image(from, att) {
                self.save_chat_image(to, att, &bytes)?;
            }
        }
        Ok(())
    }

    /// Deletes sidecar image files no longer referenced by any readable chat in `folder`
    /// (nor listed in `keep_hashes`). Skips deletion if any chat file is unreadable.
    pub fn gc_chat_images(&self, folder: &str, keep_hashes: &BTreeSet<String>) -> Result<()> {
        let Some(img_dir) = self.images_folder(folder, false)? else { return Ok(()) };
        let list = self.chats(folder)?;
        if list.unreadable > 0 {
            return Ok(());
        }
        let mut referenced: BTreeSet<String> = BTreeSet::new();
        for entry in &list.entries {
            let Ok((_, messages)) = self.chat(folder, entry.id) else {
                return Ok(());
            };
            for msg in messages {
                for att in msg.images {
                    if let Some(name) = att.file_name() {
                        referenced.insert(name);
                    }
                }
            }
        }
        for item in fs::read_dir(img_dir.path())? {
            let name = item?.file_name();
            let Some(name_str) = name.to_str() else { continue };
            let Some((hash, ext)) = name_str.rsplit_once('.') else { continue };
            if !Attachment::valid_hash(hash) || !matches!(ext, "png" | "jpg") {
                continue;
            }
            if !referenced.contains(name_str) && !keep_hashes.contains(hash) {
                let _ = fs::remove_file(img_dir.join(name_str));
            }
        }
        Ok(())
    }

    pub fn delete_chat(&self, folder: &str, id: u64) -> Result<()> {
        let Some(dir) = self.chat_folder(folder, false)? else { return Ok(()) };
        match fs::remove_file(dir.join(file_name(id))) {
            Err(e) if e.kind() != ErrorKind::NotFound => Err(e.into()),
            _ => Ok(()),
        }
    }
    /// Deletes the chats of projects that were never saved. Pinned ones stay.
    pub fn clear_unsaved_chats(&self) -> Result<()> {
        for old in self.chats(UNSAVED)?.entries.iter().filter(|e| !e.header.pinned) {
            self.delete_chat(UNSAVED, old.id)?;
        }
        let _ = self.gc_chat_images(UNSAVED, &BTreeSet::new());
        Ok(())
    }
    /// Removes the least recently used chats over the limit. Pinned and open chats stay.
    pub fn prune_chats(&self, folder: &str, current: Option<u64>, keep_hashes: &BTreeSet<String>) -> Result<()> {
        let list = self.chats(folder)?;
        let recent = list.entries.iter().filter(|e| !e.header.pinned);
        let mut deleted = false;
        for old in recent.skip(LIMIT).filter(|e| Some(e.id) != current) {
            self.delete_chat(folder, old.id)?;
            deleted = true;
        }
        if deleted {
            let _ = self.gc_chat_images(folder, keep_hashes);
        }
        Ok(())
    }
    /// Gives an unsaved project's own chats to its first saved folder. Returns the open chat's ID there.
    pub fn adopt_chats(
        &self,
        folder: &str,
        opened: u64,
        current: Option<u64>,
        keep_hashes: &BTreeSet<String>,
    ) -> Result<Option<u64>> {
        let mut moved = None;
        let mut any = false;
        for entry in self.chats(UNSAVED)?.entries.iter().filter(|e| e.header.opened == opened) {
            let (header, messages) = self.chat(UNSAVED, entry.id)?;
            let attachments: Vec<_> = messages.iter().flat_map(|m| m.images.iter().cloned()).collect();
            self.copy_chat_images(UNSAVED, folder, &attachments)?;
            // Same ID unless the folder already has it, for example from an earlier project.
            let taken = self
                .chat_folder(folder, false)?
                .is_some_and(|dir| dir.join(file_name(entry.id)).symlink_metadata().is_ok());
            let id = self.save_chat(folder, (!taken).then_some(entry.id), &header, &messages)?;
            self.delete_chat(UNSAVED, entry.id)?;
            any = true;
            if current == Some(entry.id) {
                moved = Some(id);
            }
        }
        if any {
            let _ = self.gc_chat_images(UNSAVED, keep_hashes);
        }
        self.prune_chats(folder, moved, keep_hashes)?;
        Ok(moved)
    }
}
