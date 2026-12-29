use super::*;

#[test]
fn time_of_day_is_hh_mm_ss() {
    let time = local_time_of_day();
    let parts: Vec<&str> = time.split(':').collect();
    assert_eq!(parts.len(), 3, "{time}");
    assert!(parts.iter().all(|p| p.len() == 2), "{time}");
    assert!(parts[0].parse::<u8>().unwrap() < 24, "{time}");
}
