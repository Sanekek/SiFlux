//! API keys the user enters for direct provider access. Keys stay in memory
//! for the session unless the user asks to remember one; remembered keys are
//! kept unencrypted in the private sketchbook with mode 0600. Keys are never
//! written to preferences, prompts, logs or error messages.
use crate::{Result, assistant::provider::Provider, project::store::Book};
use std::collections::{BTreeMap, BTreeSet};
use zeroize::Zeroizing;

#[derive(Clone)]
pub struct Secret(Zeroizing<String>);

impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Secret(..)")
    }
}

impl Secret {
    pub fn new(text: &str) -> Result<Self> {
        let text = text.trim();
        if !(8..=512).contains(&text.len()) || !text.bytes().all(|c| c.is_ascii_graphic()) {
            return Err("Paste the whole key: 8–512 visible ASCII characters without spaces.".into());
        }
        Ok(Self(Zeroizing::new(text.to_owned())))
    }

    pub fn expose(&self) -> &str {
        &self.0
    }
}

#[derive(Default)]
pub struct Keys {
    session: BTreeMap<&'static str, Secret>,
    remembered: BTreeSet<&'static str>,
}

impl Keys {
    pub fn get(&self, provider: Provider) -> Option<&Secret> {
        self.session.get(provider.id())
    }

    pub fn remembered(&self, provider: Provider) -> bool {
        self.remembered.contains(provider.id())
    }

    /// Restores remembered keys. Unknown providers and invalid entries are ignored.
    pub fn load(&mut self, book: &Book) -> Result<()> {
        for (id, key) in book.api_keys()? {
            if let Some(provider) = Provider::from_id(&id).filter(|p| p.needs_key())
                && let Ok(secret) = Secret::new(&key)
            {
                self.session.insert(provider.id(), secret);
                self.remembered.insert(provider.id());
            }
        }
        Ok(())
    }

    fn persist(&self, book: &Book) -> Result<()> {
        let saved = self
            .remembered
            .iter()
            .filter_map(|id| Some((*id, self.session.get(id)?.expose())))
            .collect::<BTreeMap<_, _>>();
        book.save_api_keys(&saved)
    }

    /// Stores a key for this session, and on disk when `remember` is set.
    /// A failed write leaves the previous state unchanged.
    pub fn set(&mut self, provider: Provider, secret: Secret, remember: bool, book: &Book) -> Result<()> {
        let previous = (self.session.insert(provider.id(), secret), self.remembered.contains(provider.id()));
        if remember {
            self.remembered.insert(provider.id());
        } else {
            self.remembered.remove(provider.id());
        }
        if (remember || previous.1)
            && let Err(e) = self.persist(book)
        {
            match previous.0 {
                Some(old) => self.session.insert(provider.id(), old),
                None => self.session.remove(provider.id()),
            };
            if previous.1 {
                self.remembered.insert(provider.id());
            } else {
                self.remembered.remove(provider.id());
            }
            return Err(e);
        }
        Ok(())
    }

    pub fn remove(&mut self, provider: Provider, book: &Book) -> Result<()> {
        if self.remembered.remove(provider.id()) {
            self.persist(book)?;
        }
        self.session.remove(provider.id());
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn secrets_are_validated_and_redacted() {
        let secret = Secret::new("  sk-ant-api03-abcdef \n").unwrap();
        assert_eq!(secret.expose(), "sk-ant-api03-abcdef");
        assert_eq!(format!("{secret:?}"), "Secret(..)");
        for bad in ["short", "has space inside", "line\r\nbreak-in-key", "ключ-ключ-ключ", &"x".repeat(513)]
        {
            assert!(Secret::new(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn only_remembered_keys_reach_the_private_book() {
        let dir = crate::tests::Fixture::new();
        let book = dir.book();
        let path = dir.root().join(".rust-api-keys.json");
        let mut keys = Keys::default();
        keys.set(Provider::OpenAi, Secret::new("session-only-key").unwrap(), false, &book).unwrap();
        assert!(!path.exists());
        keys.set(Provider::Anthropic, Secret::new("remembered-key").unwrap(), true, &book).unwrap();
        assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        let saved = std::fs::read_to_string(&path).unwrap();
        assert!(saved.contains("remembered-key") && !saved.contains("session-only-key"), "{saved}");
        let mut restored = Keys::default();
        restored.load(&book).unwrap();
        assert_eq!(restored.get(Provider::Anthropic).unwrap().expose(), "remembered-key");
        assert!(restored.remembered(Provider::Anthropic) && restored.get(Provider::OpenAi).is_none());
        // Forgetting on disk keeps the session key; removing clears both.
        keys.set(Provider::Anthropic, Secret::new("remembered-key").unwrap(), false, &book).unwrap();
        assert!(!path.exists() && keys.get(Provider::Anthropic).is_some());
        keys.set(Provider::OpenRouter, Secret::new("router-key-1").unwrap(), true, &book).unwrap();
        keys.remove(Provider::OpenRouter, &book).unwrap();
        assert!(!path.exists() && keys.get(Provider::OpenRouter).is_none());
        // Local backends never take keys, and unknown entries are skipped.
        std::fs::write(&path, r#"{"ollama":"local-key-1","unknown":"other-key-1","openai":"bad key"}"#).unwrap();
        let mut restored = Keys::default();
        restored.load(&book).unwrap();
        assert!(Provider::ALL.iter().all(|p| restored.get(*p).is_none()));
    }
}
