//! Statistics over todos. Port of `app/models/stats/actions.rb`,
//! `time_to_complete.rb` and `tag_cloud.rb`.
//!
//! Everything here is arithmetic over creation and completion times; the store
//! supplies the rows. The results are plain numbers for the UI to chart.
//!
//! Rails does the bucketing (how many days, weeks or months ago) on UTC dates
//! and reads weekday and hour of day in the user's zone. That split is kept.

use jiff::civil::Date;
use jiff::tz::TimeZone;
use jiff::{Timestamp, ToSpan};

use crate::clock::UserClock;

const SECONDS_PER_DAY: i64 = 86_400;

/// The two times the statistics are built from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ActionTimes {
    pub created_at: Timestamp,
    pub completed_at: Option<Timestamp>,
}

fn utc_date(ts: Timestamp) -> Date {
    TimeZone::UTC.to_datetime(ts).date()
}

/// Whole days from `earlier` to `later`, comparing UTC calendar dates.
pub fn difference_in_days(later: Timestamp, earlier: Timestamp) -> i64 {
    let span = utc_date(earlier)
        .until(utc_date(later))
        .expect("dates are in range");
    i64::from(span.get_days())
}

/// Whole weeks from `earlier` to `later`. Rounds toward negative infinity for
/// a negative difference, as Ruby's integer division does.
pub fn difference_in_weeks(later: Timestamp, earlier: Timestamp) -> i64 {
    difference_in_days(later, earlier).div_euclid(7)
}

/// Calendar months from `earlier` to `later`, ignoring the day of the month.
pub fn difference_in_months(later: Timestamp, earlier: Timestamp) -> i64 {
    let (later, earlier) = (utc_date(later), utc_date(earlier));
    i64::from(later.year() - earlier.year()) * 12 + i64::from(later.month() - earlier.month())
}

/// Count `indexes` into `size` buckets, ignoring any outside the range.
fn histogram(size: usize, indexes: impl IntoIterator<Item = i64>) -> Vec<u32> {
    let mut buckets = vec![0u32; size];
    for index in indexes {
        if let Some(bucket) = usize::try_from(index).ok().and_then(|i| buckets.get_mut(i)) {
            *bucket += 1;
        }
    }
    buckets
}

fn size(weeks: i64) -> usize {
    usize::try_from(weeks).unwrap_or(0)
}

/// Keep the first `cut_off` buckets and fold everything after into one more.
fn cut_off_with_sum(buckets: &[u32], cut_off: usize) -> Vec<u32> {
    let mut out: Vec<u32> = (0..=cut_off)
        .map(|i| buckets.get(i).copied().unwrap_or(0))
        .collect();
    let rest: u32 = buckets.iter().skip(cut_off + 1).sum();
    out[cut_off] += rest;
    out
}

/// Running total of each bucket as a percentage of `total`.
fn cumulative_percent(buckets: &[u32], total: usize) -> Vec<f64> {
    let mut sum = 0.0;
    buckets
        .iter()
        .map(|count| {
            if total > 0 {
                sum += f64::from(*count) * 100.0 / total as f64;
            }
            sum
        })
        .collect()
}

// ---- time to complete ----

/// How long completed todos took, in days rounded to one decimal.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TimeToComplete {
    pub avg: f64,
    pub max: f64,
    pub min: f64,
    min_seconds: i64,
}

impl TimeToComplete {
    /// Actions without a completion time are ignored.
    pub fn of(actions: &[ActionTimes]) -> Self {
        let durations: Vec<i64> = actions
            .iter()
            .filter_map(|a| Some(a.completed_at?.as_second() - a.created_at.as_second()))
            .collect();
        let to_days = |seconds: f64| (seconds * 10.0 / SECONDS_PER_DAY as f64).round() / 10.0;
        let count = durations.len().max(1) as f64;
        let sum: i64 = durations.iter().sum();
        let min_seconds = durations.iter().copied().min().unwrap_or(0);
        Self {
            avg: to_days(sum as f64 / count),
            max: to_days(durations.iter().copied().max().unwrap_or(0) as f64),
            min: to_days(min_seconds as f64),
            min_seconds,
        }
    }

