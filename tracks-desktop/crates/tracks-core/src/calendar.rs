//! The calendar view's buckets of due dates. Port of
//! `app/models/todos/calendar.rb`.
//!
//! "Due today" includes everything overdue. Rails ends the week on Sunday
//! here; the desktop app ends it the day before the user's week-start day.

use jiff::civil::Weekday;
use jiff::{Timestamp, ToSpan};

use crate::clock::UserClock;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum DuePeriod {
    /// Due now or overdue.
    Today,
    ThisWeek,
    NextWeek,
    ThisMonth,
    AfterThisMonth,
}

/// The instants that separate the buckets. Each bucket runs from just after
/// the previous bound up to and including its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CalendarBounds {
    pub now: Timestamp,
    pub end_of_week: Timestamp,
    pub end_of_next_week: Timestamp,
    pub end_of_month: Timestamp,
}

impl CalendarBounds {
    pub fn at(now: Timestamp, clock: &UserClock, week_starts: Weekday) -> Self {
        let today = clock.date(now);
        let days_into_week = i64::from(today.weekday().since(week_starts));
        let next_week_start = today
            .checked_add((7 - days_into_week).days())
            .expect("a date within range");
        let after_next_week = next_week_start
            .checked_add(7.days())
            .expect("a date within range");
        let next_month_start = today
            .last_of_month()
            .tomorrow()
            .expect("a date within range");
        // "End of" is the last second before the next period starts.
        let end_before = |next_start| {
            clock
                .start_of_day(next_start)
                .checked_sub(1.second())
                .expect("an instant within range")
        };
        Self {
            now,
            end_of_week: end_before(next_week_start),
            end_of_next_week: end_before(after_next_week),
            end_of_month: end_before(next_month_start),
        }
    }

    /// The bucket a due date falls in.
    ///
    /// Near the end of a month, next week can already reach past the month's
    /// end. "This month" is then empty and later dates are "after this month",
    /// as in Rails.
    pub fn period(&self, due: Timestamp) -> DuePeriod {
        if due <= self.now {
            DuePeriod::Today
        } else if due <= self.end_of_week {
            DuePeriod::ThisWeek
        } else if due <= self.end_of_next_week {
            DuePeriod::NextWeek
        } else if due <= self.end_of_month {
            DuePeriod::ThisMonth
        } else {
            DuePeriod::AfterThisMonth
        }
    }
}

#[cfg(test)]
mod tests {
    use jiff::civil::date;

    use super::*;

    fn bounds() -> (CalendarBounds, UserClock) {
        let clock = UserClock::utc();
        // Wednesday 11 March 2026, weeks starting Monday.
        let now = clock.instant(date(2026, 3, 11).at(15, 30, 45, 0));
        (CalendarBounds::at(now, &clock, Weekday::Monday), clock)
    }

    #[test]
    fn bounds_are_the_last_second_of_each_period() {
        let (b, _) = bounds();
        assert_eq!(b.end_of_week.to_string(), "2026-03-15T23:59:59Z");
        assert_eq!(b.end_of_next_week.to_string(), "2026-03-22T23:59:59Z");
        assert_eq!(b.end_of_month.to_string(), "2026-03-31T23:59:59Z");
    }

    #[test]
    fn periods() {
        let (b, clock) = bounds();
        let due = |m, d| b.period(clock.start_of_day(date(2026, m, d)));
        assert_eq!(due(3, 4), DuePeriod::Today, "overdue counts as today");
        assert_eq!(
            due(3, 11),
            DuePeriod::Today,
            "due at midnight today has passed"
        );
        assert_eq!(due(3, 12), DuePeriod::ThisWeek);
        assert_eq!(due(3, 15), DuePeriod::ThisWeek, "Sunday ends a Monday week");
        assert_eq!(due(3, 16), DuePeriod::NextWeek);
        assert_eq!(due(3, 22), DuePeriod::NextWeek);
        assert_eq!(due(3, 23), DuePeriod::ThisMonth);
        assert_eq!(due(3, 31), DuePeriod::ThisMonth);
        assert_eq!(due(4, 1), DuePeriod::AfterThisMonth);
    }

    #[test]
    fn week_end_follows_the_week_start_preference() {
        let clock = UserClock::utc();
        let now = clock.instant(date(2026, 3, 11).at(15, 30, 45, 0));
        let b = CalendarBounds::at(now, &clock, Weekday::Sunday);
        assert_eq!(b.end_of_week.to_string(), "2026-03-14T23:59:59Z");
        assert_eq!(
            b.period(clock.start_of_day(date(2026, 3, 15))),
            DuePeriod::NextWeek
        );
    }

    #[test]
    fn late_in_the_month_next_week_swallows_this_month() {
        let clock = UserClock::utc();
        let now = clock.instant(date(2026, 3, 27).at(9, 0, 0, 0)); // a Friday
        let b = CalendarBounds::at(now, &clock, Weekday::Monday);
        assert!(b.end_of_next_week > b.end_of_month);
        let due = |m, d| b.period(clock.start_of_day(date(2026, m, d)));
        assert_eq!(due(3, 31), DuePeriod::NextWeek);
        assert_eq!(due(4, 5), DuePeriod::NextWeek);
        assert_eq!(due(4, 6), DuePeriod::AfterThisMonth);
    }
}
