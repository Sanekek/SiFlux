//! The Credential Manager of Windows, which encrypts entries for the user's account.
use super::{Found, Outcome, Secret, Store, Trouble};
use std::{io, ptr, slice, sync::atomic::AtomicBool};
use windows_sys::Win32::{
    Foundation::{ERROR_NOT_FOUND, FILETIME, GetLastError},
    Security::Credentials::{
        CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC, CREDENTIALW, CredDeleteW, CredFree, CredReadW, CredWriteW,
    },
};
use zeroize::Zeroize;

const DAMAGED: &str = "The password store has no whole key.";

pub struct System;

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

fn target(account: &str) -> Vec<u16> {
    wide(&format!("SiFlux/{account}"))
}

/// Whether the call worked. An entry that does not exist is no error.
fn found(worked: i32) -> Outcome<bool> {
    if worked != 0 {
        return Ok(true);
    }
    // SAFETY: GetLastError only returns the error of the call before.
    match unsafe { GetLastError() } {
        ERROR_NOT_FOUND => Ok(false),
        code => {
            let error = io::Error::from_raw_os_error(code as i32);
            Err(Trouble::from(&*format!("The Windows Credential Manager reported an error. {error}")))
        }
    }
}

impl Store for System {
    fn check(&self, account: &str, stop: &AtomicBool) -> Outcome<Found> {
        // An entry that is damaged is there as well, and may have to go.
        let saved = self
            .read(account, stop)
            .map_or_else(|e| if e.text == DAMAGED { Ok(true) } else { Err(e) }, |key| Ok(key.is_some()))?;
        Ok(Found { saved, plain: false })
    }

    fn read(&self, account: &str, _: &AtomicBool) -> Outcome<Option<Secret>> {
        let mut entry = ptr::null_mut::<CREDENTIALW>();
        // It outlives GetLastError, because freeing memory may set another error.
        let target = target(account);
        // SAFETY: the name ends with a zero, and Windows sets `entry` when the call works.
        if !found(unsafe { CredReadW(target.as_ptr(), CRED_TYPE_GENERIC, 0, &mut entry) })? {
            return Ok(None);
        }
        // SAFETY: Windows owns the entry with a blob of this size until CredFree. Nothing uses it afterwards.
        let key = unsafe {
            let entry_ref = &*entry;
            let blob: &mut [u8] = if entry_ref.CredentialBlob.is_null() {
                &mut []
            } else {
                slice::from_raw_parts_mut(entry_ref.CredentialBlob, entry_ref.CredentialBlobSize as usize)
            };
            let key = std::str::from_utf8(blob).ok().and_then(|key| Secret::new(key).ok());
            blob.zeroize();
            CredFree(entry.cast());
            key
        };
        key.map(Some).ok_or(DAMAGED.into())
    }

    fn write(&self, account: &str, label: &str, key: &Secret, _: &AtomicBool) -> Outcome<bool> {
        let (mut target, mut label, mut user) = (target(account), wide(label), wide("API key"));
        let blob = key.expose().as_bytes();
        let entry = CREDENTIALW {
            Flags: 0,
            Type: CRED_TYPE_GENERIC,
            TargetName: target.as_mut_ptr(),
            Comment: label.as_mut_ptr(),
            LastWritten: FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 },
            CredentialBlobSize: blob.len() as u32,
            CredentialBlob: blob.as_ptr().cast_mut(),
            Persist: CRED_PERSIST_LOCAL_MACHINE,
            AttributeCount: 0,
            Attributes: ptr::null_mut(),
            TargetAlias: ptr::null_mut(),
            UserName: user.as_mut_ptr(),
        };
        // SAFETY: every pointer stays valid during the call, which only reads them.
        if found(unsafe { CredWriteW(&entry, 0) })? {
            Ok(false)
        } else {
            Err("Windows did not save the key.".into())
        }
    }

    fn delete(&self, account: &str, _: &AtomicBool) -> Outcome<()> {
        let target = target(account);
        // SAFETY: the name ends with a zero.
        found(unsafe { CredDeleteW(target.as_ptr(), CRED_TYPE_GENERIC, 0) }).map(|_| ())
    }
}