    /// The shortest time as text: `HH:MM:SS`, prefixed with whole days when it
    /// is a day or more, e.g. `2 days 03:04:05`.
    pub fn min_text(&self) -> String {
        let in_day = self.min_seconds.rem_euclid(SECONDS_PER_DAY);
        let clock = format!(
            "{:02}:{:02}:{:02}",
            in_day / 3600,
            in_day % 3600 / 60,
            in_day % 60
        );
        if self.min >= 1.0 {
            format!("{} days {clock}", self.min.floor())
        } else {
            clock
        }
    }
}

// ---- activity over time ----

/// Created and completed counts per calendar month. Index 0 is the current
/// month, 12 the same month a year ago.
#[derive(Debug, Clone, PartialEq)]
pub struct MonthlyActivity {
    pub created: Vec<u32>,
    pub completed: Vec<u32>,
    /// Three-month running averages. The current month has none.
    pub created_running_avg: Vec<Option<f64>>,
    pub completed_running_avg: Vec<Option<f64>>,
    /// Totals over the last 12 months divided by 12.
    pub avg_created_per_month: f64,
    pub avg_completed_per_month: f64,
    /// The current month scaled up to a full month, averaged with the two
    /// before it.
    pub projected_created_this_month: f64,
    pub projected_completed_this_month: f64,
}

const MONTHS: usize = 13;

impl MonthlyActivity {
    pub fn of(actions: &[ActionTimes], now: Timestamp, clock: &UserClock) -> Self {
        let today = now;
        let months = |size, times: &mut dyn Iterator<Item = Timestamp>| {
            histogram(size, times.map(|at| difference_in_months(today, at)))
        };
        let created = |size| months(size, &mut actions.iter().map(|a| a.created_at));
        let completed = |size| months(size, &mut actions.iter().filter_map(|a| a.completed_at));

        let running_avg = |wide: Vec<u32>| -> Vec<Option<f64>> {
            (0..MONTHS)
                .map(|i| {
                    let window: u32 = wide[i..i + 3].iter().sum();
                    (i > 0).then(|| f64::from(window) / 3.0)
                })
                .collect()
        };

        let year_ago = months_ago_start_of_day(now, 12, clock);
        let in_year = |at: Option<Timestamp>| at.is_some_and(|at| at > year_ago);
        let created_in_year = actions
            .iter()
            .filter(|a| in_year(Some(a.created_at)))
            .count();
        let completed_in_year = actions.iter().filter(|a| in_year(a.completed_at)).count();

        let local = clock.local(now);
        let fraction_of_month = f64::from(local.day()) / f64::from(local.days_in_month());
        let projected = |set: &[u32]| {
            (f64::from(set[0]) / fraction_of_month + f64::from(set[1]) + f64::from(set[2])) / 3.0
        };

        let (created_13, completed_13) = (created(MONTHS), completed(MONTHS));
        Self {
            projected_created_this_month: projected(&created_13),
            projected_completed_this_month: projected(&completed_13),
            created_running_avg: running_avg(created(MONTHS + 3)),
            completed_running_avg: running_avg(completed(MONTHS + 3)),
            avg_created_per_month: created_in_year as f64 / 12.0,
            avg_completed_per_month: completed_in_year as f64 / 12.0,
            created: created_13,
            completed: completed_13,
        }
    }
}

/// Midnight (user's zone) the given number of calendar months ago.
pub fn months_ago_start_of_day(now: Timestamp, months: i64, clock: &UserClock) -> Timestamp {
    let date = clock
        .date(now)
        .checked_sub(months.months())
        .expect("a date within range");
    clock.start_of_day(date)
}

/// Midnight (user's zone) the given number of days ago.
pub fn days_ago_start_of_day(now: Timestamp, days: i64, clock: &UserClock) -> Timestamp {
    let date = clock
        .date(now)
        .checked_sub(days.days())
        .expect("a date within range");
    clock.start_of_day(date)
}

/// Created and completed counts per day. Index 0 is today, 30 is 30 days ago.
#[derive(Debug, Clone, PartialEq)]
pub struct DailyActivity {
    pub created: Vec<u32>,
    pub completed: Vec<u32>,
    /// Totals since midnight 30 days ago, divided by 30.
    pub avg_created_per_day: f64,
    pub avg_completed_per_day: f64,
}

