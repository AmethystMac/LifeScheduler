//! Windows toast notifications.

use std::path::Path;
use std::sync::Arc;

use ::windows::Data::Xml::Dom::XmlDocument;
use ::windows::Foundation::TypedEventHandler;
use ::windows::UI::Notifications::{
    ToastFailedEventArgs, ToastNotification, ToastNotificationManager,
};
use ::windows::Win32::System::Registry::{HKEY_CURRENT_USER, REG_SZ, RegSetKeyValueW};
use ::windows::core::HSTRING;
use anyhow::Context;
use tracing::warn;

use crate::platform::{ClickAction, Notification, Notifier};

/// Identifies the app to Windows, which keeps the user's notification settings under this name.
const APP_ID: &str = "LifeScheduler";
/// The name shown on notifications.
const DISPLAY_NAME: &str = "LifeScheduler";

/// Shows notifications as Windows toasts.
#[derive(Clone)]
pub struct WindowsNotifier {
    on_click: Arc<dyn Fn(ClickAction) + Send + Sync>,
}

impl WindowsNotifier {
    /// `on_click` runs on a Windows thread each time a notification is clicked.
    pub fn new(on_click: impl Fn(ClickAction) + Send + Sync + 'static) -> Self {
        Self {
            on_click: Arc::new(on_click),
        }
    }

    fn show_toast(&self, notification: &Notification) -> ::windows::core::Result<()> {
        let toast = toast(notification)?;

        let on_click = Arc::clone(&self.on_click);
        let action = notification.on_click;
        toast.Activated(&TypedEventHandler::new(move |_, _| {
            on_click(action);
            Ok(())
        }))?;
        // Showing succeeds even if Windows then refuses, for example because the user turned
        // the app's notifications off. The reason only arrives here.
        toast.Failed(&TypedEventHandler::<_, ToastFailedEventArgs>::new(
            |_, args| {
                let reason = args.ok()?.ErrorCode()?.message();
                warn!("Windows did not show a notification: {reason}");
                Ok(())
            },
        ))?;

        ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(APP_ID))?.Show(&toast)
    }
}

impl Notifier for WindowsNotifier {
    fn show(&self, notification: &Notification) -> anyhow::Result<()> {
        self.show_toast(notification)
            .context("handing a toast to Windows")
    }
}

/// Tells Windows the app's name and icon. Without an installer, notifications have neither until
/// this is done. Safe to repeat on every start.
pub fn register(icon: &Path) -> ::windows::core::Result<()> {
    register_as(APP_ID, DISPLAY_NAME, icon)
}

fn register_as(app_id: &str, name: &str, icon: &Path) -> ::windows::core::Result<()> {
    let key = HSTRING::from(format!(r"Software\Classes\AppUserModelId\{app_id}"));
    for (value, data) in [
        ("DisplayName", HSTRING::from(name)),
        ("IconUri", HSTRING::from(icon)),
        // Fully transparent; otherwise Windows puts a coloured square behind the icon.
        ("IconBackgroundColor", HSTRING::from("0")),
    ] {
        // The registry wants the size in bytes, including the closing zero.
        let bytes = (data.len() + 1) * size_of::<u16>();
        // SAFETY: an HSTRING points at `len` UTF-16 units followed by a zero, so `bytes` bytes
        // are readable; all strings outlive the call.
        unsafe {
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                &key,
                &HSTRING::from(value),
                REG_SZ.0,
                Some(data.as_ptr().cast()),
                bytes as u32,
            )
        }
        .ok()?;
    }
    Ok(())
}

/// The toast for `notification`, not shown yet and without its click.
fn toast(notification: &Notification) -> ::windows::core::Result<ToastNotification> {
    let document = XmlDocument::new()?;
    document.LoadXml(&HSTRING::from(toast_xml(
        &notification.title,
        &notification.body,
    )))?;
    let toast = ToastNotification::CreateToastNotification(&document)?;
    if let Some(tag) = notification.tag {
        toast.SetTag(&HSTRING::from(tag))?;
    }
    Ok(toast)
}

/// The toast as Windows wants it: a title, a line of text and no sound.
fn toast_xml(title: &str, body: &str) -> String {
    format!(
        "<toast><visual><binding template=\"ToastGeneric\"><text>{}</text><text>{}</text>\
         </binding></visual><audio silent=\"true\"/></toast>",
        escape(title),
        escape(body)
    )
}

/// `text` for use between two XML tags. Characters XML can't hold at all are left out.
fn escape(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '\t' | '\n' | '\r' => escaped.push(c),
            '\0'..='\u{1f}' | '\u{fffe}' | '\u{ffff}' => {}
            _ => escaped.push(c),
        }
    }
    escaped
}

#[cfg(test)]
mod tests {
    use ::windows::Data::Xml::Dom::XmlDocument;
    use ::windows::Win32::System::Registry::{
        HKEY_CURRENT_USER, RRF_RT_REG_SZ, RegDeleteTreeW, RegGetValueW,
    };
    use ::windows::core::HSTRING;

    use super::*;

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

    /// A registration under a name of its own, removed again afterwards.
    struct TestApp(String);

    impl TestApp {
        fn new(test: &str) -> Self {
            Self(format!("LifeScheduler.Test.{test}.{}", std::process::id()))
        }

        fn key(&self) -> HSTRING {
            HSTRING::from(format!(r"Software\Classes\AppUserModelId\{}", self.0))
        }

        fn value(&self, name: &str) -> String {
            let mut buffer = [0u16; 512];
            let mut bytes = size_of_val(&buffer) as u32;
            // SAFETY: `buffer` is writable for `bytes` bytes, and both outlive the call.
            unsafe {
                RegGetValueW(
                    HKEY_CURRENT_USER,
                    &self.key(),
                    &HSTRING::from(name),
                    RRF_RT_REG_SZ,
                    None,
                    Some(buffer.as_mut_ptr().cast()),
                    Some(&mut bytes),
                )
            }
            .ok()
            .unwrap();
            // The size includes the closing zero.
            String::from_utf16(&buffer[..bytes as usize / 2 - 1]).unwrap()
        }
    }

    impl Drop for TestApp {
        fn drop(&mut self) {
            // SAFETY: deletes only this test's own key; the name outlives the call.
            let _ = unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, &self.key()) };
        }
    }

    #[test]
    fn registering_stores_the_name_and_icon_and_can_be_repeated() {
        let app = TestApp::new("register");
        register_as(&app.0, "Old name", Path::new(r"C:\old.png")).unwrap();
        let icon = r"C:\Users\Zoë\AppData\Roaming\LifeScheduler\icon.png";
        register_as(&app.0, "LifeScheduler", Path::new(icon)).unwrap();
        assert_eq!(app.value("DisplayName"), "LifeScheduler");
        assert_eq!(app.value("IconUri"), icon);
    }
}
