use ::windows::Data::Xml::Dom::XmlDocument;
use ::windows::core::HSTRING;

use super::*;
use crate::platform::windows::registry::testing::{TestKey, string};

/// `toast_xml` as Windows reads it.
fn parsed(title: &str, body: &str) -> XmlDocument {
    let document = XmlDocument::new().unwrap();
    document
        .LoadXml(&HSTRING::from(toast_xml(title, body)))
        .unwrap();
    document
}

/// The title and body Windows finds in the toast.
fn texts(title: &str, body: &str) -> Vec<String> {
    let found = parsed(title, body)
        .GetElementsByTagName(&HSTRING::from("text"))
        .unwrap();
    (0..found.Length().unwrap())
        .map(|i| {
            found
                .Item(i)
                .unwrap()
                .InnerText()
                .unwrap()
                .to_string_lossy()
        })
        .collect()
}

#[test]
fn title_and_body_arrive_unchanged() {
    for (title, body) in [
        ("Config not reloaded", "line 288: unknown category"),
        ("<b>Bold</b> & \"quoted\"", "it's </text></toast> &amp; ]]>"),
        ("Games 🎮 – ünï", "first line\nsecond line"),
        ("", ""),
    ] {
        assert_eq!(texts(title, body), [title, body]);
    }
}

#[test]
fn characters_that_xml_cannot_hold_are_left_out() {
    assert_eq!(
        texts("a\0b\u{1b}c", "d\u{ffff}e\u{fffe}\tf"),
        ["abc", "de\tf"]
    );
}

#[test]
fn the_toast_makes_no_sound() {
    let audio = parsed("title", "body")
        .SelectSingleNode(&HSTRING::from("/toast/audio/@silent"))
        .unwrap();
    assert_eq!(audio.InnerText().unwrap(), "true");
}

#[test]
fn a_tag_makes_the_toast_replace_an_earlier_one() {
    for (tag, expected) in [(Some("start-day"), "start-day"), (None, "")] {
        let notification = Notification {
            title: "title".to_owned(),
            body: "body".to_owned(),
            on_click: ClickAction::OpenStartDay,
            tag,
        };
        assert_eq!(toast(&notification).unwrap().Tag().unwrap(), expected);
    }
}

#[test]
fn registering_stores_the_name_and_icon_and_can_be_repeated() {
    let key = TestKey::under(APP_IDS_KEY, "register");
    let app_id = key.0.rsplit('\\').next().unwrap();
    register_as(app_id, "Old name", Path::new(r"C:\old.png")).unwrap();
    let icon = r"C:\Users\Zoë\AppData\Roaming\LifeScheduler\icon.png";
    register_as(app_id, "LifeScheduler", Path::new(icon)).unwrap();
    let name = string(&key.0, "DisplayName");
    assert_eq!(name.as_deref(), Some("LifeScheduler"));
    assert_eq!(string(&key.0, "IconUri").as_deref(), Some(icon));
}
