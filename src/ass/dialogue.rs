//! Timestamp helpers for `H:MM:SS.CC` values used by `Start` / `End`.

/// Parse an ASS timestamp into centiseconds.
///
/// Accepts `H:MM:SS.CC`, `HH:MM:SS.CC` and tolerates 0-3 fractional digits.
/// Returns `None` when the value is not a timestamp.
pub fn parse_timestamp(value: &str) -> Option<u64> {
    let value = value.trim();
    let (hms, frac) = match value.split_once('.') {
        Some((hms, frac)) => (hms, frac),
        None => (value, ""),
    };
    let mut parts = hms.split(':');
    let hours: u64 = parts.next()?.trim().parse().ok()?;
    let minutes: u64 = parts.next()?.trim().parse().ok()?;
    let seconds: u64 = parts.next()?.trim().parse().ok()?;
    if parts.next().is_some() {
        return None;
    }
    if minutes >= 60 || seconds >= 60 {
        return None;
    }

    let frac = frac.trim();
    let centis = if frac.is_empty() {
        0
    } else {
        if !frac.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let mut scaled = String::with_capacity(2);
        scaled.push_str(&frac[..frac.len().min(2)]);
        while scaled.len() < 2 {
            scaled.push('0');
        }
        scaled.parse().ok()?
    };

    Some(((hours * 3600 + minutes * 60 + seconds) * 100) + centis)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_standard_timestamp() {
        assert_eq!(parse_timestamp("0:00:01.50"), Some(150));
        assert_eq!(parse_timestamp("1:02:03.04"), Some(372_304));
    }

    #[test]
    fn parses_without_fraction() {
        assert_eq!(parse_timestamp("0:00:02"), Some(200));
    }

    #[test]
    fn pads_short_fraction() {
        assert_eq!(parse_timestamp("0:00:01.5"), Some(150));
        assert_eq!(parse_timestamp("0:00:01.005"), Some(100));
    }

    #[test]
    fn rejects_garbage() {
        assert_eq!(parse_timestamp("nonsense"), None);
        assert_eq!(parse_timestamp("0:99:00.00"), None);
        assert_eq!(parse_timestamp("1:2:3:4.00"), None);
    }
}
