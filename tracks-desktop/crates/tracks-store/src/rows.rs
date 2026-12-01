//! Reading rows into domain types.
//!
//! Rows are read in two steps: SQLite types first, then domain types. The
//! second step can fail on a bad state or timestamp and reports which row and
//! column were at fault.

use jiff::Timestamp;
use rusqlite::{Connection, OptionalExtension, Row};
use tracks_core::recurrence::{DayInMonth, Ends, Pattern, Recurrence, Target, WeekdaySet};
use tracks_core::{Context, Project, RecurringTodo, Todo, UserClock, time};

use crate::{Result, StoreError};

pub(crate) fn timestamp(
    table: &'static str,
    column: &'static str,
    id: i64,
    text: &str,
) -> Result<Timestamp> {
    time::from_db(text).map_err(|e| StoreError::bad_timestamp(table, column, id, e))
}

fn optional_timestamp(
    table: &'static str,
    column: &'static str,
    id: i64,
    text: Option<String>,
) -> Result<Option<Timestamp>> {
    text.map(|text| timestamp(table, column, id, &text))
        .transpose()
}

// ---- contexts ----

pub(crate) const CONTEXT_COLUMNS: &str = "id, name, position, state, created_at, updated_at";

pub(crate) struct RawContext {
    id: i64,
    name: String,
    position: i64,
    state: String,
    created_at: String,
    updated_at: String,
}

impl RawContext {
    pub(crate) fn read(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: row.get(0)?,
            name: row.get(1)?,
            position: row.get(2)?,
            state: row.get(3)?,
            created_at: row.get(4)?,
            updated_at: row.get(5)?,
        })
    }

    pub(crate) fn into_context(self) -> Result<Context> {
        const TABLE: &str = "contexts";
        let id = self.id;
        Ok(Context {
            id,
            name: self.name,
            position: self.position,
            state: self
                .state
                .parse()
                .map_err(|e| StoreError::bad_state(TABLE, id, e))?,
            created_at: timestamp(TABLE, "created_at", id, &self.created_at)?,
            updated_at: timestamp(TABLE, "updated_at", id, &self.updated_at)?,
        })
    }
}

pub(crate) fn load_context(conn: &Connection, id: i64) -> Result<Context> {
    let sql = format!("SELECT {CONTEXT_COLUMNS} FROM contexts WHERE id = ?1");
    conn.query_row(&sql, [id], RawContext::read)
        .optional()?
        .ok_or(StoreError::NotFound {
            kind: "context",
            id,
        })?
        .into_context()
}

// ---- projects ----

pub(crate) const PROJECT_COLUMNS: &str = "id, name, description, position, state, \
     default_context_id, default_tags, completed_at, last_reviewed, created_at, updated_at";

pub(crate) struct RawProject {
    id: i64,
    name: String,
    description: Option<String>,
    position: i64,
    state: String,
    default_context_id: Option<i64>,
    default_tags: Option<String>,
    completed_at: Option<String>,
    last_reviewed: Option<String>,
    created_at: String,
    updated_at: String,
}

impl RawProject {
    pub(crate) fn read(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: row.get(0)?,
            name: row.get(1)?,
            description: row.get(2)?,
            position: row.get(3)?,
            state: row.get(4)?,
            default_context_id: row.get(5)?,
            default_tags: row.get(6)?,
            completed_at: row.get(7)?,
            last_reviewed: row.get(8)?,
            created_at: row.get(9)?,
            updated_at: row.get(10)?,
        })
    }

    pub(crate) fn into_project(self) -> Result<Project> {
        const TABLE: &str = "projects";
        let id = self.id;
        Ok(Project {
            id,
            name: self.name,
            description: self.description,
            position: self.position,
            state: self
                .state
                .parse()
                .map_err(|e| StoreError::bad_state(TABLE, id, e))?,
            default_context_id: self.default_context_id,
            default_tags: self.default_tags,
            completed_at: optional_timestamp(TABLE, "completed_at", id, self.completed_at)?,
            last_reviewed: optional_timestamp(TABLE, "last_reviewed", id, self.last_reviewed)?,
            created_at: timestamp(TABLE, "created_at", id, &self.created_at)?,
            updated_at: timestamp(TABLE, "updated_at", id, &self.updated_at)?,
        })
    }
}

pub(crate) fn load_project(conn: &Connection, id: i64) -> Result<Project> {
    let sql = format!("SELECT {PROJECT_COLUMNS} FROM projects WHERE id = ?1");
    conn.query_row(&sql, [id], RawProject::read)
        .optional()?
        .ok_or(StoreError::NotFound {
            kind: "project",
            id,
        })?
        .into_project()
}

// ---- todos ----

pub(crate) const TODO_COLUMNS: &str = "todos.id, todos.context_id, todos.project_id, \
     todos.description, todos.notes, todos.state, todos.starred, todos.due, todos.show_from, \
     todos.completed_at, todos.recurring_todo_id, todos.created_at, todos.updated_at";

