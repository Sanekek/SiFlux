//! The user's Keychain on macOS.
use super::{Found, Outcome, Secret, Store, Trouble};
use security_framework::{
    base::Error,
    item::{ItemClass, ItemSearchOptions},
    passwords::{delete_generic_password, get_generic_password, set_generic_password},
};
use std::sync::atomic::AtomicBool;
use zeroize::Zeroizing;

const SERVICE: &str = "SiFlux";
/// errSecItemNotFound
const NOT_FOUND: i32 = -25300;

pub struct System;

/// An entry that does not exist is no error.
fn found<T>(result: Result<T, Error>) -> Outcome<Option<T>> {
    match result {
        Ok(value) => Ok(Some(value)),
        Err(e) if e.code() == NOT_FOUND => Ok(None),
        Err(e) => Err(Trouble::from(&*format!("The macOS Keychain reported an error. {e}"))),
    }
}

impl Store for System {
    fn check(&self, account: &str, _: &AtomicBool) -> Outcome<Found> {
        // Without the key itself, so that macOS asks nobody for permission.
        let mut search = ItemSearchOptions::new();
        search.class(ItemClass::generic_password()).service(SERVICE).account(account).load_attributes(true);
        let saved = found(search.search())?.is_some_and(|entries| !entries.is_empty());
        Ok(Found { saved, plain: false })
    }

    fn read(&self, account: &str, _: &AtomicBool) -> Outcome<Option<Secret>> {
        let Some(key) = found(get_generic_password(SERVICE, account))?.map(Zeroizing::new) else {
            return Ok(None);
        };
        let key = std::str::from_utf8(&key).ok().and_then(|key| Secret::new(key).ok());
        key.map(Some).ok_or_else(|| "The password store has no whole key.".into())
    }

    fn write(&self, account: &str, _: &str, key: &Secret, _: &AtomicBool) -> Outcome<bool> {
        let saved = found(set_generic_password(SERVICE, account, key.expose().as_bytes()))?;
        saved.map(|()| false).ok_or_else(|| "The macOS Keychain did not save the key.".into())
    }

    fn delete(&self, account: &str, _: &AtomicBool) -> Outcome<()> {
        found(delete_generic_password(SERVICE, account)).map(|_| ())
    }
}
