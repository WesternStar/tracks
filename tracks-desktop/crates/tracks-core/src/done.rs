//! Buckets for the "done" views: today, earlier this week, earlier this month.
//! Port of `lib/done_todos.rb`.
//!
//! Rails always starts the week on Monday here; the desktop app uses the
//! user's week-start preference, passed in as `week_starts`.

use jiff::civil::Weekday;
use jiff::{Timestamp, ToSpan};

use crate::clock::UserClock;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DonePeriod {
    Today,
    RestOfWeek,
    RestOfMonth,
}

/// The instants that separate the buckets, in the user's zone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DoneBounds {
    pub start_of_day: Timestamp,
    pub start_of_week: Timestamp,
    pub start_of_month: Timestamp,
}

impl DoneBounds {
    pub fn at(now: Timestamp, clock: &UserClock, week_starts: Weekday) -> Self {
        let today = clock.date(now);
        let days_into_week = i64::from(today.weekday().since(week_starts));
        let week_start = today
            .checked_sub(days_into_week.days())
            .expect("a date within range");
        Self {
            start_of_day: clock.start_of_day(today),
            start_of_week: clock.start_of_day(week_start),
            start_of_month: clock.start_of_day(today.first_of_month()),
        }
    }

    /// Which bucket a completion time falls in, or `None` if it is older than
    /// this month. A time in the future counts as today.
    ///
    /// Early in a month the week can start in the previous month, so something
    /// completed then is still "rest of week".
    pub fn period(&self, completed_at: Option<Timestamp>) -> Option<DonePeriod> {
        let completed_at = completed_at?;
        if completed_at >= self.start_of_day {
            Some(DonePeriod::Today)
        } else if completed_at >= self.start_of_week {
            Some(DonePeriod::RestOfWeek)
        } else if completed_at >= self.start_of_month {
            Some(DonePeriod::RestOfMonth)
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use jiff::civil::date;

    use super::*;

    // Port of test/models/todos/done_todos_test.rb#test_completed_period.
    #[test]
    fn completed_period() {
        let clock = UserClock::from_zone_name("Europe/Amsterdam").unwrap();
        let at = |y, m, d, h| clock.instant(date(y, m, d).at(h, 0, 0, 0));
        // Wednesday at 12:00.
        let bounds = DoneBounds::at(at(2013, 1, 23, 12), &clock, Weekday::Monday);

        assert_eq!(
            bounds.period(Some(at(2013, 1, 23, 9))),
            Some(DonePeriod::Today)
        );
        assert_eq!(
            bounds.period(Some(at(2013, 1, 21, 0))),
            Some(DonePeriod::RestOfWeek)
        );
        assert_eq!(
            bounds.period(Some(at(2013, 1, 8, 0))),
            Some(DonePeriod::RestOfMonth)
        );
        assert_eq!(bounds.period(None), None);
        assert_eq!(
            bounds.period(Some(at(2012, 12, 1, 0))),
            None,
            "older than this month"
        );
        assert_eq!(
            bounds.period(Some(at(2013, 12, 1, 0))),
            Some(DonePeriod::Today),
            "future"
        );
    }

    #[test]
    fn week_start_follows_the_preference() {
        let clock = UserClock::utc();
        let at = |d, h| clock.instant(date(2013, 1, d).at(h, 0, 0, 0));
        let sunday_evening = Some(at(20, 18));
        // Wednesday 23 January.
        let monday_weeks = DoneBounds::at(at(23, 12), &clock, Weekday::Monday);
        let sunday_weeks = DoneBounds::at(at(23, 12), &clock, Weekday::Sunday);
        assert_eq!(
            monday_weeks.period(sunday_evening),
            Some(DonePeriod::RestOfMonth)
        );
        assert_eq!(
            sunday_weeks.period(sunday_evening),
            Some(DonePeriod::RestOfWeek)
        );
    }

    #[test]
    fn week_that_began_last_month_is_still_this_week() {
        let clock = UserClock::utc();
        // Wednesday 2 January 2013; the week began Monday 31 December.
        let now = clock.instant(date(2013, 1, 2).at(12, 0, 0, 0));
        let bounds = DoneBounds::at(now, &clock, Weekday::Monday);
        let new_years_eve = clock.instant(date(2012, 12, 31).at(20, 0, 0, 0));
        assert_eq!(
            bounds.period(Some(new_years_eve)),
            Some(DonePeriod::RestOfWeek)
        );
    }
}