impl DailyActivity {
    pub fn of(actions: &[ActionTimes], now: Timestamp, clock: &UserClock) -> Self {
        let cut_off = days_ago_start_of_day(now, 30, clock);
        let created: Vec<Timestamp> = actions
            .iter()
            .map(|a| a.created_at)
            .filter(|at| *at > cut_off)
            .collect();
        let completed: Vec<Timestamp> = actions
            .iter()
            .filter_map(|a| a.completed_at)
            .filter(|at| *at > cut_off)
            .collect();
        let days = |times: &[Timestamp]| {
            histogram(31, times.iter().map(|at| difference_in_days(now, *at)))
        };
        Self {
            avg_created_per_day: created.len() as f64 / 30.0,
            avg_completed_per_day: completed.len() as f64 / 30.0,
            created: days(&created),
            completed: days(&completed),
        }
    }
}

// ---- week histograms ----

/// Todos counted by a number of weeks. Bucket `i` is "`i` to `i + 1` weeks";
/// the last bucket collects everything beyond.
#[derive(Debug, Clone, PartialEq)]
pub struct WeekHistogram {
    pub counts: Vec<u32>,
    /// Running total as a percentage of all todos counted.
    pub cumulative_percent: Vec<f64>,
}

impl WeekHistogram {
    fn build(per_week: &[u32], max_weeks: i64, limit: usize, total: usize) -> Self {
        let counts = cut_off_with_sum(per_week, limit.min(size(max_weeks)));
        Self {
            cumulative_percent: cumulative_percent(&counts, total),
            counts,
        }
    }

    /// How many weeks completed todos took from creation to completion.
    /// Shows at most 10 weeks before the overflow bucket.
    pub fn completion_time(actions: &[ActionTimes], now: Timestamp) -> Self {
        let completed: Vec<(Timestamp, Timestamp)> = actions
            .iter()
            .filter_map(|a| Some((a.created_at, a.completed_at?)))
            .collect();
        // Rails sizes the chart by how long ago the oldest completion was. A
        // todo that took longer than that falls outside and is not counted.
        let max_weeks = completed
            .iter()
            .map(|(_, completed_at)| *completed_at)
            .min()
            .map_or(1, |oldest| difference_in_weeks(now, oldest));
        let per_week = histogram(
            size(max_weeks) + 1,
            completed
                .iter()
                .map(|(created, done)| difference_in_weeks(*done, *created)),
        );
        Self::build(&per_week, max_weeks, 10, completed.len())
    }

    /// How many weeks ago each of the given open todos was created. Shows at
    /// most 52 weeks before the overflow bucket.
    pub fn running_time(created_at: &[Timestamp], now: Timestamp) -> Self {
        let max_weeks = created_at
            .iter()
            .min()
            .map_or(0, |oldest| difference_in_weeks(now, *oldest));
        let per_week = histogram(
            size(max_weeks) + 1,
            created_at.iter().map(|at| difference_in_weeks(now, *at)),
        );
        Self::build(&per_week, max_weeks, 52, created_at.len())
    }
}

/// The week bucket an open todo falls in on the running-time charts.
pub fn weeks_running(created_at: Timestamp, now: Timestamp) -> i64 {
    difference_in_weeks(now, created_at)
}

/// For each of the past weeks, how many todos were open during it. Index 0 is
/// the current week. `actions` should be those created in the last 53 weeks.
pub fn open_per_week(actions: &[ActionTimes], now: Timestamp) -> Vec<u32> {
    let max_weeks = actions
        .iter()
        .map(|a| a.created_at)
        .min()
        .map_or(0, |at| difference_in_weeks(now, at));
    let all = histogram(
        size(max_weeks) + 1,
        actions.iter().flat_map(|a| {
            let start = difference_in_weeks(now, a.created_at);
            let end = a.completed_at.map_or(0, |at| difference_in_weeks(now, at));
            end..=start
        }),
    );
    let count = 52.min(size(max_weeks));
    (0..count)
        .map(|i| all.get(i).copied().unwrap_or(0))
        .collect()
}

// ---- weekday and hour ----

/// Created and completed counts by weekday (index 0 is Sunday) or by hour.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreatedCompleted {
    pub created: Vec<u32>,
    pub completed: Vec<u32>,
}

/// Counts by day of the week, in the user's zone. The two lists are
/// independent: pass the creation times and the completion times to count.
pub fn by_day_of_week(
    created: &[Timestamp],
    completed: &[Timestamp],
    clock: &UserClock,
) -> CreatedCompleted {
    let weekday = |at: &Timestamp| i64::from(clock.local(*at).weekday().to_sunday_zero_offset());
    CreatedCompleted {
        created: histogram(7, created.iter().map(weekday)),
        completed: histogram(7, completed.iter().map(weekday)),
    }
}

