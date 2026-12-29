use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use super::*;

// Each test uses its own names so tests running in parallel don't see each other.
fn unique(page: &str) -> String {
    format!("Test.{page}.{}", std::process::id())
}

#[test]
fn the_listener_hears_which_page_was_asked_for() {
    let names = ["one", "two", "three"].map(unique);
    let signals = PageSignals::listen(&names.each_ref().map(String::as_str)).unwrap();
    let (heard, hears) = mpsc::channel();
    thread::spawn(move || {
        while let Ok(page) = signals.wait() {
            if heard.send(page).is_err() {
                break;
            }
        }
    });
    for page in [1, 0, 2, 2] {
        assert!(send(&names[page]));
        let heard = hears.recv_timeout(Duration::from_secs(5));
        assert_eq!(heard, Ok(page));
    }
}

#[test]
fn a_page_asked_for_before_the_wait_is_not_lost() {
    let name = unique("early");
    let signals = PageSignals::listen(&[&name]).unwrap();
    assert!(send(&name));
    assert_eq!(signals.wait().unwrap(), 0);
}

#[test]
fn nobody_is_reached_when_nobody_listens() {
    let name = unique("nobody");
    assert!(!send(&name));
    drop(PageSignals::listen(&[&name]).unwrap());
    assert!(!send(&name));
}
