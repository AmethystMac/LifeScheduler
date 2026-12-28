//! Windows toast notifications.

use std::path::Path;
use std::sync::Arc;

use ::windows::Data::Xml::Dom::XmlDocument;
use ::windows::Foundation::TypedEventHandler;
use ::windows::UI::Notifications::{
    ToastFailedEventArgs, ToastNotification, ToastNotificationManager,
};
use ::windows::core::HSTRING;
use anyhow::Context;
use tracing::warn;

use crate::platform::windows::registry;
use crate::platform::{ClickAction, Notification, Notifier};

/// Identifies the app to Windows, which keeps the user's notification settings under this name.
const APP_ID: &str = "LifeScheduler";
/// The name shown on notifications.
const DISPLAY_NAME: &str = "LifeScheduler";
/// Where Windows looks up the name and icon of an app.
const APP_IDS_KEY: &str = r"Software\Classes\AppUserModelId";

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
    let key = format!(r"{APP_IDS_KEY}\{app_id}");
    registry::set_string(&key, "DisplayName", &HSTRING::from(name))?;
    registry::set_string(&key, "IconUri", &HSTRING::from(icon))?;
    // Fully transparent; otherwise Windows puts a coloured square behind the icon.
    registry::set_string(&key, "IconBackgroundColor", &HSTRING::from("0"))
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
}
