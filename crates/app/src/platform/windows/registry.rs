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
pub mod testing {
    use ::windows::Win32::System::Registry::{REG_BINARY, RegDeleteTreeW};

    use super::*;

    /// A key of a test's own, removed again afterwards with everything under it.
    pub struct TestKey(pub String);

    impl TestKey {
        /// A key under `parent` that no other test and no real program uses.
        pub fn under(parent: &str, test: &str) -> Self {
            let id = std::process::id();
            Self(format!(r"{parent}\LifeScheduler.Test.{test}.{id}"))
        }
    }

    impl Drop for TestKey {
        fn drop(&mut self) {
            // SAFETY: deletes only this test's own key; the name outlives the call.
            let _ = unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, &HSTRING::from(&self.0)) };
        }
    }

    /// The text stored as the value `name` of `key`.
    pub fn string(key: &str, name: &str) -> Option<String> {
        let units: Vec<u16> = value(key, name)
            .unwrap()?
            .as_chunks()
            .0
            .iter()
            .map(|pair| u16::from_le_bytes(*pair))
            .collect();
        let (zero, text) = units.split_last().unwrap();
        assert_eq!(*zero, 0, "the closing zero is missing");
        Some(String::from_utf16(text).unwrap())
    }

    pub fn set_bytes(key: &str, name: &str, bytes: &[u8]) {
        // SAFETY: `bytes` is readable for its length; everything outlives the call.
        unsafe {
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                &HSTRING::from(key),
                &HSTRING::from(name),
                REG_BINARY.0,
                Some(bytes.as_ptr().cast()),
                bytes.len() as u32,
            )
        }
        .ok()
        .unwrap();
    }
}

#[cfg(test)]
mod tests {
    use super::testing::{TestKey, set_bytes, string};
    use super::*;

    #[test]
    fn a_stored_text_is_read_back_the_same() {
        let key = TestKey::under("Software", "text");
        for text in ["C:\\Zoë\\🎮.exe", "", &"long ".repeat(500)] {
            set_string(&key.0, "value", &HSTRING::from(text)).unwrap();
            assert_eq!(string(&key.0, "value").as_deref(), Some(text));
        }
    }

    #[test]
    fn bytes_are_read_as_they_are() {
        let key = TestKey::under("Software", "bytes");
        set_bytes(&key.0, "value", &[3, 0, 255]);
        assert_eq!(value(&key.0, "value").unwrap(), Some(vec![3, 0, 255]));
    }

    #[test]
    fn a_missing_value_or_key_is_none_and_deleting_it_is_fine() {
        let key = TestKey::under("Software", "missing");
        assert_eq!(value(&key.0, "value").unwrap(), None);
        delete_value(&key.0, "value").unwrap();
        set_string(&key.0, "other", &HSTRING::from("x")).unwrap();
        assert_eq!(value(&key.0, "value").unwrap(), None);
        delete_value(&key.0, "value").unwrap();
    }

    #[test]
    fn deleting_a_value_leaves_the_others() {
        let key = TestKey::under("Software", "delete");
        for name in ["one", "two"] {
            set_string(&key.0, name, &HSTRING::from(name)).unwrap();
        }
        delete_value(&key.0, "one").unwrap();
        assert_eq!(string(&key.0, "one"), None);
        assert_eq!(string(&key.0, "two").as_deref(), Some("two"));
    }
}
