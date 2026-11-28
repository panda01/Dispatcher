use std::time::Duration;

/// "40s", "2m", "1h 5m": the compact elapsed times used in the designs.
pub fn compact_duration(elapsed: Duration) -> String {
    let seconds = elapsed.as_secs();
    match seconds {
        0..60 => format!("{seconds}s"),
        60..3600 => format!("{}m", seconds / 60),
        _ => {
            let minutes = (seconds / 60) % 60;
            if minutes == 0 {
                format!("{}h", seconds / 3600)
            } else {
                format!("{}h {minutes}m", seconds / 3600)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_like_the_designs() {
        assert_eq!(compact_duration(Duration::from_secs(40)), "40s");
        assert_eq!(compact_duration(Duration::from_secs(150)), "2m");
        assert_eq!(compact_duration(Duration::from_secs(42 * 60)), "42m");
        assert_eq!(compact_duration(Duration::from_secs(3600)), "1h");
        assert_eq!(compact_duration(Duration::from_secs(3900)), "1h 5m");
    }
}
