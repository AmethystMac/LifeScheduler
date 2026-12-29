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
