//! Ports of the Rails recurrence tests:
//! `test/models/recurring_todo_test.rb` and
//! `test/models/recurring_todos/*_recurrence_pattern_test.rb`.
//!
//! The Rails tests run against the wall clock; here "now" is pinned. The five
//! series are the ones in `test/fixtures/recurring_todos.yml`.
//!
//! Not ported: the `recurrence_pattern` text tests (the wording is UI and i18n,
//! Phase 4) and the form-builder attribute-mapping tests (no web form here).

use jiff::ToSpan;
use jiff::civil::{DateTime, Weekday, date};
use tracks_core::recurrence::{
    DayInMonth, Ends, Ordinal, Pattern, Recurrence, RecurrenceError, Target, WeekdaySet,
    xth_weekday_of_month,
};

/// Wednesday 11 March 2026, mid-afternoon.
fn now() -> DateTime {
    date(2026, 3, 11).at(15, 30, 45, 0)
}

fn days(datetime: DateTime, n: i64) -> DateTime {
    datetime.checked_add(n.days()).unwrap()
}

fn midnight(y: i16, m: i8, d: i8) -> DateTime {
    date(y, m, d).at(0, 0, 0, 0)
}

fn way_back() -> Option<DateTime> {
    Some(midnight(2008, 1, 1))
}

// The week of the Rails test helper: 8 June 2008 was a Sunday.
fn friday() -> DateTime {
    midnight(2008, 6, 6)
}
fn saturday() -> DateTime {
    midnight(2008, 6, 7)
}
fn sunday() -> DateTime {
    midnight(2008, 6, 8)
}
fn monday() -> DateTime {
    midnight(2008, 6, 9)
}
fn tuesday() -> DateTime {
    midnight(2008, 6, 10)
}
fn wednesday() -> DateTime {
    midnight(2008, 6, 11)
}
fn thursday() -> DateTime {
    midnight(2008, 6, 12)
}

fn series(pattern: Pattern, show_days_before: Option<u32>) -> Recurrence {
    Recurrence {
        start_from: way_back(),
        ends: Ends::Never,
        target: Target::DueDate { show_days_before },
        pattern,
    }
}

/// `call_bill_gates_every_day`: daily, always shown.
fn every_day() -> Recurrence {
    series(Pattern::EveryNDays(1), None)
}

/// `call_bill_gates_every_workday`: no start date.
fn every_workday() -> Recurrence {
    Recurrence {
        start_from: None,
        ..series(Pattern::WorkDays, None)
    }
}

/// `call_bill_gates_every_week`: every 2 weeks, on every day.
fn every_week() -> Recurrence {
    series(
        Pattern::Weekly {
            interval: 2,
            days: mask("smtwtfs"),
        },
        Some(5),
    )
}

/// `check_with_bill_every_last_friday_of_month`: every 2 months.
fn every_last_friday() -> Recurrence {
    series(
        Pattern::Monthly {
            interval: 2,
            day: DayInMonth::Relative {
                ordinal: Ordinal::Last,
                weekday: Weekday::Friday,
            },
        },
        Some(5),
    )
}

/// `birthday_reinier`: 8 June every year.
fn yearly() -> Recurrence {
    series(
        Pattern::Yearly {
            month: 6,
            day: DayInMonth::Fixed(8),
        },
        Some(5),
    )
}

fn mask(text: &str) -> WeekdaySet {
    WeekdaySet::from_mask(text).unwrap()
}

fn due(r: &Recurrence, previous: impl Into<Option<DateTime>>) -> DateTime {
    r.due_date(previous.into(), now())
        .expect("the series targets the due date")
}

// ---- recurring_todo_test.rb ----

#[test]
fn show_from_date() {
    let today = now();
    let mut r = every_day();

    // When the pattern targets show_from, the due date stays empty.
    r.target = Target::ShowFromDate;
    assert_eq!(r.due_date(None, now()), None);
    assert_eq!(r.due_date(Some(days(today, -3)), now()), None);

    // show_from gets the next day.
    assert_eq!(
        r.show_from_date(Some(days(today, -1)), now())
            .unwrap()
            .date(),
        today.date()
    );
    assert_eq!(
        r.show_from_date(Some(today), now()),
        Some(days(today, 1).start_of_day())
    );

    // Targeting the due date, show_from is relative to it unless always shown.
    r.target = Target::DueDate {
        show_days_before: None,
    };
    assert_eq!(r.show_from_date(Some(days(today, -1)), now()), None);

    r.target = Target::DueDate {
        show_days_before: Some(10),
    };
    // today + 9, next day is + 10, minus 10 is today.
    assert_eq!(
        r.show_from_date(Some(days(today, 9)), now())
            .unwrap()
            .date(),
        today.date()
    );

    // A delta of 0 shows the todo on the day it is due.
    r.target = Target::DueDate {
        show_days_before: Some(0),
    };
    assert_eq!(
        r.show_from_date(Some(days(today, 9)), now()),
        r.due_date(Some(days(today, 9)), now())
    );
}

