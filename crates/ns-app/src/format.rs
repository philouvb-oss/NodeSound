//! How values are written in the interface.

/// `1:05.2`, with hours when needed.
pub fn duration(seconds: f64) -> String {
    let tenths = (seconds * 10.0).round() as u64;
    let (hours, minutes) = (tenths / 36_000, tenths / 600 % 60);
    let seconds = (tenths % 600) as f64 / 10.0;
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:04.1}")
    } else {
        format!("{minutes}:{seconds:04.1}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_durations() {
        assert_eq!(duration(0.0), "0:00.0");
        assert_eq!(duration(65.25), "1:05.3");
        assert_eq!(duration(59.96), "1:00.0");
        assert_eq!(duration(3_725.0), "1:02:05.0");
    }
}
