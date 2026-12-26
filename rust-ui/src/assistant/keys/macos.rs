//! The user's Keychain on macOS.
use super::{Secret, Store};
use security_framework::{
    base::Error,
    passwords::{delete_generic_password, get_generic_password, set_generic_password},
};
use std::sync::atomic::AtomicBool;
use zeroize::Zeroizing;

const SERVICE: &str = "SiFlux";
/// errSecItemNotFound
const NOT_FOUND: i32 = -25300;

pub struct System;

/// An entry that does not exist is no error.
fn found<T>(result: Result<T, Error>) -> Result<Option<T>, String> {
    match result {
        Ok(value) => Ok(Some(value)),
        Err(e) if e.code() == NOT_FOUND => Ok(None),
        Err(e) => Err(format!("The macOS Keychain reported an error. {e}")),
    }
}

impl Store for System {
    fn check(&self, _: &AtomicBool) -> Result<(), String> {
        Ok(())
    }

    fn read(&self, account: &str, _: &AtomicBool) -> Result<Option<Secret>, String> {
        let Some(key) = found(get_generic_password(SERVICE, account))?.map(Zeroizing::new) else {
            return Ok(None);
        };
        let key = std::str::from_utf8(&key).ok().and_then(|key| Secret::new(key).ok());
        key.map(Some).ok_or_else(|| "The password store has no whole key.".into())
    }

    fn write(&self, account: &str, _: &str, key: &Secret, _: &AtomicBool) -> Result<(), String> {
        let saved = found(set_generic_password(SERVICE, account, key.expose().as_bytes()))?;
        saved.ok_or_else(|| "The macOS Keychain did not save the key.".into())
    }

    fn delete(&self, account: &str, _: &AtomicBool) -> Result<(), String> {
        found(delete_generic_password(SERVICE, account)).map(|_| ())
    }
}
