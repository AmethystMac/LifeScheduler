//! Values under `HKEY_CURRENT_USER` in the registry.

use ::windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND, WIN32_ERROR};
use ::windows::Win32::System::Registry::{
    HKEY_CURRENT_USER, REG_SZ, RRF_RT_ANY, RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW,
};
use ::windows::core::{HSTRING, Result};

/// Stores `text` as the value `name` of `key`, which is created if it doesn't exist.
pub fn set_string(key: &str, name: &str, text: &HSTRING) -> Result<()> {
    // The registry wants the size in bytes, including the closing zero.
    let bytes = (text.len() + 1) * size_of::<u16>();
    // SAFETY: an HSTRING points at `len` UTF-16 units followed by a zero, so `bytes` bytes are
    // readable; all strings outlive the call.
    unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            &HSTRING::from(key),
            &HSTRING::from(name),
            REG_SZ.0,
            Some(text.as_ptr().cast()),
            bytes as u32,
        )
    }
    .ok()
}

/// The raw contents of the value `name` of `key`, or `None` if there is no such value or key.
pub fn value(key: &str, name: &str) -> Result<Option<Vec<u8>>> {
    let (key, name) = (HSTRING::from(key), HSTRING::from(name));
    let mut size = 0;
    // SAFETY: without a buffer, only the size is written; everything outlives the call.
    let found = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            &key,
            &name,
            RRF_RT_ANY,
            None,
            None,
            Some(&mut size),
        )
    };
    if is_missing(found) {
        return Ok(None);
    }
    found.ok()?;
    let mut bytes = vec![0; size as usize];
    // SAFETY: `bytes` is writable for `size` bytes, and everything outlives the call.
    unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            &key,
            &name,
            RRF_RT_ANY,
            None,
            Some(bytes.as_mut_ptr().cast()),
            Some(&mut size),
        )
    }
    .ok()?;
    // The size asked for first can be larger than what is really there.
    bytes.truncate(size as usize);
    Ok(Some(bytes))
}

/// Removes the value `name` of `key`. Does nothing if it isn't there.
pub fn delete_value(key: &str, name: &str) -> Result<()> {
    // SAFETY: both strings outlive the call.
    let deleted =
        unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, &HSTRING::from(key), &HSTRING::from(name)) };
    if is_missing(deleted) {
        return Ok(());
    }
    deleted.ok()
}

fn is_missing(result: WIN32_ERROR) -> bool {
    result == ERROR_FILE_NOT_FOUND || result == ERROR_PATH_NOT_FOUND
}

/// Helpers for tests that use the real registry.
#[cfg(test)]
#[path = "tests/registry_helpers.rs"]
pub mod testing;

#[cfg(test)]
#[path = "tests/registry.rs"]
mod tests;
