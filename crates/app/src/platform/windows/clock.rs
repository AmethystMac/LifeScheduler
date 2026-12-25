//! The local wall clock, for human-readable times.

use ::windows::Win32::System::SystemInformation::GetLocalTime;

/// The local time of day as `HH:MM:SS`.
pub fn local_time_of_day() -> String {
    // SAFETY: GetLocalTime has no preconditions.
    let t = unsafe { GetLocalTime() };
    format!("{:02}:{:02}:{:02}", t.wHour, t.wMinute, t.wSecond)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn time_of_day_is_hh_mm_ss() {
        let time = local_time_of_day();
        let parts: Vec<&str> = time.split(':').collect();
        assert_eq!(parts.len(), 3, "{time}");
        assert!(parts.iter().all(|p| p.len() == 2), "{time}");
        assert!(parts[0].parse::<u8>().unwrap() < 24, "{time}");
    }
}
