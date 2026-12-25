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

/// `1:05`, with hours when needed and some decimals.
pub fn clock(seconds: f64, decimals: usize) -> String {
    let unit = 10u64.pow(decimals as u32);
    let units = (seconds * unit as f64).round() as u64;
    let (whole, part) = (units / unit, units % unit);
    let (hours, minutes, seconds) = (whole / 3600, whole / 60 % 60, whole % 60);
    let mut text = if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes}:{seconds:02}")
    };
    if decimals > 0 {
        text += &format!(".{part:0decimals$}");
    }
    text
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
        assert_eq!(clock(65.0, 0), "1:05");
        assert_eq!(clock(3_725.05, 2), "1:02:05.05");
        assert_eq!(clock(59.96, 1), "1:00.0");
    }
}