#[test]
fn show_from_at_midnight() {
    for mut r in [
        every_day(),
        every_workday(),
        every_week(),
        every_last_friday(),
        yearly(),
    ] {
        for target in [
            Target::ShowFromDate,
            Target::DueDate {
                show_days_before: Some(5),
            },
        ] {
            r.target = target;
            if let Some(show_from) = r.show_from_date(Some(now()), now()) {
                assert_eq!(show_from, show_from.start_of_day());
            }
        }
    }
}

#[test]
fn next_todo_without_previous_todo() {
    let tomorrow = days(now(), 1);
    let mut r = yearly();

    // start_from is way back.
    assert_eq!(due(&r, None), due(&r, tomorrow));

    // start_from is in the future.
    r.start_from = Some(days(now(), 7));
    assert_eq!(due(&r, None), due(&r, tomorrow));

    // No start_from.
    r.start_from = None;
    assert_eq!(due(&r, None), due(&r, tomorrow));
}

#[test]
fn last_sunday_of_march() {
    let mut r = yearly();
    r.pattern = Pattern::Yearly {
        month: 3,
        day: DayInMonth::Relative {
            ordinal: Ordinal::Last,
            weekday: Weekday::Sunday,
        },
    };
    assert_eq!(due(&r, midnight(2008, 10, 1)), midnight(2009, 3, 29));
}

#[test]
fn start_from_in_future() {
    let today = now();
    let tomorrow = days(today, 1);
    let in_three_days = days(today, 3);
    let in_four_days = days(today, 4);

    // Every day: the start date wins while it is ahead.
    let mut daily = every_day();
    daily.start_from = Some(in_three_days);
    assert_eq!(due(&daily, None), in_three_days.start_of_day());
    assert_eq!(due(&daily, tomorrow), in_three_days.start_of_day());
    // A previous todo beyond the start date is the base instead.
    assert_eq!(
        due(&daily, in_four_days),
        days(in_four_days, 1).start_of_day()
    );

    // Every weekday. 1 January 2020 is a Wednesday.
    let mut weekly = every_week();
    weekly.start_from = Some(midnight(2020, 1, 1));
    assert_eq!(due(&weekly, None), midnight(2020, 1, 1));
    assert_eq!(due(&weekly, midnight(2019, 10, 1)), midnight(2020, 1, 1));
    assert_eq!(due(&weekly, midnight(2020, 1, 9)), midnight(2020, 1, 10));

    // Every month, starting 1 March next year (2027).
    let mut monthly = every_last_friday();
    monthly.start_from = Some(midnight(2027, 3, 1));
    let last_friday_in_march = midnight(2027, 3, 26);
    let last_friday_in_april = midnight(2027, 4, 30);
    assert_eq!(last_friday_in_march.weekday(), Weekday::Friday);
    assert_eq!(last_friday_in_april.weekday(), Weekday::Friday);
    assert_eq!(due(&monthly, None), last_friday_in_march);
    // Still calculated from the start date.
    assert_eq!(due(&monthly, midnight(2026, 12, 1)), last_friday_in_march);
    assert_eq!(due(&monthly, midnight(2027, 4, 1)), last_friday_in_april);

    // Every year.
    let mut birthday = yearly();
    birthday.start_from = Some(midnight(2026, 6, 12));
    assert_eq!(due(&birthday, None), midnight(2027, 6, 8));
    assert_eq!(due(&birthday, midnight(2027, 6, 1)), midnight(2027, 6, 8));
    assert_eq!(due(&birthday, midnight(2027, 6, 15)), midnight(2028, 6, 8));

    birthday.start_from = Some(midnight(2027, 6, 12));
    assert_eq!(due(&birthday, None).year(), 2028);
}

#[test]
fn occurrence_count() {
    let mut r = every_day();
    r.ends = Ends::after_occurrences(2).unwrap();
    let in_three_days = Some(days(now(), 3));
    assert!(r.continues(in_three_days, now(), 0));
    assert!(r.continues(in_three_days, now(), 1));
    assert!(!r.continues(in_three_days, now(), 2));
}

