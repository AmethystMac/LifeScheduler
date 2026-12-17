use lifescheduler_core::time::ClockTime;

#[test]
fn parses_valid_hhmm() {
    assert_eq!(ClockTime::parse("00:00").unwrap().minutes(), 0);
    assert_eq!(ClockTime::parse("04:00").unwrap().minutes(), 240);
    assert_eq!(ClockTime::parse("23:59").unwrap().minutes(), 23 * 60 + 59);
}

#[test]
fn rejects_malformed_hhmm() {
    for bad in [
        "24:00", "12:60", "9:00", "09:5", "0900", "ab:cd", "", "09:00 ", "-1:00",
    ] {
        assert!(
            ClockTime::parse(bad).is_none(),
            "{bad:?} should be rejected"
        );
    }
}

#[test]
fn displays_as_hhmm() {
    assert_eq!(ClockTime::parse("07:05").unwrap().to_string(), "07:05");
}

#[test]
fn minutes_into_logical_day_counts_from_the_boundary() {
    let boundary = ClockTime::parse("04:00").unwrap();
    let at = |s: &str| ClockTime::parse(s).unwrap().minutes_into_day(boundary);
    assert_eq!(at("04:00"), 0);
    assert_eq!(at("18:30"), 14 * 60 + 30);
    // Times after midnight but before the boundary belong to the end of the same logical day.
    assert_eq!(at("00:00"), 20 * 60);
    assert_eq!(at("03:59"), 24 * 60 - 1);
}
