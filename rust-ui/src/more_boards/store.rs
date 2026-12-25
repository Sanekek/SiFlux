//! Keeps lists of boards in the tool folder, and the links that the user trusts. Arduino signs its own list.
use super::list::List;
use crate::{
    Result,
    http::{Address, Host},
    libraries::catalog::{
        net::{self, Redirects, Transfer},
        signature,
    },
};
use embedded_lab::platform::{self, check_unlinked};
use ring::digest;
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{ErrorKind, Read, Write},
    path::{Path, PathBuf},
    sync::Arc,
};

const FOLDER: &str = "board-lists";
const ARDUINO: &str = "arduino.list";
const LINKS: &str = "links.json";
/// Where one goes that nobody can read.
const DAMAGED: &str = "links-damaged.json";
/// Stands for a link in what is installed from the list of Arduino.
pub const SIGNED: &str = "Arduino";
const INDEX: &str = "/packages/package_index.json";
/// The biggest list today has less than 2 MB.
const MAX_LIST: u64 = 32 << 20;
/// More than anyone adds, so that a damaged file cannot ask for more.
const MAX_LINKS: usize = 1000;

/// A list from a link of the user.
#[derive(Clone, Debug)]
pub struct Link {
    pub url: String,
    /// Whether the user allowed programs from it.
    pub trusted: bool,
    /// Nothing if the saved copy is gone.
    pub list: Option<Arc<List>>,
}

#[derive(Clone, Debug, Default)]
pub struct Lists {
    pub arduino: Option<Arc<List>>,
    /// When Arduino signed it, in Unix seconds.
    signed: u64,
    pub links: Vec<Link>,
}

#[derive(Serialize, Deserialize)]
struct SavedLink {
    url: String,
    trusted: bool,
}

/// The place of lists in the tool folder.
#[derive(Clone, Debug)]
pub struct Store(PathBuf);

impl Store {
    pub fn new(root: &Path) -> Self {
        Self(root.join(FOLDER))
    }

    fn read(&self, name: &str, limit: u64) -> Result<Option<Vec<u8>>> {
        let path = self.0.join(name);
        let mut bytes = vec![];
        match platform::open_file(&path) {
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
            file => check_unlinked(&path).and(file)?.take(limit + 1).read_to_end(&mut bytes)?,
        };
        if bytes.len() as u64 > limit { Err(format!("{name} is too big.").into()) } else { Ok(Some(bytes)) }
    }

    /// Replaces a file in one step.
    fn write(&self, name: &str, bytes: &[u8]) -> Result<()> {
        match platform::create_dir(&self.0) {
            Err(e) if e.kind() != ErrorKind::AlreadyExists => return Err(e.into()),
            _ => check_unlinked(&self.0)?,
        }
        // Another window can save at the same time.
        let new = self.0.join(format!(".{name}.{}", std::process::id()));
        let _ = fs::remove_file(&new);
        let written = platform::create_file(&new).and_then(|mut file| file.write_all(bytes));
        written.and_then(|()| fs::rename(&new, self.0.join(name))).inspect_err(|_| {
            let _ = fs::remove_file(&new);
        })?;
        Ok(())
    }

    fn name(url: &str) -> String {
        let sum = digest::digest(&digest::SHA256, url.as_bytes());
        let name: String = sum.as_ref()[..16].iter().map(|b| format!("{b:02x}")).collect();
        format!("{name}.json")
    }

    fn links(&self) -> Result<Vec<SavedLink>> {
        let Some(bytes) = self.read(LINKS, 4 << 20)? else { return Ok(vec![]) };
        let Ok(mut links) = serde_json::from_slice::<Vec<SavedLink>>(&bytes) else {
            // The user can open links again, and is asked again whether to trust them.
            fs::rename(self.0.join(LINKS), self.0.join(DAMAGED))?;
            return Ok(vec![]);
        };
        links.retain(|link| Address::parse(&link.url).is_some_and(|address| address.url() == link.url));
        links.truncate(MAX_LINKS);
        Ok(links)
    }

    /// Everything that was saved. A list that cannot be read has to come again.
    pub fn open(&self) -> Lists {
        self.open_signed_by(signature::ARDUINO)
    }

