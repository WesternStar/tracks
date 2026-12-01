//! The recurring todo form: turning what was typed into a recurrence, turning
//! a stored series back into form fields, and describing a pattern in words.

use anyhow::{Context as _, Result, bail};
use jiff::Timestamp;
use jiff::civil::{Date, Weekday};
use tracks_core::recurrence::{DayInMonth, Ends, Pattern, Recurrence, Target, WeekdaySet};
use tracks_core::{RecurringTodo, Todo};
use tracks_store::{NewRecurringTodo, Store};

use crate::forms::{filled, parse_date, resolve_context, resolve_project};

pub const WEEKDAYS: [&str; 7] = [
    "Sunday",
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
];
pub const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];
pub const ORDINALS: [&str; 5] = ["first", "second", "third", "fourth", "last"];

/// The form's fields as typed. Numbers and dates are text until submitted.
///
/// `every` is the interval for the daily, weekly and monthly periods. The
/// day-in-month fields are shared by the monthly and yearly periods.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecurringForm {
    pub description: String,
    pub notes: String,
    pub context: String,
    pub project: String,
    pub tags: String,
    /// `daily`, `weekly`, `monthly` or `yearly`.
    pub period: String,
    pub every: String,
    pub work_days_only: bool,
    /// Sunday first.
    pub weekdays: [bool; 7],
    /// False: a fixed day of the month. True: "the second Tuesday".
    pub by_weekday: bool,
    pub day: String,
    /// 1 to 4, or 5 for last.
    pub ordinal: String,
    /// 0 is Sunday.
    pub weekday: String,
    /// 1 to 12; yearly only.
    pub month: String,
    pub start_from: String,
    /// `never`, `times` or `date`.
    pub ends: String,
    pub ends_times: String,
    pub ends_date: String,
    /// `due` or `show_from`: which date of the generated todo the pattern sets.
    pub target: String,
    /// With a due date: show the todo this many days ahead. Blank shows it at once.
    pub show_days_before: String,
}

impl Default for RecurringForm {
    fn default() -> Self {
        Self {
            description: String::new(),
            notes: String::new(),
            context: String::new(),
            project: String::new(),
            tags: String::new(),
            period: "daily".into(),
            every: "1".into(),
            work_days_only: false,
            weekdays: [false; 7],
            by_weekday: false,
            day: "1".into(),
            ordinal: "1".into(),
            weekday: "1".into(),
            month: "1".into(),
            start_from: String::new(),
            ends: "never".into(),
            ends_times: String::new(),
            ends_date: String::new(),
            target: "due".into(),
            show_days_before: String::new(),
        }
    }
}

fn number(label: &str, text: &str) -> Result<i64> {
    text.trim()
        .parse()
        .with_context(|| format!("{label} is not a whole number: {text:?}"))
}

fn sunday_index(day: Weekday) -> usize {
    day.to_sunday_zero_offset() as usize
}

impl RecurringForm {
    fn day_in_month(&self) -> Result<DayInMonth> {
        Ok(if self.by_weekday {
            DayInMonth::relative(
                number("which", &self.ordinal)?,
                number("weekday", &self.weekday)?,
            )?
        } else {
            DayInMonth::fixed(number("day of the month", &self.day)?)?
        })
    }

    /// The recurrence the form describes.
    pub fn recurrence(&self) -> Result<Recurrence> {
        let every = || number("the interval", &self.every);
        let pattern = match self.period.as_str() {
            "daily" if self.work_days_only => Pattern::WorkDays,
            "daily" => Pattern::every_n_days(every()?)?,
            "weekly" => {
                let chosen = Weekday::Sunday
                    .cycle_forward()
                    .take(7)
                    .filter(|day| self.weekdays[sunday_index(*day)]);
                Pattern::weekly(every()?, WeekdaySet::new(chosen)?)?
            }
            "monthly" => Pattern::monthly(every()?, self.day_in_month()?)?,
            "yearly" => Pattern::yearly(number("month", &self.month)?, self.day_in_month()?)?,
            other => bail!("unknown period {other:?}"),
        };
        let midnight = |date: Date| date.at(0, 0, 0, 0);
        let ends = match self.ends.as_str() {
            "never" => Ends::Never,
            "times" => Ends::after_occurrences(number("the number of times", &self.ends_times)?)?,
            "date" => Ends::OnDate(midnight(
                parse_date("the end date", &self.ends_date)?.context("an end date is needed")?,
            )),
            other => bail!("unknown ending {other:?}"),
        };
        let target = match self.target.as_str() {
            "due" => Target::due_date(
                filled(&self.show_days_before)
                    .map(|text| number("days shown before due", &text))
                    .transpose()?,
            )?,
            "show_from" => Target::ShowFromDate,
            other => bail!("unknown target {other:?}"),
        };
        Ok(Recurrence {
            start_from: parse_date("the start date", &self.start_from)?.map(midnight),
            ends,
            target,
            pattern,
        })
    }