// ---- abstract_recurrence_pattern_test.rb ----

#[test]
fn end_date_on_recurring_todo() {
    let in_three_days = Some(days(now(), 3));
    let in_four_days = days(now(), 4);
    let mut r = every_day();
    assert!(r.continues(in_three_days, now(), 0));
    assert!(r.continues(Some(in_four_days), now(), 0));
    r.ends = Ends::OnDate(in_four_days);
    assert!(!r.continues(Some(in_four_days), now(), 0));
}

#[test]
fn continues_recurring() {
    let mut r = every_day();
    assert!(r.continues(Some(now()), now(), 0), "should not end");

    r.ends = Ends::OnDate(days(now(), -1));
    assert!(
        !r.continues(Some(now()), now(), 0),
        "the end date is in the past"
    );

    r.ends = Ends::AfterOccurrences(2);
    assert!(
        r.continues(Some(now()), now(), 1),
        "one more may still come"
    );
    assert!(
        !r.continues(Some(now()), now(), 2),
        "all occurrences are there"
    );
}

#[test]
fn determine_start() {
    // Observed through a daily series with no start date.
    let r = Recurrence {
        start_from: None,
        ..every_day()
    };
    assert_eq!(
        r.next_date(None, now()),
        now(),
        "no previous date, use today"
    );
    assert_eq!(
        r.next_date(Some(now()), now()),
        days(now(), 1),
        "previous date plus the offset"
    );
}

#[test]
fn xth_day_of_month() {
    use Ordinal::*;
    // March 2014 has five Saturdays; "last" is the fifth.
    assert_eq!(
        xth_weekday_of_month(First, Weekday::Saturday, 3, 2014),
        midnight(2014, 3, 1)
    );
    assert_eq!(
        xth_weekday_of_month(Fourth, Weekday::Saturday, 3, 2014),
        midnight(2014, 3, 22)
    );
    assert_eq!(
        xth_weekday_of_month(Last, Weekday::Saturday, 3, 2014),
        midnight(2014, 3, 29)
    );

    // It has four Fridays; "last" is the fourth.
    assert_eq!(
        xth_weekday_of_month(First, Weekday::Friday, 3, 2014),
        midnight(2014, 3, 7)
    );
    assert_eq!(
        xth_weekday_of_month(Fourth, Weekday::Friday, 3, 2014),
        midnight(2014, 3, 28)
    );
    assert_eq!(
        xth_weekday_of_month(Last, Weekday::Friday, 3, 2014),
        midnight(2014, 3, 28)
    );

    // Rails raises on a bad weekday or count; here they cannot be constructed.
    assert_eq!(
        DayInMonth::relative(5, 9),
        Err(RecurrenceError::BadWeekday(9))
    );
    assert_eq!(
        DayInMonth::relative(6, 5),
        Err(RecurrenceError::BadOrdinal(6))
    );
}

// ---- daily_recurrence_pattern_test.rb ----

#[test]
fn daily_validate() {
    assert_eq!(Pattern::every_n_days(0), Err(RecurrenceError::ZeroInterval));
    assert_eq!(Pattern::every_n_days(2), Ok(Pattern::EveryNDays(2)));
}

#[test]
fn daily_every_day() {
    let today = now();
    let mut r = every_day();
    // With no previous todo the first one is due today.
    assert_eq!(due(&r, None).date(), today.date());
    // The last todo was for today, so the next is due tomorrow.
    assert_eq!(due(&r, today), days(today, 1).start_of_day());
    // Every 14 days.
    r.pattern = Pattern::EveryNDays(14);
    assert_eq!(due(&r, today), days(today, 14).start_of_day());
}

#[test]
fn only_work_days_skips_weekend() {
    let r = every_workday();
    assert_eq!(
        due(&r, monday()),
        tuesday(),
        "next day when it is not the weekend"
    );
    assert_eq!(due(&r, friday()), monday());
    assert_eq!(due(&r, saturday()), monday());
    assert_eq!(due(&r, sunday()), monday());
}

#[test]
fn every_x_days() {
    let r = every_day();
    assert_eq!(due(&r, monday()), tuesday(), "next day mid-week");
    assert_eq!(
        due(&r, friday()),
        saturday(),
        "next day at the end of the week"
    );
    assert_eq!(due(&r, saturday()), sunday(), "next day in the weekend");
}

// ---- weekly_recurrence_pattern_test.rb ----

