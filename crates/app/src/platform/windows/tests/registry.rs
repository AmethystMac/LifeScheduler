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