pub(crate) struct RawTodo {
    id: i64,
    context_id: i64,
    project_id: Option<i64>,
    description: String,
    notes: Option<String>,
    state: String,
    starred: bool,
    due: Option<String>,
    show_from: Option<String>,
    completed_at: Option<String>,
    recurring_todo_id: Option<i64>,
    created_at: String,
    updated_at: String,
}

impl RawTodo {
    pub(crate) fn read(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: row.get(0)?,
            context_id: row.get(1)?,
            project_id: row.get(2)?,
            description: row.get(3)?,
            notes: row.get(4)?,
            state: row.get(5)?,
            starred: row.get(6)?,
            due: row.get(7)?,
            show_from: row.get(8)?,
            completed_at: row.get(9)?,
            recurring_todo_id: row.get(10)?,
            created_at: row.get(11)?,
            updated_at: row.get(12)?,
        })
    }

    pub(crate) fn into_todo(self) -> Result<Todo> {
        const TABLE: &str = "todos";
        let id = self.id;
        Ok(Todo {
            id,
            context_id: self.context_id,
            project_id: self.project_id,
            description: self.description,
            notes: self.notes,
            state: self
                .state
                .parse()
                .map_err(|e| StoreError::bad_state(TABLE, id, e))?,
            starred: self.starred,
            due: optional_timestamp(TABLE, "due", id, self.due)?,
            show_from: optional_timestamp(TABLE, "show_from", id, self.show_from)?,
            completed_at: optional_timestamp(TABLE, "completed_at", id, self.completed_at)?,
            recurring_todo_id: self.recurring_todo_id,
            created_at: timestamp(TABLE, "created_at", id, &self.created_at)?,
            updated_at: timestamp(TABLE, "updated_at", id, &self.updated_at)?,
        })
    }
}

pub(crate) fn load_todo(conn: &Connection, id: i64) -> Result<Todo> {
    let sql = format!("SELECT {TODO_COLUMNS} FROM todos WHERE todos.id = ?1");
    conn.query_row(&sql, [id], RawTodo::read)
        .optional()?
        .ok_or(StoreError::NotFound { kind: "todo", id })?
        .into_todo()
}

/// Run a todo query and convert every row.
pub(crate) fn query_todos(
    conn: &Connection,
    sql: &str,
    params: impl rusqlite::Params,
) -> Result<Vec<Todo>> {
    let mut stmt = conn.prepare(sql)?;
    let raw = stmt
        .query_map(params, RawTodo::read)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    raw.into_iter().map(RawTodo::into_todo).collect()
}

// ---- recurring todos ----

pub(crate) const RECURRING_COLUMNS: &str = "id, context_id, project_id, description, notes, \
     state, start_from, ends_on, end_date, number_of_occurrences, occurrences_count, target, \
     show_from_delta, show_always, period, interval, only_work_days, weekdays, by_weekday, \
     day_of_month, month, ordinal, weekday, completed_at, created_at, updated_at";

pub(crate) struct RawRecurring {
    id: i64,
    context_id: i64,
    project_id: Option<i64>,
    description: String,
    notes: Option<String>,
    state: String,
    start_from: Option<String>,
    ends_on: String,
    end_date: Option<String>,
    number_of_occurrences: Option<i64>,
    occurrences_count: i64,
    target: String,
    show_from_delta: Option<i64>,
    show_always: bool,
    period: String,
    interval: Option<i64>,
    only_work_days: bool,
    weekdays: Option<String>,
    by_weekday: bool,
    day_of_month: Option<i64>,
    month: Option<i64>,
    ordinal: Option<i64>,
    weekday: Option<i64>,
    completed_at: Option<String>,
    created_at: String,
    updated_at: String,
}

const RECURRING: &str = "recurring_todos";