#[test]
fn on_xday() {
    let all = mask("smtwtfs");
    for day in [
        Weekday::Monday,
        Weekday::Tuesday,
        Weekday::Wednesday,
        Weekday::Thursday,
        Weekday::Friday,
        Weekday::Saturday,
        Weekday::Sunday,
    ] {
        assert!(all.contains(day));
    }
    let no_wednesday = mask("smt tfs");
    assert!(!no_wednesday.contains(Weekday::Wednesday));
    assert!(no_wednesday.contains(Weekday::Thursday));
    assert_eq!(no_wednesday.to_mask(), "smt tfs");
}

#[test]
fn weekly_validations() {
    assert_eq!(
        Pattern::weekly(0, mask("smtwtfs")),
        Err(RecurrenceError::ZeroInterval)
    );
    assert_eq!(
        WeekdaySet::from_mask("       "),
        Err(RecurrenceError::NoWeekdays)
    );
    assert!(matches!(
        WeekdaySet::from_mask("smt"),
        Err(RecurrenceError::BadWeekdayMask(_))
    ));
}

#[test]
fn weekly_pattern() {
    let mut r = every_week();
    assert_eq!(due(&r, sunday()), monday());

    // Saturday is the last day of the week, so the next is Sunday plus n - 1
    // weeks; minus one because that Sunday is already in the next week.
    r.pattern = Pattern::Weekly {
        interval: 3,
        days: mask("smtwtfs"),
    };
    assert_eq!(due(&r, saturday()), days(sunday(), 14));

    // Without Tuesday and Wednesday.
    r.pattern = Pattern::Weekly {
        interval: 3,
        days: mask("sm  tfs"),
    };
    assert_eq!(due(&r, monday()), thursday());

    r.pattern = Pattern::Weekly {
        interval: 1,
        days: mask("  tw   "),
    };
    assert_eq!(due(&r, tuesday()), wednesday());
    assert_eq!(due(&r, wednesday()), days(tuesday(), 7));

    r.pattern = Pattern::Weekly {
        interval: 1,
        days: mask("      s"),
    };
    assert_eq!(due(&r, sunday()), days(saturday(), 7));
}

// ---- monthly_recurrence_pattern_test.rb ----

#[test]
fn monthly_validations() {
    assert_eq!(
        Pattern::monthly(0, DayInMonth::Fixed(1)),
        Err(RecurrenceError::ZeroInterval)
    );
    assert_eq!(DayInMonth::fixed(0), Err(RecurrenceError::BadDayOfMonth(0)));
    assert_eq!(
        DayInMonth::fixed(32),
        Err(RecurrenceError::BadDayOfMonth(32))
    );
}

#[test]
fn monthly_pattern() {
    let mut r = every_last_friday();
    assert_eq!(due(&r, sunday()), midnight(2008, 6, 27));

    let friday_is_last_day_of_month = midnight(2008, 10, 31);
    assert_eq!(
        due(&r, days(friday_is_last_day_of_month, -1)),
        friday_is_last_day_of_month
    );

    // Third Friday, every 2 months.
    r.pattern = Pattern::Monthly {
        interval: 2,
        day: DayInMonth::Relative {
            ordinal: Ordinal::Third,
            weekday: Weekday::Friday,
        },
    };
    assert_eq!(due(&r, sunday()), midnight(2008, 6, 20));
    // Past the third Friday of this month: two months on, so August.
    assert_eq!(due(&r, midnight(2008, 6, 21)), midnight(2008, 8, 15));

    // The 8th, every 2 months.
    r.pattern = Pattern::Monthly {
        interval: 2,
        day: DayInMonth::Fixed(8),
    };
    assert_eq!(due(&r, saturday()), sunday(), "7 June gives 8 June");
    assert_eq!(
        due(&r, sunday()),
        midnight(2008, 8, 8),
        "8 June gives 8 August"
    );
}

// ---- yearly_recurrence_pattern_test.rb ----

#[test]
fn yearly_validations() {
    assert_eq!(
        Pattern::yearly(0, DayInMonth::Fixed(1)),
        Err(RecurrenceError::BadMonth(0))
    );
    assert_eq!(
        Pattern::yearly(13, DayInMonth::Fixed(1)),
        Err(RecurrenceError::BadMonth(13))
    );
    assert_eq!(
        DayInMonth::relative(0, 1),
        Err(RecurrenceError::BadOrdinal(0))
    );
    assert_eq!(
        DayInMonth::relative(1, -1),
        Err(RecurrenceError::BadWeekday(-1))
    );
}