    /// The form that reproduces a stored series.
    pub fn from_series(store: &Store, series: &RecurringTodo) -> Self {
        let mut form = Self {
            description: series.description.clone(),
            notes: series.notes.clone().unwrap_or_default(),
            context: store
                .context(series.context_id)
                .map(|c| c.name)
                .unwrap_or_default(),
            project: series
                .project_id
                .and_then(|id| store.project(id).ok())
                .map(|p| p.name)
                .unwrap_or_default(),
            tags: store
                .recurring_todo_tags(series.id)
                .unwrap_or_default()
                .join(", "),
            ..Self::default()
        };
        let r = &series.recurrence;
        let set_day = |form: &mut Self, day: DayInMonth| match day {
            DayInMonth::Fixed(day) => form.day = day.to_string(),
            DayInMonth::Relative { ordinal, weekday } => {
                form.by_weekday = true;
                form.ordinal = ordinal.number().to_string();
                form.weekday = sunday_index(weekday).to_string();
            }
        };
        form.period = r.pattern.period().to_owned();
        match r.pattern {
            Pattern::EveryNDays(n) => form.every = n.to_string(),
            Pattern::WorkDays => form.work_days_only = true,
            Pattern::Weekly { interval, days } => {
                form.every = interval.to_string();
                for day in Weekday::Sunday.cycle_forward().take(7) {
                    form.weekdays[sunday_index(day)] = days.contains(day);
                }
            }
            Pattern::Monthly { interval, day } => {
                form.every = interval.to_string();
                set_day(&mut form, day);
            }
            Pattern::Yearly { month, day } => {
                form.month = month.to_string();
                set_day(&mut form, day);
            }
        }
        form.start_from = r
            .start_from
            .map(|at| at.date().to_string())
            .unwrap_or_default();
        match r.ends {
            Ends::Never => {}
            Ends::AfterOccurrences(n) => {
                form.ends = "times".into();
                form.ends_times = n.to_string();
            }
            Ends::OnDate(at) => {
                form.ends = "date".into();
                form.ends_date = at.date().to_string();
            }
        }
        match r.target {
            Target::DueDate { show_days_before } => {
                form.show_days_before = show_days_before
                    .map(|days| days.to_string())
                    .unwrap_or_default();
            }
            Target::ShowFromDate => form.target = "show_from".into(),
        }
        form
    }

    fn series(&self, store: &mut Store, now: Timestamp) -> Result<NewRecurringTodo> {
        let recurrence = self.recurrence()?;
        if self.description.trim().is_empty() {
            bail!("description can't be blank");
        }
        if filled(&self.context).is_none() {
            bail!("a recurring todo needs a context");
        }
        let project = resolve_project(store, &self.project, now)?;
        let context_id = resolve_context(store, &self.context, project.as_ref(), now)?;
        Ok(NewRecurringTodo {
            description: self.description.trim().to_owned(),
            notes: filled(&self.notes),
            context_id,
            project_id: project.map(|project| project.id),
            recurrence,
            tags: filled(&self.tags),
        })
    }
}

/// Create the series and its first todo.
pub fn add_recurring(
    store: &mut Store,
    form: &RecurringForm,
    now: Timestamp,
) -> Result<(RecurringTodo, Todo)> {
    let new = form.series(store, now)?;
    Ok(store.create_recurring_todo(new, now)?)
}

pub fn save_recurring(
    store: &mut Store,
    id: i64,
    form: &RecurringForm,
    now: Timestamp,
) -> Result<RecurringTodo> {
    let edit = form.series(store, now)?;
    Ok(store.update_recurring_todo(id, edit, now)?)
}

fn every(n: u32, unit: &str) -> String {
    match n {
        1 => format!("Every {unit}"),
        n => format!("Every {n} {unit}s"),
    }
}

fn day_words(day: DayInMonth) -> String {
    match day {
        DayInMonth::Fixed(day) => format!("day {day}"),
        DayInMonth::Relative { ordinal, weekday } => format!(
            "the {} {}",
            ORDINALS[ordinal.number() as usize - 1],
            WEEKDAYS[sunday_index(weekday)]
        ),
    }
}

/// A recurrence in words, such as "Every 2 weeks on Monday, Friday, 5 times".
pub fn describe(r: &Recurrence, format_date: impl Fn(Date) -> String) -> String {
    let mut text = match r.pattern {
        Pattern::EveryNDays(n) => every(n, "day"),
        Pattern::WorkDays => "Every work day".to_owned(),
        Pattern::Weekly { interval, days } => {
            let names: Vec<&str> = Weekday::Sunday
                .cycle_forward()
                .take(7)
                .filter(|day| days.contains(*day))
                .map(|day| WEEKDAYS[sunday_index(day)])
                .collect();
            format!("{} on {}", every(interval, "week"), names.join(", "))
        }
        Pattern::Monthly { interval, day } => {
            format!("{} on {}", every(interval, "month"), day_words(day))
        }
        Pattern::Yearly { month, day } => {
            let month = MONTHS[month as usize - 1];
            match day {
                DayInMonth::Fixed(day) => format!("Every year on {day} {month}"),
                relative => format!("Every year on {} of {month}", day_words(relative)),
            }
        }
    };
    if let Some(start) = r.start_from {
        text.push_str(&format!(", from {}", format_date(start.date())));
    }
    match r.ends {
        Ends::Never => {}
        Ends::AfterOccurrences(1) => text.push_str(", once"),
        Ends::AfterOccurrences(n) => text.push_str(&format!(", {n} times")),
        Ends::OnDate(end) => text.push_str(&format!(", until {}", format_date(end.date()))),
    }
    text
}
