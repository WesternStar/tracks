//! Recurrence patterns: when the next todo of a recurring series falls.
//!
//! This is a port of `app/models/recurring_todos/*_recurrence_pattern.rb` and
//! the date half of `lib/todo_from_recurring_todo.rb`. It is kept deliberately
//! close to the Ruby, including a few behaviours that look odd, because years
//! of user-visible behaviour depend on them. Each such place is marked
//! "Rails quirk".
//!
//! All arithmetic is on civil (wall-clock) datetimes in the user's zone. That
//! matches Rails, where adding `1.day` or `1.month` to a zoned time keeps the
//! wall-clock time. Converting to and from stored instants is the caller's
//! job, via [`crate::UserClock`].
//!
//! `previous` is the reference date of the todo that came before: its due
//! date, else its show-from date. `None` means this is the first todo of the
//! series.

use jiff::ToSpan;
use jiff::civil::{Date, DateTime, Weekday};

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum RecurrenceError {
    #[error("the interval must be at least 1")]
    ZeroInterval,
    #[error("at least one weekday must be selected")]
    NoWeekdays,
    #[error("a weekday mask must be 7 characters, Sunday first; got {0:?}")]
    BadWeekdayMask(String),
    #[error("the day of the month must be between 1 and 31; got {0}")]
    BadDayOfMonth(i64),
    #[error("the month must be between 1 and 12; got {0}")]
    BadMonth(i64),
    #[error("the ordinal must be 1 to 4, or 5 for last; got {0}")]
    BadOrdinal(i64),
    #[error("the weekday must be 0 (Sunday) to 6 (Saturday); got {0}")]
    BadWeekday(i64),
    #[error("the number of occurrences must be at least 1")]
    ZeroOccurrences,
    #[error("the number of days to show before the due date cannot be negative")]
    NegativeShowDays,
}

/// A non-empty set of weekdays.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WeekdaySet(u8);

impl WeekdaySet {
    const LETTERS: [char; 7] = ['s', 'm', 't', 'w', 't', 'f', 's'];

    pub fn new(days: impl IntoIterator<Item = Weekday>) -> Result<Self, RecurrenceError> {
        let bits = days
            .into_iter()
            .fold(0u8, |bits, day| bits | 1 << sunday_index(day));
        if bits == 0 {
            return Err(RecurrenceError::NoWeekdays);
        }
        Ok(Self(bits))
    }

    /// Parse the stored form: seven characters, Sunday first, where a space
    /// means "not on this day" and anything else means "on this day".
    pub fn from_mask(mask: &str) -> Result<Self, RecurrenceError> {
        let chars: Vec<char> = mask.chars().collect();
        if chars.len() != 7 {
            return Err(RecurrenceError::BadWeekdayMask(mask.to_owned()));
        }
        let bits = chars
            .iter()
            .enumerate()
            .filter(|(_, c)| **c != ' ')
            .fold(0u8, |bits, (index, _)| bits | 1 << index);
        if bits == 0 {
            return Err(RecurrenceError::NoWeekdays);
        }
        Ok(Self(bits))
    }

    /// The stored form, e.g. `" m w f "`.
    pub fn to_mask(self) -> String {
        (0..7)
            .map(|i| {
                if self.has_index(i) {
                    Self::LETTERS[i]
                } else {
                    ' '
                }
            })
            .collect()
    }

    pub fn contains(self, day: Weekday) -> bool {
        self.has_index(sunday_index(day))
    }

    fn has_index(self, index: usize) -> bool {
        self.0 & (1 << index) != 0
    }
}

/// Position of a weekday within a month.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ordinal {
    First,
    Second,
    Third,
    Fourth,
    Last,
}

impl Ordinal {
    /// 1 to 4, or 5 for last: the stored form.
    pub fn from_number(n: i64) -> Result<Self, RecurrenceError> {
        match n {
            1 => Ok(Self::First),
            2 => Ok(Self::Second),
            3 => Ok(Self::Third),
            4 => Ok(Self::Fourth),
            5 => Ok(Self::Last),
            other => Err(RecurrenceError::BadOrdinal(other)),
        }
    }

    pub fn number(self) -> i64 {
        match self {
            Self::First => 1,
            Self::Second => 2,
            Self::Third => 3,
            Self::Fourth => 4,
            Self::Last => 5,
        }
    }
}

/// Which day within a month a monthly or yearly pattern lands on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DayInMonth {
    /// A fixed day number, 1 to 31.
    Fixed(i8),
    /// For example "the last Friday".
    Relative { ordinal: Ordinal, weekday: Weekday },
}