impl RawRecurring {
    pub(crate) fn read(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: row.get(0)?,
            context_id: row.get(1)?,
            project_id: row.get(2)?,
            description: row.get(3)?,
            notes: row.get(4)?,
            state: row.get(5)?,
            start_from: row.get(6)?,
            ends_on: row.get(7)?,
            end_date: row.get(8)?,
            number_of_occurrences: row.get(9)?,
            occurrences_count: row.get(10)?,
            target: row.get(11)?,
            show_from_delta: row.get(12)?,
            show_always: row.get(13)?,
            period: row.get(14)?,
            interval: row.get(15)?,
            only_work_days: row.get(16)?,
            weekdays: row.get(17)?,
            by_weekday: row.get(18)?,
            day_of_month: row.get(19)?,
            month: row.get(20)?,
            ordinal: row.get(21)?,
            weekday: row.get(22)?,
            completed_at: row.get(23)?,
            created_at: row.get(24)?,
            updated_at: row.get(25)?,
        })
    }

    pub(crate) fn into_recurring(self, clock: &UserClock) -> Result<RecurringTodo> {
        let id = self.id;
        let recurrence = Recurrence {
            start_from: optional_timestamp(RECURRING, "start_from", id, self.start_from.clone())?
                .map(|ts| clock.local(ts)),
            ends: self.ends(clock)?,
            target: self.target()?,
            pattern: self.pattern()?,
        };
        Ok(RecurringTodo {
            id,
            context_id: self.context_id,
            project_id: self.project_id,
            description: self.description,
            notes: self.notes,
            state: self
                .state
                .parse()
                .map_err(|e| StoreError::bad_state(RECURRING, id, e))?,
            recurrence,
            occurrences_count: u32::try_from(self.occurrences_count)
                .map_err(|e| StoreError::invalid(RECURRING, "occurrences_count", id, e))?,
            completed_at: optional_timestamp(RECURRING, "completed_at", id, self.completed_at)?,
            created_at: timestamp(RECURRING, "created_at", id, &self.created_at)?,
            updated_at: timestamp(RECURRING, "updated_at", id, &self.updated_at)?,
        })
    }

    fn missing(&self, column: &'static str) -> StoreError {
        StoreError::invalid(
            RECURRING,
            column,
            self.id,
            "required for this recurrence but empty",
        )
    }

    fn day_in_month(&self) -> Result<DayInMonth> {
        let id = self.id;
        if self.by_weekday {
            let ordinal = self.ordinal.ok_or_else(|| self.missing("ordinal"))?;
            let weekday = self.weekday.ok_or_else(|| self.missing("weekday"))?;
            DayInMonth::relative(ordinal, weekday)
                .map_err(|e| StoreError::invalid(RECURRING, "ordinal", id, e))
        } else {
            let day = self
                .day_of_month
                .ok_or_else(|| self.missing("day_of_month"))?;
            DayInMonth::fixed(day)
                .map_err(|e| StoreError::invalid(RECURRING, "day_of_month", id, e))
        }
    }

    fn pattern(&self) -> Result<Pattern> {
        let id = self.id;
        let interval = || self.interval.ok_or_else(|| self.missing("interval"));
        let bad = |column, e: tracks_core::recurrence::RecurrenceError| {
            StoreError::invalid(RECURRING, column, id, e)
        };
        match self.period.as_str() {
            "daily" if self.only_work_days => Ok(Pattern::WorkDays),
            "daily" => Pattern::every_n_days(interval()?).map_err(|e| bad("interval", e)),
            "weekly" => {
                let mask = self
                    .weekdays
                    .as_deref()
                    .ok_or_else(|| self.missing("weekdays"))?;
                let days = WeekdaySet::from_mask(mask).map_err(|e| bad("weekdays", e))?;
                Pattern::weekly(interval()?, days).map_err(|e| bad("interval", e))
            }
            "monthly" => {
                Pattern::monthly(interval()?, self.day_in_month()?).map_err(|e| bad("interval", e))
            }
            "yearly" => {
                let month = self.month.ok_or_else(|| self.missing("month"))?;
                Pattern::yearly(month, self.day_in_month()?).map_err(|e| bad("month", e))
            }
            other => Err(StoreError::invalid(
                RECURRING,
                "period",
                id,
                format!("unknown {other:?}"),
            )),
        }
    }

    fn target(&self) -> Result<Target> {
        match self.target.as_str() {
            "show_from_date" => Ok(Target::ShowFromDate),
            "due_date" => {
                // "Show always" wins over a stored number of days, as in Rails.
                let days = if self.show_always {
                    None
                } else {
                    self.show_from_delta
                };
                Target::due_date(days)
                    .map_err(|e| StoreError::invalid(RECURRING, "show_from_delta", self.id, e))
            }
            other => Err(StoreError::invalid(
                RECURRING,
                "target",
                self.id,
                format!("unknown {other:?}"),
            )),
        }
    }

    fn ends(&self, clock: &UserClock) -> Result<Ends> {
        let id = self.id;
        match self.ends_on.as_str() {
            "no_end_date" => Ok(Ends::Never),
            "ends_on_number_of_times" => {
                let n = self
                    .number_of_occurrences
                    .ok_or_else(|| self.missing("number_of_occurrences"))?;
                Ends::after_occurrences(n)
                    .map_err(|e| StoreError::invalid(RECURRING, "number_of_occurrences", id, e))
            }
            "ends_on_end_date" => {
                let end = optional_timestamp(RECURRING, "end_date", id, self.end_date.clone())?
                    .ok_or_else(|| self.missing("end_date"))?;
                Ok(Ends::OnDate(clock.local(end)))
            }
            other => Err(StoreError::invalid(
                RECURRING,
                "ends_on",
                id,
                format!("unknown {other:?}"),
            )),
        }
    }
}

pub(crate) fn load_recurring(
    conn: &Connection,
    id: i64,
    clock: &UserClock,
) -> Result<RecurringTodo> {
    let sql = format!("SELECT {RECURRING_COLUMNS} FROM recurring_todos WHERE id = ?1");
    conn.query_row(&sql, [id], RawRecurring::read)
        .optional()?
        .ok_or(StoreError::NotFound {
            kind: "recurring todo",
            id,
        })?
        .into_recurring(clock)
}