    fn open_signed_by(&self, key: &str) -> Lists {
        let arduino = self.read(ARDUINO, MAX_LIST).ok().flatten();
        let arduino = arduino.and_then(|bytes| {
            let (n, rest) = bytes.split_first_chunk::<4>()?;
            let (signature, index) = rest.split_at_checked(usize::try_from(u32::from_be_bytes(*n)).ok()?)?;
            signed(index.to_vec(), signature, key).ok()
        });
        let (arduino, signed) = arduino.map_or((None, 0), |(list, signed)| (Some(list.into()), signed));
        let links = self.links().unwrap_or_default().into_iter().map(|SavedLink { url, trusted }| {
            let bytes = self.read(&Self::name(&url), MAX_LIST).ok().flatten();
            let list = bytes.and_then(|bytes| List::read(&bytes).ok()).map(Arc::new);
            Link { url, trusted, list }
        });
        Lists { arduino, signed, links: links.collect() }
    }

    fn save_links(&self, change: impl FnOnce(&mut Vec<SavedLink>)) -> Result<()> {
        let mut links = self.links()?;
        change(&mut links);
        self.write(LINKS, &serde_json::to_vec_pretty(&links)?)
    }

    /// Get the list of Arduino, but never go back to an older one.
    pub fn fetch_arduino(&self, before: &Lists, transfer: &Transfer) -> Result<Lists> {
        self.fetch_from(net::HOST, signature::ARDUINO, before, transfer)
    }

    fn fetch_from(&self, host: Host, key: &str, before: &Lists, transfer: &Transfer) -> Result<Lists> {
        let attempt = || -> Result<_> {
            let path = format!("{INDEX}.sig");
            let signature = net::get(host, &path, Redirects::None, signature::LIMIT as u64, transfer)?;
            let index = net::get(host, INDEX, Redirects::None, MAX_LIST, transfer)?;
            let bytes = [&(signature.len() as u32).to_be_bytes(), &signature[..], &index[..]].concat();
            Ok((signed(index, &signature, key), bytes))
        };
        let (mut result, mut bytes) = attempt()?;
        // Arduino replaces the two files one after the other, so a mismatch can be a passing one.
        if result.is_err() {
            (result, bytes) = attempt()?;
        }
        let (list, signed) = result?;
        if signed < before.signed {
            return Err("Arduino’s server offered an older list. Kept the one you have.".into());
        }
        self.write(ARDUINO, &bytes)?;
        Ok(Lists { arduino: Some(list.into()), signed, links: before.links.clone() })
    }

    /// Get the list behind a link and keep both.
    pub fn fetch_link(&self, address: &Address, transfer: &Transfer) -> Result<Arc<List>> {
        let bytes = net::get(address.host(), &address.path, Redirects::Https, MAX_LIST, transfer)?;
        let (list, url) = (List::read(&bytes)?, address.url());
        self.write(&Self::name(&url), &bytes)?;
        self.save_links(|links| {
            if links.iter().all(|link| link.url != url) {
                links.push(SavedLink { url, trusted: false });
            }
        })?;
        Ok(list.into())
    }

    /// Whether programs from this list may run. Arduino answers for its own.
    pub fn trusts(&self, source: &str) -> Result<bool> {
        Ok(source == SIGNED || self.links()?.iter().any(|link| link.url == source && link.trusted))
    }

    pub fn trust(&self, url: &str) -> Result<()> {
        self.save_links(|links| links.iter_mut().filter(|l| l.url == url).for_each(|link| link.trusted = true))
    }

    /// Forget a link. Boards from it stay.
    pub fn forget(&self, url: &str) -> Result<()> {
        self.save_links(|links| links.retain(|link| link.url != url))?;
        match fs::remove_file(self.0.join(Self::name(url))) {
            Err(e) if e.kind() != ErrorKind::NotFound => Err(e.into()),
            _ => Ok(()),
        }
    }
}