impl DayInMonth {
    pub fn fixed(day: i64) -> Result<Self, RecurrenceError> {
        if (1..=31).contains(&day) {
            Ok(Self::Fixed(day as i8))
        } else {
            Err(RecurrenceError::BadDayOfMonth(day))
        }
    }

    pub fn relative(ordinal: i64, weekday: i64) -> Result<Self, RecurrenceError> {
        Ok(Self::Relative {
            ordinal: Ordinal::from_number(ordinal)?,
            weekday: weekday_from_sunday_index(weekday)?,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pattern {
    /// Every `n` days.
    EveryNDays(u32),
    /// Every Monday to Friday.
    WorkDays,
    /// Every `interval` weeks, on each of `days`.
    Weekly { interval: u32, days: WeekdaySet },
    /// Every `interval` months, on `day`.
    Monthly { interval: u32, day: DayInMonth },
    /// Every year in `month` (1 to 12), on `day`.
    Yearly { month: i8, day: DayInMonth },
}

impl Pattern {
    pub fn every_n_days(n: i64) -> Result<Self, RecurrenceError> {
        Ok(Self::EveryNDays(interval(n)?))
    }

    pub fn weekly(every: i64, days: WeekdaySet) -> Result<Self, RecurrenceError> {
        Ok(Self::Weekly {
            interval: interval(every)?,
            days,
        })
    }

    pub fn monthly(every: i64, day: DayInMonth) -> Result<Self, RecurrenceError> {
        Ok(Self::Monthly {
            interval: interval(every)?,
            day,
        })
    }

    pub fn yearly(month: i64, day: DayInMonth) -> Result<Self, RecurrenceError> {
        if !(1..=12).contains(&month) {
            return Err(RecurrenceError::BadMonth(month));
        }
        Ok(Self::Yearly {
            month: month as i8,
            day,
        })
    }

    /// The stored `period` value.
    pub fn period(&self) -> &'static str {
        match self {
            Self::EveryNDays(_) | Self::WorkDays => "daily",
            Self::Weekly { .. } => "weekly",
            Self::Monthly { .. } => "monthly",
            Self::Yearly { .. } => "yearly",
        }
    }
}

fn interval(n: i64) -> Result<u32, RecurrenceError> {
    u32::try_from(n)
        .ok()
        .filter(|n| *n > 0)
        .ok_or(RecurrenceError::ZeroInterval)
}

/// Which date of the generated todo the pattern drives.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    /// The pattern sets the due date. `show_days_before` puts the todo in the
    /// tickler until that many days before it is due; `None` shows it at once.
    DueDate { show_days_before: Option<u32> },
    /// The pattern sets the show-from date and the todo has no due date.
    ShowFromDate,
}

impl Target {
    pub fn due_date(show_days_before: Option<i64>) -> Result<Self, RecurrenceError> {
        let show_days_before = show_days_before
            .map(|days| u32::try_from(days).map_err(|_| RecurrenceError::NegativeShowDays))
            .transpose()?;
        Ok(Self::DueDate { show_days_before })
    }

    /// The stored `target` value.
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::DueDate { .. } => "due_date",
            Self::ShowFromDate => "show_from_date",
        }
    }
}

/// When the series stops producing todos.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ends {
    Never,
    AfterOccurrences(u32),
    /// No todo is generated whose date falls after this.
    OnDate(DateTime),
}

impl Ends {
    pub fn after_occurrences(n: i64) -> Result<Self, RecurrenceError> {
        u32::try_from(n)
            .ok()
            .filter(|n| *n > 0)
            .map(Self::AfterOccurrences)
            .ok_or(RecurrenceError::ZeroOccurrences)
    }

    /// The stored `ends_on` value.
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Never => "no_end_date",
            Self::AfterOccurrences(_) => "ends_on_number_of_times",
            Self::OnDate(_) => "ends_on_end_date",
        }
    }
}

/// The dates for one generated todo.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Occurrence {
    pub due: Option<DateTime>,
    pub show_from: Option<DateTime>,
}

