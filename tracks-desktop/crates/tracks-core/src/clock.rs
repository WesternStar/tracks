//! The user's clock: converts between stored instants and the user's local
//! calendar.
//!
//! Tracks stores instants in UTC but reasons in the user's time zone: "today",
//! "due on the 8th" and "defer for a week" are all local-calendar ideas. The
//! Rails app does this through `Time.zone`, set per request from the user's
//! preference. Here every conversion goes through a `UserClock`, so there is
//! exactly one place where the zone is applied.

use jiff::Timestamp;
use jiff::civil::{Date, DateTime};
use jiff::tz::{TimeZone, TimeZoneDatabase};
use std::sync::LazyLock;

/// The time zones Tracks knows: the copy of the IANA database built into the
/// program, not the system's. Systems differ (Android keeps old names such as
/// `EST` that some Linux distributions have dropped), and the zone preference
/// syncs between devices, so every device must accept the same names.
pub fn time_zones() -> &'static TimeZoneDatabase {
    static DB: LazyLock<TimeZoneDatabase> = LazyLock::new(TimeZoneDatabase::bundled);
    &DB
}

#[derive(Debug, Clone)]
pub struct UserClock {
    tz: TimeZone,
}

impl UserClock {
    pub fn new(tz: TimeZone) -> Self {
        Self { tz }
    }

    pub fn utc() -> Self {
        Self::new(TimeZone::UTC)
    }

    /// Build a clock from an IANA zone name such as `Europe/London`.
    pub fn from_zone_name(name: &str) -> Result<Self, jiff::Error> {
        time_zones().get(name).map(Self::new)
    }

    pub fn time_zone(&self) -> &TimeZone {
        &self.tz
    }

    /// The wall-clock date and time the user sees at `instant`.
    pub fn local(&self, instant: Timestamp) -> DateTime {
        self.tz.to_datetime(instant)
    }

    /// The user's calendar date at `instant`.
    pub fn date(&self, instant: Timestamp) -> Date {
        self.local(instant).date()
    }

    /// The instant at which the user's wall clock reads `local`.
    ///
    /// Around daylight-saving changes a wall-clock time can be skipped or
    /// repeated. A skipped time is moved forward by the length of the gap and a
    /// repeated one takes the earlier instant, the same choice Rails makes.
    pub fn instant(&self, local: DateTime) -> Timestamp {
        self.tz
            .to_ambiguous_zoned_datetime(local)
            .compatible()
            .map(|zoned| zoned.timestamp())
            .expect("a civil datetime from the supported range maps to an instant")
    }

    /// The instant the given local date starts.
    pub fn start_of_day(&self, date: Date) -> Timestamp {
        self.instant(date.at(0, 0, 0, 0))
    }
}

#[cfg(test)]
mod tests {
    use jiff::civil::date;

    use super::*;

    #[test]
    fn local_date_depends_on_the_zone() {
        let instant: Timestamp = "2026-03-10T23:30:00Z".parse().unwrap();
        assert_eq!(UserClock::utc().date(instant), date(2026, 3, 10));
        let amsterdam = UserClock::from_zone_name("Europe/Amsterdam").unwrap();
        assert_eq!(amsterdam.date(instant), date(2026, 3, 11));
    }

    #[test]
    fn start_of_day_round_trips() {
        let clock = UserClock::from_zone_name("Europe/Amsterdam").unwrap();
        let midnight = clock.start_of_day(date(2026, 7, 1));
        assert_eq!(midnight.to_string(), "2026-06-30T22:00:00Z");
        assert_eq!(clock.local(midnight), date(2026, 7, 1).at(0, 0, 0, 0));
    }

    #[test]
    fn a_skipped_wall_clock_time_moves_forward() {
        // Clocks in Amsterdam jump from 02:00 to 03:00 on 29 March 2026.
        let clock = UserClock::from_zone_name("Europe/Amsterdam").unwrap();
        let instant = clock.instant(date(2026, 3, 29).at(2, 30, 0, 0));
        assert_eq!(clock.local(instant), date(2026, 3, 29).at(3, 30, 0, 0));
    }

    #[test]
    fn unknown_zone_is_an_error() {
        assert!(UserClock::from_zone_name("London").is_err());
    }

    /// Names that some systems' databases lack still work, because Tracks
    /// uses its own copy: Android offers `EST`, and some Linux systems do not
    /// have it.
    #[test]
    fn legacy_zone_names_are_known_everywhere() {
        for name in ["EST", "EST5EDT", "US/Eastern", "America/New_York"] {
            assert!(UserClock::from_zone_name(name).is_ok(), "{name}");
            assert!(
                time_zones().available().any(|n| n.as_str() == name),
                "{name} listed"
            );
        }
    }
}