#[test]
fn yearly_pattern() {
    let mut r = yearly();

    // Beginning of the same year.
    assert_eq!(due(&r, midnight(2008, 2, 10)), sunday());

    // Same month, the day before.
    assert_eq!(due(&r, saturday()), sunday());
    assert_eq!(
        r.show_from_date(Some(saturday()), now()),
        Some(days(sunday(), -5))
    );

    // Same month, the day after.
    assert_eq!(due(&r, monday()), midnight(2009, 6, 8));
    // Very overdue: 7 November.
    assert_eq!(due(&r, midnight(2008, 11, 7)), midnight(2009, 6, 8));

    // Second Wednesday of June.
    r.pattern = Pattern::Yearly {
        month: 6,
        day: DayInMonth::Relative {
            ordinal: Ordinal::Second,
            weekday: Weekday::Wednesday,
        },
    };
    assert_eq!(due(&r, midnight(2008, 2, 10)), midnight(2008, 6, 11));
    assert_eq!(due(&r, saturday()), midnight(2008, 6, 11));
    // After the second Wednesday: next year.
    assert_eq!(due(&r, midnight(2008, 6, 12)), midnight(2009, 6, 10));
}

// ---- Beyond the Rails tests: behaviours worth pinning down ----

#[test]
fn a_passed_show_from_date_is_dropped_from_the_occurrence() {
    let r = every_week(); // shows 5 days before due
    // Previous was yesterday, so the next is due today and would show 5 days ago.
    let occurrence = r.occurrence(Some(days(now(), -1)), now());
    assert_eq!(occurrence.due, Some(now().start_of_day()));
    assert_eq!(occurrence.show_from, None);
    assert_eq!(occurrence.reference_date(), occurrence.due);

    // A todo due far enough ahead keeps its show-from date.
    let occurrence = r.occurrence(Some(days(now(), 20)), now());
    let due = occurrence.due.unwrap();
    assert_eq!(occurrence.show_from, Some(days(due, -5)));
}

#[test]
fn monthly_fixed_day_runs_over_in_short_months() {
    // Rails quirk, kept on purpose: see `day_of_month_with_overflow`.
    let r = Recurrence {
        start_from: None,
        ..series(
            Pattern::Monthly {
                interval: 1,
                day: DayInMonth::Fixed(31),
            },
            None,
        )
    };
    // From 31 January: February has no 31st, so the date runs into March.
    assert_eq!(due(&r, midnight(2026, 1, 31)), midnight(2026, 3, 3));
    // From there the 31st of March is still ahead.
    assert_eq!(due(&r, midnight(2026, 3, 3)), midnight(2026, 3, 31));
    // April has 30 days: the "31st" is 1 May.
    assert_eq!(due(&r, midnight(2026, 3, 31)), midnight(2026, 5, 1));
}

#[test]
fn a_daily_series_chained_for_a_year_never_repeats_or_goes_back() {
    let r = Recurrence {
        start_from: None,
        ..every_day()
    };
    let mut previous = now().start_of_day();
    for _ in 0..366 {
        let next = due(&r, previous);
        assert_eq!(next, days(previous, 1));
        previous = next;
    }
}

#[test]
fn every_pattern_moves_strictly_forward_when_chained() {
    let patterns = [
        Pattern::EveryNDays(3),
        Pattern::WorkDays,
        Pattern::Weekly {
            interval: 2,
            days: mask(" m w f "),
        },
        Pattern::Monthly {
            interval: 1,
            day: DayInMonth::Fixed(15),
        },
        Pattern::Monthly {
            interval: 3,
            day: DayInMonth::Fixed(31),
        },
        Pattern::Monthly {
            interval: 1,
            day: DayInMonth::Relative {
                ordinal: Ordinal::Last,
                weekday: Weekday::Monday,
            },
        },
        Pattern::Yearly {
            month: 2,
            day: DayInMonth::Fixed(29),
        },
        Pattern::Yearly {
            month: 11,
            day: DayInMonth::Relative {
                ordinal: Ordinal::Fourth,
                weekday: Weekday::Thursday,
            },
        },
    ];
    for pattern in patterns {
        let r = Recurrence {
            start_from: None,
            ..series(pattern, None)
        };
        let mut previous = due(&r, None);
        for step in 0..60 {
            let next = due(&r, previous);
            assert!(
                next > previous,
                "{pattern:?} step {step}: {next} is not after {previous}"
            );
            previous = next;
        }
    }
}