impl Occurrence {
    /// The date the following todo is calculated from: due, else show-from.
    pub fn reference_date(&self) -> Option<DateTime> {
        self.due.or(self.show_from)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Recurrence {
    /// No todo is generated before this.
    pub start_from: Option<DateTime>,
    pub ends: Ends,
    pub target: Target,
    pub pattern: Pattern,
}

impl Recurrence {
    /// The next date the pattern lands on, time of day not yet normalised.
    ///
    /// Port of each pattern's `get_next_date`.
    pub fn next_date(&self, previous: Option<DateTime>, now: DateTime) -> DateTime {
        match self.pattern {
            Pattern::EveryNDays(n) => {
                let start = self.determine_start(previous, now, 1);
                // The first todo starts today or on start_from, so `n` is only
                // added when there was a todo before.
                match previous {
                    None => start,
                    Some(_) => add_days(start, i64::from(n) - 1),
                }
            }
            Pattern::WorkDays => {
                let start = self.determine_start(previous, now, 1);
                match start.weekday() {
                    Weekday::Saturday => add_days(start, 2),
                    Weekday::Sunday => add_days(start, 1),
                    _ => start,
                }
            }
            Pattern::Weekly { interval, days } => self.next_weekly(previous, now, interval, days),
            Pattern::Monthly { interval, day } => {
                let start = self.determine_start(previous, now, 0);
                match day {
                    DayInMonth::Fixed(day) => {
                        // With a previous todo, landing on the same day again
                        // is not progress; without one, today is acceptable.
                        let passed = match previous {
                            Some(_) => start.day() >= day,
                            None => start.day() > day,
                        };
                        let month = if passed {
                            add_months(start, interval)
                        } else {
                            start
                        };
                        day_of_month_with_overflow(month.date(), day).to_datetime(month.time())
                    }
                    DayInMonth::Relative { ordinal, weekday } => {
                        let found =
                            xth_weekday_of_month(ordinal, weekday, start.month(), start.year());
                        if found <= start {
                            let later = add_months(found, interval);
                            xth_weekday_of_month(ordinal, weekday, later.month(), later.year())
                        } else {
                            found
                        }
                    }
                }
            }
            Pattern::Yearly { month, day } => {
                let start = self.determine_start(previous, now, 0);
                match day {
                    DayInMonth::Fixed(day) => {
                        let passed =
                            start.month() > month || (start.month() == month && start.day() >= day);
                        let year = if passed {
                            start.year() + 1
                        } else {
                            start.year()
                        };
                        day_of_month_with_overflow(first_of(year, month), day).at(0, 0, 0, 0)
                    }
                    DayInMonth::Relative { ordinal, weekday } => {
                        let year = if start.month() > month {
                            start.year() + 1
                        } else {
                            start.year()
                        };
                        let found = xth_weekday_of_month(ordinal, weekday, month, year);
                        if found <= start {
                            xth_weekday_of_month(ordinal, weekday, month, start.year() + 1)
                        } else {
                            found
                        }
                    }
                }
            }
        }
    }

    /// Due date of the next todo, at midnight; `None` when the pattern drives
    /// the show-from date.
    pub fn due_date(&self, previous: Option<DateTime>, now: DateTime) -> Option<DateTime> {
        match self.target {
            Target::DueDate { .. } => Some(self.next_date(previous, now).start_of_day()),
            Target::ShowFromDate => None,
        }
    }

    /// Show-from date of the next todo, at midnight; `None` when the todo
    /// should be visible at once.
    pub fn show_from_date(&self, previous: Option<DateTime>, now: DateTime) -> Option<DateTime> {
        match self.target {
            Target::DueDate {
                show_days_before: None,
            } => None,
            Target::DueDate {
                show_days_before: Some(days),
            } => self
                .due_date(previous, now)
                .map(|due| add_days(due, -i64::from(days))),
            Target::ShowFromDate => Some(self.next_date(previous, now).start_of_day()),
        }
    }

    /// The dates the next todo is created with.
    ///
    /// A show-from date that has already passed is dropped, so the todo is
    /// visible at once. Port of `TodoFromRecurringTodo#build_todo`.
    pub fn occurrence(&self, previous: Option<DateTime>, now: DateTime) -> Occurrence {
        Occurrence {
            due: self.due_date(previous, now),
            show_from: self
                .show_from_date(previous, now)
                .filter(|show_from| *show_from >= now),
        }
    }

    /// Whether another todo should follow one whose reference date is
    /// `previous`. `occurrences_count` is how many have been generated so far.
    pub fn continues(
        &self,
        previous: Option<DateTime>,
        now: DateTime,
        occurrences_count: u32,
    ) -> bool {
        match self.ends {
            Ends::Never => true,
            Ends::AfterOccurrences(limit) => occurrences_count < limit,
            Ends::OnDate(end) => {
                let next = match self.target {
                    Target::DueDate { .. } => self.due_date(previous, now),
                    Target::ShowFromDate => self.show_from_date(previous, now),
                };
                next.is_some_and(|next| next <= end)
            }
        }
    }

    /// Where the search for the next date begins.
    ///
    /// `offset_days` is 1 for daily patterns, so the next todo is not on the
    /// same day as the previous one.
    fn determine_start(
        &self,
        previous: Option<DateTime>,
        now: DateTime,
        offset_days: i64,
    ) -> DateTime {
        match previous {
            Some(previous) => match self.start_from {
                Some(start_from) if start_from > previous => start_from,
                _ => add_days(previous, offset_days),
            },
            // No previous todo: skip to the present.
            None => match self.start_from {
                Some(start_from) if start_from > now => start_from,
                _ => now,
            },
        }
    }

    fn next_weekly(
        &self,
        previous: Option<DateTime>,
        now: DateTime,
        interval: u32,
        days: WeekdaySet,
    ) -> DateTime {
        let weeks = i64::from(interval);
        let start = match previous {
            // Rails quirk: with no previous todo the search starts at
            // start_from even when that is in the past, so the first todo of a
            // weekly series can be dated before today.
            None => self.start_from.unwrap_or(now),
            Some(previous) => {
                let mut start = add_days(previous, 1);
                if start.weekday() == Weekday::Sunday {
                    // Stepping into a new week: jump to the nth week. One week
                    // has already been crossed, hence the minus one.
                    start = add_days(start, 7 * (weeks - 1));
                }
                match self.start_from {
                    Some(start_from) if start_from > previous => start_from,
                    _ => start,
                }
            }
        };

        if let Some(found) = first_selected_day_in_week(start, days) {
            return found;
        }
        // Nothing left this week: go to the Sunday of the nth week on.
        let sunday = add_days(start, 7 * weeks - sunday_index(start.weekday()) as i64);
        first_selected_day_in_week(sunday, days)
            .expect("a WeekdaySet is never empty, so a full week always has a match")
    }
}

/// The first selected weekday from `start` to the end of its week (Saturday).
fn first_selected_day_in_week(start: DateTime, days: WeekdaySet) -> Option<DateTime> {
    let from = sunday_index(start.weekday());
    (from..7)
        .find(|index| days.has_index(*index))
        .map(|index| add_days(start, (index - from) as i64))
}

/// Port of `get_xth_day_of_month`: for example the third Wednesday of December
/// 2014, at midnight. `Last` is the last such weekday, whether that is the
/// fourth or the fifth.
pub fn xth_weekday_of_month(ordinal: Ordinal, weekday: Weekday, month: i8, year: i16) -> DateTime {
    let nth = match ordinal {
        Ordinal::Last => -1,
        other => other.number() as i8,
    };
    first_of(year, month)
        .nth_weekday_of_month(nth, weekday)
        .expect("every month has a first to fourth, and a last, of each weekday")
        .at(0, 0, 0, 0)
}

fn first_of(year: i16, month: i8) -> Date {
    Date::new(year, month, 1).expect("year and month are in range")
}

/// The given day number counted from the first of `in_month`'s month, running
/// over into the next month when the month is too short.
///
/// Rails quirk: Ruby's `Time` accepts any day up to 31 for every month and
/// rolls the excess forward, so "the 31st" in a 30-day month is the 1st of the
/// next, and the 30th of February is the 1st or 2nd of March. Tracks inherits
/// that, and so does this port.
fn day_of_month_with_overflow(in_month: Date, day: i8) -> Date {
    in_month
        .first_of_month()
        .checked_add((i64::from(day) - 1).days())
        .expect("a day within the supported range")
}

fn add_days(datetime: DateTime, days: i64) -> DateTime {
    datetime
        .checked_add(days.days())
        .expect("a date within the supported range")
}

/// Adds calendar months, clamping to the last day of a shorter month as Rails
/// does (31 January plus one month is 28 or 29 February).
fn add_months(datetime: DateTime, months: u32) -> DateTime {
    datetime
        .checked_add(i64::from(months).months())
        .expect("a date within the supported range")
}

fn sunday_index(day: Weekday) -> usize {
    day.to_sunday_zero_offset() as usize
}

fn weekday_from_sunday_index(index: i64) -> Result<Weekday, RecurrenceError> {
    i8::try_from(index)
        .ok()
        .and_then(|index| Weekday::from_sunday_zero_offset(index).ok())
        .ok_or(RecurrenceError::BadWeekday(index))
}

/// 0 = Sunday, the stored form of a weekday.
pub fn weekday_number(day: Weekday) -> i64 {
    i64::from(day.to_sunday_zero_offset())
}