fn signed(mut index: Vec<u8>, signature: &[u8], key: &str) -> Result<(List, u64)> {
    let signed = signature::verify(&mut index, signature, key)?;
    Ok((List::read(&index)?, signed))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        more_boards::tests::{Web, boards_txt, index, platform, tool},
        tests::Fixture,
    };

    const KEY: &str = include_str!("testdata/key.hex");
    const OLDER: [&[u8]; 2] = [include_bytes!("testdata/older.json"), include_bytes!("testdata/older.json.sig")];
    const NEWER: [&[u8]; 2] = [include_bytes!("testdata/newer.json"), include_bytes!("testdata/newer.json.sig")];

    fn version(lists: &Lists) -> Option<&str> {
        let offer = lists.arduino.as_ref()?.offer("maker", "avr")?;
        Some(&offer.newest().version)
    }

    #[test]
    fn the_list_of_arduino_has_to_be_signed_and_never_gets_older() {
        let (fixture, web) = (Fixture::new(), Web::new());
        let root = fixture.0.join("Tools µ");
        fs::create_dir(&root).unwrap();
        let store = Store::new(&root);
        let fetch = |before: &Lists, [list, signature]: [&[u8]; 2]| {
            web.put(&INDEX[1..], list);
            web.put(&format!("{}.sig", &INDEX[1..]), signature);
            store.fetch_from(Host::Loopback(web.port), KEY, before, &Transfer::default())
        };
        let none = Lists::default();
        for unsigned in [[NEWER[0], OLDER[1]], [NEWER[0], b""], [&index(vec![], vec![]), NEWER[1]]] {
            let error = fetch(&none, unsigned).unwrap_err().to_string();
            assert!(error.contains("not signed by Arduino"), "{error}");
        }
        assert!(!store.0.exists(), "nothing was kept");
        let older = fetch(&none, OLDER).unwrap();
        assert_eq!(version(&older), Some("1.0.0"));
        assert_eq!(version(&fetch(&older, NEWER).unwrap()), Some("2.0.0"));
        let saved = store.open_signed_by(KEY);
        assert_eq!(version(&saved), Some("2.0.0"));
        assert!(fetch(&saved, OLDER).unwrap_err().to_string().contains("older list"));
        assert_eq!(version(&store.open_signed_by(KEY)), Some("2.0.0"));

        // What was saved is checked again.
        assert_eq!(version(&store.open()), None);
        let saved = fs::read(store.0.join(ARDUINO)).unwrap();
        for bad in [&saved[..saved.len() - 1], &saved[..2], &[0xff; 9], b""] {
            fs::write(store.0.join(ARDUINO), bad).unwrap();
            assert_eq!(version(&store.open_signed_by(KEY)), None);
        }
    }

    #[test]
    fn only_links_that_the_user_allowed_are_trusted() {
        let (fixture, web) = (Fixture::new(), Web::new());
        let store = Store::new(&fixture.0);
        web.put("a", &index(vec![platform(&web, "1.0.0", &["Rover"])], vec![tool(&web)]));
        web.put("no-list", boards_txt(&["Rover"]).as_bytes());
        web.put("plain", b"https://127.0.0.1:1/x");
        let fetch = |path: &str| store.fetch_link(&Address::parse(&web.url(path)).unwrap(), &Transfer::default());
        assert!(fetch("no-list").is_err() && fetch("plain").is_err() && fetch("missing").is_err());
        assert!(store.open().links.is_empty());
        let url = web.url("a");
        fetch("a").unwrap();
        assert!(store.trusts(SIGNED).unwrap() && !store.trusts(&url).unwrap() && !store.trusts("").unwrap());
        store.trust(&url).unwrap();
        // A new copy of the list keeps the answer.
        fetch("a").unwrap();
        let links = store.open().links;
        assert!(links.len() == 1 && links[0].trusted && links[0].list.is_some());
        assert!(!store.trusts(&web.url("b")).unwrap());

        // A damaged list has to come again, and a damaged answer is none.
        fs::write(store.0.join(Store::name(&url)), "{").unwrap();
        assert!(store.open().links[0].list.is_none());
        let mut links = store.links().unwrap();
        links[0].url = "http://example.com/a".into();
        fs::write(store.0.join(LINKS), serde_json::to_vec(&links).unwrap()).unwrap();
        assert!(store.open().links.is_empty() && !store.trusts("http://example.com/a").unwrap());
        fs::write(store.0.join(LINKS), "[{").unwrap();
        assert!(!store.trusts(&url).unwrap() && store.open().links.is_empty());
        assert_eq!(fs::read(store.0.join(DAMAGED)).unwrap(), b"[{");
        fetch("a").unwrap();
        assert!(!store.trusts(&url).unwrap() && store.open().links.len() == 1);
    }

    #[test]
    #[cfg(unix)]
    fn lists_are_not_read_or_written_through_links() {
        let fixture = Fixture::new();
        let (root, other) = (fixture.0.join("tools"), fixture.0.join("other"));
        fs::create_dir(&root).unwrap();
        fs::create_dir(&other).unwrap();
        std::os::unix::fs::symlink(&other, root.join(FOLDER)).unwrap();
        fs::write(other.join(LINKS), r#"[{"url":"https://example.com/a","trusted":true}]"#).unwrap();
        let store = Store::new(&root);
        assert!(store.open().links.is_empty() && store.trusts("https://example.com/a").is_err());
        assert!(store.write(LINKS, b"[]").is_err());
        assert_ne!(fs::read(other.join(LINKS)).unwrap(), b"[]");
    }
}