/// Counts by hour of the day, in the user's zone.
pub fn by_hour_of_day(
    created: &[Timestamp],
    completed: &[Timestamp],
    clock: &UserClock,
) -> CreatedCompleted {
    let hour = |at: &Timestamp| i64::from(clock.local(*at).hour());
    CreatedCompleted {
        created: histogram(24, created.iter().map(hour)),
        completed: histogram(24, completed.iter().map(hour)),
    }
}

// ---- tag cloud ----

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TagCount {
    pub name: String,
    pub count: u32,
}

/// Tags with a display size from 0 (least used) to 9.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TagCloud {
    /// Sorted by name, ignoring case.
    pub tags: Vec<TagCount>,
    min: u32,
    divisor: u32,
}

impl TagCloud {
    const LEVELS: u32 = 10;

    pub fn new(mut tags: Vec<TagCount>) -> Self {
        tags.sort_by_key(|tag| tag.name.to_lowercase());
        let min = tags.iter().map(|t| t.count).min().unwrap_or(0);
        let max = tags.iter().map(|t| t.count).max().unwrap_or(0);
        Self {
            tags,
            min,
            divisor: (max - min) / Self::LEVELS + 1,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.tags.is_empty()
    }

    pub fn relative_size(&self, count: u32) -> u32 {
        count.saturating_sub(self.min) / self.divisor
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ts(text: &str) -> Timestamp {
        text.parse().unwrap()
    }

    fn done(created: &str, completed: &str) -> ActionTimes {
        ActionTimes {
            created_at: ts(created),
            completed_at: Some(ts(completed)),
        }
    }

    fn open(created: &str) -> ActionTimes {
        ActionTimes {
            created_at: ts(created),
            completed_at: None,
        }
    }

    // ---- ports of test/models/time_to_complete_test.rb ----

    const NOW: &str = "2013-01-02T03:04:05Z";

    fn fake_tasks() -> Vec<ActionTimes> {
        vec![
            done("2012-12-31T00:00:00Z", NOW),
            done("2012-12-29T00:00:00Z", NOW),
            done("2012-12-27T00:00:00Z", NOW),
        ]
    }

    #[test]
    fn empty_time_to_complete() {
        let ttc = TimeToComplete::of(&[]);
        assert_eq!((ttc.min, ttc.max, ttc.avg), (0.0, 0.0, 0.0));
        assert_eq!(ttc.min_text(), "00:00:00");
    }

    #[test]
    fn minimum_maximum_and_average() {
        let ttc = TimeToComplete::of(&fake_tasks());
        assert_eq!(ttc.min, 2.1);
        assert_eq!(ttc.max, 6.1);
        assert_eq!(ttc.avg, 4.1);
        assert_eq!(ttc.min_text(), "2 days 03:04:05");
    }

    #[test]
    fn min_text_with_less_than_a_day() {
        let ttc = TimeToComplete::of(&[done("2013-01-02T00:00:00Z", NOW)]);
        assert_eq!(ttc.min_text(), "03:04:05");
    }

    #[test]
    fn rounding() {
        let ttc = TimeToComplete::of(&[done("2012-12-31T08:00:00Z", NOW)]);
        assert_eq!((ttc.avg, ttc.min, ttc.max), (1.8, 1.8, 1.8));
    }

    #[test]
    fn min_text_with_almost_three_days() {
        let ttc = TimeToComplete::of(&[done("2012-12-30T08:00:00Z", NOW)]);
        assert_eq!(ttc.min, 2.8);
        assert_eq!(ttc.min_text(), "2 days 19:04:05");
    }

    #[test]
    fn open_todos_do_not_count_toward_time_to_complete() {
        let mut tasks = fake_tasks();
        tasks.push(open("2010-01-01T00:00:00Z"));
        assert_eq!(TimeToComplete::of(&tasks).avg, 4.1);
    }

    // ---- ports of test/models/tag_cloud_test.rb ----

    fn tag(name: &str, count: u32) -> TagCount {
        TagCount {
            name: name.into(),
            count,
        }
    }

    #[test]
    fn tags_get_sorted_alphabetically() {
        let cloud = TagCloud::new(vec![tag("bee", 1), tag("See", 10), tag("aye", 100)]);
        let names: Vec<&str> = cloud.tags.iter().map(|t| t.name.as_str()).collect();
        assert_eq!(names, ["aye", "bee", "See"]);
    }

    #[test]
    fn tag_relative_size() {
        let cloud = TagCloud::new(vec![tag("bee", 1), tag("See", 10), tag("aye", 100)]);
        assert_eq!(cloud.relative_size(1), 0);
        assert_eq!(cloud.relative_size(50), 4);
        assert_eq!(cloud.relative_size(100), 9);
    }

    #[test]
    fn empty_tags() {
        assert!(TagCloud::new(vec![]).is_empty());
        assert!(!TagCloud::new(vec![tag("Tag", 1)]).is_empty());
        assert_eq!(
            TagCloud::new(vec![]).relative_size(5),
            5,
            "nothing to scale against"
        );
    }

    // ---- bucketing ----

    #[test]
    fn differences_use_utc_calendar_dates() {
        let late = ts("2026-03-11T23:59:59Z");
        let early_next_day = ts("2026-03-12T00:00:01Z");
        assert_eq!(
            difference_in_days(early_next_day, late),
            1,
            "two seconds, but a date apart"
        );
        assert_eq!(difference_in_days(late, ts("2026-03-11T00:00:00Z")), 0);
        assert_eq!(
            difference_in_weeks(ts("2026-03-11T00:00:00Z"), ts("2026-03-05T00:00:00Z")),
            0
        );
        assert_eq!(
            difference_in_weeks(ts("2026-03-11T00:00:00Z"), ts("2026-03-04T00:00:00Z")),
            1
        );
        assert_eq!(
            difference_in_months(ts("2026-03-01T00:00:00Z"), ts("2026-02-28T00:00:00Z")),
            1
        );
        assert_eq!(
            difference_in_months(ts("2026-03-31T00:00:00Z"), ts("2025-03-01T00:00:00Z")),
            12
        );
    }

    #[test]
    fn daily_activity() {
        let now = ts("2026-03-11T15:30:45Z");
        let actions = [
            done("2026-03-11T08:00:00Z", "2026-03-11T09:00:00Z"), // created and done today
            done("2026-03-01T08:00:00Z", "2026-03-10T09:00:00Z"), // 10 days ago, done yesterday
            open("2026-02-09T12:00:00Z"),                         // exactly 30 days ago
            open("2026-02-08T12:00:00Z"),                         // 31 days ago: outside
            done("2025-01-01T00:00:00Z", "2025-06-01T00:00:00Z"), // long ago
        ];
        let activity = DailyActivity::of(&actions, now, &UserClock::utc());
        assert_eq!(activity.created.len(), 31);
        assert_eq!(activity.created[0], 1);
        assert_eq!(activity.created[10], 1);
        assert_eq!(activity.created[30], 1);
        assert_eq!(activity.created.iter().sum::<u32>(), 3);
        assert_eq!(activity.completed[0], 1);
        assert_eq!(activity.completed[1], 1);
        assert_eq!(activity.completed.iter().sum::<u32>(), 2);
        assert_eq!(activity.avg_created_per_day, 3.0 / 30.0);
        assert_eq!(activity.avg_completed_per_day, 2.0 / 30.0);
    }

    #[test]
    fn monthly_activity() {
        let now = ts("2026-03-16T12:00:00Z"); // day 16 of 31
        let actions = [
            done("2026-03-02T00:00:00Z", "2026-03-03T00:00:00Z"),
            open("2026-03-05T00:00:00Z"),
            done("2026-02-10T00:00:00Z", "2026-03-01T00:00:00Z"),
            open("2026-01-20T00:00:00Z"),
            open("2025-03-20T00:00:00Z"), // 12 months ago, and after the 12-month cut-off
            open("2025-03-10T00:00:00Z"), // 12 months ago, before the cut-off
            open("2025-01-01T00:00:00Z"), // 14 months ago: only in the running average
        ];
        let activity = MonthlyActivity::of(&actions, now, &UserClock::utc());
        assert_eq!(activity.created.len(), 13);
        assert_eq!(activity.created[..3], [2, 1, 1]);
        assert_eq!(activity.created[12], 2);
        assert_eq!(activity.completed[..2], [2, 0]);
        assert_eq!(activity.avg_created_per_month, 5.0 / 12.0);
        assert_eq!(activity.avg_completed_per_month, 2.0 / 12.0);

        assert_eq!(activity.created_running_avg[0], None);
        assert_eq!(activity.created_running_avg[1], Some(2.0 / 3.0)); // months 1, 2, 3
        assert_eq!(activity.created_running_avg[12], Some(1.0)); // months 12, 13, 14: 2 + 0 + 1

        // 2 so far in 16 of 31 days scales to 3.875; with 1 and 1 that averages 1.958...
        let expected = (2.0 * 31.0 / 16.0 + 1.0 + 1.0) / 3.0;
        assert!((activity.projected_created_this_month - expected).abs() < 1e-9);
    }

    #[test]
    fn completion_time_histogram() {
        let now = ts("2026-03-11T15:30:45Z");
        let actions = [
            done("2026-03-01T00:00:00Z", "2026-03-02T00:00:00Z"), // same week
            done("2026-02-01T00:00:00Z", "2026-02-10T00:00:00Z"), // 1 week
            done("2025-12-01T00:00:00Z", "2025-12-31T00:00:00Z"), // 4 weeks; completed 10 weeks ago
            open("2026-01-01T00:00:00Z"),
        ];
        let histogram = WeekHistogram::completion_time(&actions, now);
        // The oldest completion was 10 weeks ago, so 10 buckets plus overflow.
        assert_eq!(histogram.counts, [1, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0]);
        let last = *histogram.cumulative_percent.last().unwrap();
        assert!((last - 100.0).abs() < 1e-9);
        assert!((histogram.cumulative_percent[0] - 100.0 / 3.0).abs() < 1e-9);
    }

    #[test]
    fn completion_time_with_nothing_completed() {
        let histogram = WeekHistogram::completion_time(&[], ts("2026-03-11T00:00:00Z"));
        assert_eq!(histogram.counts, [0, 0]);
        assert_eq!(histogram.cumulative_percent, [0.0, 0.0]);
    }

    #[test]
    fn running_time_histogram_folds_old_todos_into_the_last_bucket() {
        let now = ts("2026-03-11T15:30:45Z");
        let created = [
            ts("2026-03-10T00:00:00Z"), // week 0
            ts("2026-03-01T00:00:00Z"), // week 1
            ts("2024-01-01T00:00:00Z"), // 114 weeks
            ts("2023-06-01T00:00:00Z"), // 145 weeks
        ];
        let histogram = WeekHistogram::running_time(&created, now);
        assert_eq!(histogram.counts.len(), 53);
        assert_eq!(histogram.counts[..2], [1, 1]);
        assert_eq!(histogram.counts[52], 2);
        assert_eq!(histogram.cumulative_percent[52], 100.0);
        assert_eq!(weeks_running(created[2], now), 114);

        let empty = WeekHistogram::running_time(&[], now);
        assert_eq!(empty.counts, [0]);
    }

    #[test]
    fn open_per_week_counts_each_week_a_todo_was_open() {
        let now = ts("2026-03-11T15:30:45Z");
        let actions = [
            open("2026-02-18T00:00:00Z"), // weeks 3 down to 0
            done("2026-02-18T00:00:00Z", "2026-02-26T00:00:00Z"), // weeks 3 and 2 (done 1 week ago -> 1)
        ];
        // Completed 13 days ago is week 1, so the second covers weeks 3, 2, 1.
        assert_eq!(open_per_week(&actions, now), [1, 2, 2]);
        assert!(open_per_week(&[], now).is_empty());
    }

    #[test]
    fn weekday_and_hour_follow_the_users_zone() {
        // Saturday 23:30 UTC is Sunday 08:30 in Tokyo.
        let created = [ts("2026-03-07T23:30:00Z")];
        let completed = [ts("2026-03-08T01:00:00Z")];
        let utc = by_day_of_week(&created, &completed, &UserClock::utc());
        assert_eq!(utc.created[6], 1);
        assert_eq!(utc.completed[0], 1);
        let tokyo_clock = UserClock::from_zone_name("Asia/Tokyo").unwrap();
        let tokyo = by_day_of_week(&created, &completed, &tokyo_clock);
        assert_eq!(tokyo.created[0], 1);
        assert_eq!(
            by_hour_of_day(&created, &completed, &tokyo_clock).created[8],
            1
        );
        assert_eq!(
            by_hour_of_day(&created, &completed, &UserClock::utc()).created[23],
            1
        );
    }
}
