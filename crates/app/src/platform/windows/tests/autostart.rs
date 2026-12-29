use super::*;
use crate::platform::windows::registry::testing::{TestKey, set_bytes, string};
use crate::platform::windows::registry::value;

const EXE: &str = r"C:\Users\Zoë\My apps\lifescheduler.exe";

/// Start-up lists of a test's own, with another program in them.
struct TestLists {
    _key: TestKey,
    autostart: WindowsAutostart,
}

impl TestLists {
    fn new(test: &str) -> Self {
        let key = TestKey::under("Software", test);
        let autostart = WindowsAutostart {
            exe: PathBuf::from(EXE),
            run_key: format!(r"{}\Run", key.0),
            approved_key: format!(r"{}\Approved", key.0),
            app_key: format!(r"{}\App", key.0),
        };
        let other = HSTRING::from("other.exe");
        registry::set_string(&autostart.run_key, "Other", &other).unwrap();
        set_bytes(&autostart.approved_key, "Other", &[3; 12]);
        Self {
            _key: key,
            autostart,
        }
    }

    fn entry(&self) -> Option<String> {
        string(&self.autostart.run_key, ENTRY)
    }

    /// What Task Manager does: the first byte says whether the program is on.
    fn set_in_task_manager(&self, first_byte: u8) {
        let mut bytes = [0; 12];
        bytes[0] = first_byte;
        set_bytes(&self.autostart.approved_key, ENTRY, &bytes);
    }

    fn assert_other_program_untouched(&self) {
        let other = string(&self.autostart.run_key, "Other");
        assert_eq!(other.as_deref(), Some("other.exe"));
        let approved = value(&self.autostart.approved_key, "Other").unwrap();
        assert_eq!(approved, Some(vec![3; 12]));
    }
}

#[test]
fn it_can_be_turned_on_and_off_again() {
    let lists = TestLists::new("autostart-on-off");
    assert!(!lists.autostart.is_enabled().unwrap());
    for on in [true, true, false, false, true] {
        lists.autostart.set(on).unwrap();
        assert_eq!(lists.autostart.is_enabled().unwrap(), on);
        assert_eq!(lists.entry().is_some(), on);
    }
    lists.assert_other_program_untouched();
}

#[test]
fn turning_it_on_or_off_is_remembered_as_a_choice() {
    for on in [true, false] {
        let lists = TestLists::new(&format!("autostart-was-set-{on}"));
        assert!(!lists.autostart.was_set().unwrap());
        lists.autostart.set(on).unwrap();
        assert!(lists.autostart.was_set().unwrap());
        lists.autostart.set(false).unwrap();
        assert!(lists.autostart.was_set().unwrap());
    }
}

#[test]
fn the_path_is_in_quotes_because_it_can_have_spaces() {
    let lists = TestLists::new("autostart-quotes");
    lists.autostart.set(true).unwrap();
    assert_eq!(lists.entry(), Some(format!("\"{EXE}\"")));
}

#[test]
fn an_entry_for_an_older_exe_counts_as_on_and_is_replaced() {
    let lists = TestLists::new("autostart-older");
    let older = HSTRING::from(r#""C:\old\lifescheduler.exe""#);
    registry::set_string(&lists.autostart.run_key, ENTRY, &older).unwrap();
    assert!(lists.autostart.is_enabled().unwrap());
    lists.autostart.set(true).unwrap();
    assert_eq!(lists.entry(), Some(format!("\"{EXE}\"")));
}

#[test]
fn switched_off_in_task_manager_is_off_until_it_is_turned_on_here() {
    let lists = TestLists::new("autostart-task-manager");
    lists.autostart.set(true).unwrap();
    for (first_byte, on) in [(2, true), (3, false), (6, true), (7, false)] {
        lists.set_in_task_manager(first_byte);
        let is_enabled = lists.autostart.is_enabled().unwrap();
        assert_eq!(is_enabled, on, "first byte {first_byte}");
    }
    lists.autostart.set(true).unwrap();
    assert!(lists.autostart.is_enabled().unwrap());
    lists.assert_other_program_untouched();
}

#[test]
fn switched_on_in_task_manager_is_still_off_without_an_entry() {
    let lists = TestLists::new("autostart-no-entry");
    lists.set_in_task_manager(2);
    assert!(!lists.autostart.is_enabled().unwrap());
}
