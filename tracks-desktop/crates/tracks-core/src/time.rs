//! Timestamp storage format.
//!
//! Every timestamp is stored as UTC text with whole-second precision,
//! `YYYY-MM-DDTHH:MM:SSZ`. Fixed width matters: SQLite compares these columns
//! as text, and that only agrees with chronological order when every value has
//! the same shape.

use jiff::Timestamp;
use jiff::tz::TimeZone;

const FORMAT: &str = "%Y-%m-%dT%H:%M:%SZ";

/// Format a timestamp for storage, truncating sub-second precision.
pub fn to_db(ts: Timestamp) -> String {
    ts.to_zoned_datetime(TimeZone::UTC)
        .strftime(FORMAT)
        .to_string()
}

/// Parse a stored timestamp.
pub fn from_db(text: &str) -> Result<Timestamp, jiff::Error> {
    text.parse()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stored_form_is_fixed_width_and_drops_fractions() {
        let ts: Timestamp = "2026-03-01T09:05:07.987654Z".parse().unwrap();
        assert_eq!(to_db(ts), "2026-03-01T09:05:07Z");
    }

    #[test]
    fn stored_form_parses_back() {
        let ts: Timestamp = "2026-03-01T09:05:07Z".parse().unwrap();
        assert_eq!(from_db(&to_db(ts)).unwrap(), ts);
    }

    #[test]
    fn text_order_matches_time_order() {
        let earlier: Timestamp = "2026-03-01T09:05:07.9Z".parse().unwrap();
        let later: Timestamp = "2026-03-01T09:05:08Z".parse().unwrap();
        assert!(to_db(earlier) < to_db(later));
    }
}
