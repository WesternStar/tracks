//! Recurring todos: creating a series and generating its todos. Port of
//! `lib/todo_from_recurring_todo.rb`, `TodosController#check_for_next_todo`
//! and the state machine in `app/models/recurring_todo.rb`.

use jiff::civil::DateTime;
use jiff::{Timestamp, ToSpan};
use rusqlite::{Connection, params};
use tracks_core::recurrence::{DayInMonth, Ends, Pattern, Recurrence, Target, weekday_number};
use tracks_core::tags::parse_tag_list;
use tracks_core::todo::{initial_state, validate_text};
use tracks_core::{RecurringState, RecurringTodo, Todo, UserClock, time};

use crate::prefs::load_clock;
use crate::rows::{
    RECURRING_COLUMNS, RawRecurring, load_context, load_project, load_recurring, load_todo,
};
use crate::tags::{Tagged, delete_unused_tags, replace_tags, tag_names};
use crate::todos::{TodoInsert, insert_todo};
use crate::{Result, Store, StoreError};

/// Rails limits a recurring todo's description to 100 characters, shorter than
/// the 300 allowed for an ordinary todo.
pub const MAX_RECURRING_DESCRIPTION_LENGTH: usize = 100;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewRecurringTodo {
    pub description: String,
    pub notes: Option<String>,
    pub context_id: i64,
    pub project_id: Option<i64>,
    /// Dates inside are wall-clock values in the user's time zone.
    pub recurrence: Recurrence,
    /// Comma-separated; copied to every generated todo.
    pub tags: Option<String>,
}

/// The pattern-specific columns for one recurrence.
struct PatternColumns {
    interval: Option<i64>,
    only_work_days: bool,
    weekdays: Option<String>,
    by_weekday: bool,
    day_of_month: Option<i64>,
    month: Option<i64>,
    ordinal: Option<i64>,
    weekday: Option<i64>,
}

impl PatternColumns {
    fn of(pattern: Pattern) -> Self {
        let mut columns = Self {
            interval: None,
            only_work_days: false,
            weekdays: None,
            by_weekday: false,
            day_of_month: None,
            month: None,
            ordinal: None,
            weekday: None,
        };
        let set_day = |columns: &mut Self, day: DayInMonth| match day {
            DayInMonth::Fixed(day) => columns.day_of_month = Some(i64::from(day)),
            DayInMonth::Relative { ordinal, weekday } => {
                columns.by_weekday = true;
                columns.ordinal = Some(ordinal.number());
                columns.weekday = Some(weekday_number(weekday));
            }
        };
        match pattern {
            Pattern::EveryNDays(n) => columns.interval = Some(i64::from(n)),
            Pattern::WorkDays => columns.only_work_days = true,
            Pattern::Weekly { interval, days } => {
                columns.interval = Some(i64::from(interval));
                columns.weekdays = Some(days.to_mask());
            }
            Pattern::Monthly { interval, day } => {
                columns.interval = Some(i64::from(interval));
                set_day(&mut columns, day);
            }
            Pattern::Yearly { month, day } => {
                columns.month = Some(i64::from(month));
                set_day(&mut columns, day);
            }
        }
        columns
    }
}

fn insert_recurring(
    conn: &Connection,
    new: &NewRecurringTodo,
    now: Timestamp,
    clock: &UserClock,
) -> Result<i64> {
    let r = &new.recurrence;
    let to_db = |local: DateTime| time::to_db(clock.instant(local));
    let (end_date, number_of_occurrences) = match r.ends {
        Ends::Never => (None, None),
        Ends::AfterOccurrences(n) => (None, Some(i64::from(n))),
        Ends::OnDate(end) => (Some(to_db(end)), None),
    };
    let (show_from_delta, show_always) = match r.target {
        Target::DueDate {
            show_days_before: Some(days),
        } => (Some(i64::from(days)), false),
        Target::DueDate {
            show_days_before: None,
        } => (None, true),
        Target::ShowFromDate => (None, false),
    };
    let p = PatternColumns::of(r.pattern);
    conn.execute(
        "INSERT INTO recurring_todos (
             context_id, project_id, description, notes, state, start_from, ends_on, end_date,
             number_of_occurrences, occurrences_count, target, show_from_delta, show_always,
             period, interval, only_work_days, weekdays, by_weekday, day_of_month, month,
             ordinal, weekday, created_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, 'active', ?5, ?6, ?7, ?8, 0, ?9, ?10, ?11, ?12, ?13, ?14, ?15,
                 ?16, ?17, ?18, ?19, ?20, ?21, ?21)",
        params![
            new.context_id,
            new.project_id,
            new.description,
            new.notes,
            r.start_from.map(to_db),
            r.ends.as_str(),
            end_date,
            number_of_occurrences,
            r.target.as_str(),
            show_from_delta,
            show_always,
            r.pattern.period(),
            p.interval,
            p.only_work_days,
            p.weekdays,
            p.by_weekday,
            p.day_of_month,
            p.month,
            p.ordinal,
            p.weekday,
            time::to_db(now),
        ],
    )?;
    Ok(conn.last_insert_rowid())
}

/// Overwrite the editable columns of a series. Its state, its count of
/// generated todos and the todos themselves are left alone.
fn update_recurring(
    conn: &Connection,
    id: i64,
    new: &NewRecurringTodo,
    now: Timestamp,
    clock: &UserClock,
) -> Result<()> {
    let r = &new.recurrence;
    let to_db = |local: DateTime| time::to_db(clock.instant(local));
    let (end_date, number_of_occurrences) = match r.ends {
        Ends::Never => (None, None),
        Ends::AfterOccurrences(n) => (None, Some(i64::from(n))),
        Ends::OnDate(end) => (Some(to_db(end)), None),
    };
    let (show_from_delta, show_always) = match r.target {
        Target::DueDate {
            show_days_before: Some(days),
        } => (Some(i64::from(days)), false),
        Target::DueDate {
            show_days_before: None,
        } => (None, true),
        Target::ShowFromDate => (None, false),
    };
    let p = PatternColumns::of(r.pattern);
    conn.execute(
        "UPDATE recurring_todos
            SET context_id = ?2, project_id = ?3, description = ?4, notes = ?5, start_from = ?6,
                ends_on = ?7, end_date = ?8, number_of_occurrences = ?9, target = ?10,
                show_from_delta = ?11, show_always = ?12, period = ?13, interval = ?14,
                only_work_days = ?15, weekdays = ?16, by_weekday = ?17, day_of_month = ?18,
                month = ?19, ordinal = ?20, weekday = ?21, updated_at = ?22
          WHERE id = ?1",
        params![
            id,
            new.context_id,
            new.project_id,
            new.description,
            new.notes,
            r.start_from.map(to_db),
            r.ends.as_str(),
            end_date,
            number_of_occurrences,
            r.target.as_str(),
            show_from_delta,
            show_always,
            r.pattern.period(),
            p.interval,
            p.only_work_days,
            p.weekdays,
            p.by_weekday,
            p.day_of_month,
            p.month,
            p.ordinal,
            p.weekday,
            time::to_db(now),
        ],
    )?;
    Ok(())
}

/// The checks shared by creating and editing a series.
fn validate_series(conn: &Connection, new: &NewRecurringTodo) -> Result<()> {
    validate_text(&new.description, new.notes.as_deref())?;
    if new.description.chars().count() > MAX_RECURRING_DESCRIPTION_LENGTH {
        return Err(StoreError::DescriptionTooLong {
            max: MAX_RECURRING_DESCRIPTION_LENGTH,
        });
    }
    load_context(conn, new.context_id)?;
    if let Some(project_id) = new.project_id {
        load_project(conn, project_id)?;
    }
    Ok(())
}

/// Generate the next todo of a series and update the series' bookkeeping.
///
/// `previous` is the reference date of the todo before it, or `None` for the
/// first. Afterwards the series is marked completed if nothing more follows.
fn generate(
    conn: &Connection,
    recurring: &RecurringTodo,
    previous: Option<DateTime>,
    now: Timestamp,
    clock: &UserClock,
) -> Result<Todo> {
    let local_now = clock.local(now);
    let occurrence = recurring.recurrence.occurrence(previous, local_now);
    let show_from = occurrence.show_from.map(|local| clock.instant(local));

    let todo_id = insert_todo(
        conn,
        &TodoInsert {
            context_id: recurring.context_id,
            project_id: recurring.project_id,
            description: &recurring.description,
            notes: recurring.notes.as_deref(),
            state: initial_state(show_from, now, clock),
            starred: false,
            due: occurrence.due.map(|local| clock.instant(local)),
            show_from,
            recurring_todo_id: Some(recurring.id),
        },
        now,
    )?;
    let tags = tag_names(conn, Tagged::RecurringTodo, recurring.id)?;
    replace_tags(conn, Tagged::Todo, todo_id, &tags, now)?;

    let count = recurring.occurrences_count + 1;
    let done = !recurring
        .recurrence
        .continues(occurrence.reference_date(), local_now, count);
    conn.execute(
        "UPDATE recurring_todos
            SET occurrences_count = ?2,
                state = CASE WHEN ?3 THEN 'completed' ELSE state END,
                completed_at = CASE WHEN ?3 THEN ?4 ELSE completed_at END,
                updated_at = ?4
          WHERE id = ?1",
        params![recurring.id, count, done, time::to_db(now)],
    )?;
    load_todo(conn, todo_id)
}

/// After `todo` was completed or deleted: generate the next todo of its
/// series, if it has one, the series is still running, and no other todo of
/// the series is waiting to be done. Port of `check_for_next_todo`.
pub(crate) fn next_after(
    conn: &Connection,
    todo: &Todo,
    now: Timestamp,
    clock: &UserClock,
) -> Result<Option<Todo>> {
    let Some(recurring_id) = todo.recurring_todo_id else {
        return Ok(None);
    };
    let recurring = load_recurring(conn, recurring_id, clock)?;
    if recurring.state != RecurringState::Active {
        return Ok(None);
    }
    // Rails counts with the `active` scope: state active and not hidden.
    let still_open: bool = conn.query_row(
        "SELECT EXISTS (
             SELECT 1 FROM todos
               JOIN contexts ON contexts.id = todos.context_id
               LEFT JOIN projects ON projects.id = todos.project_id
              WHERE todos.recurring_todo_id = ?1 AND todos.state = 'active'
                AND contexts.state <> 'hidden'
                AND (projects.id IS NULL OR projects.state <> 'hidden'))",
        [recurring_id],
        |row| row.get(0),
    )?;
    if still_open {
        return Ok(None);
    }

    let local_now = clock.local(now);
    let date_to_check = todo
        .due
        .or(todo.show_from)
        .map_or(local_now, |ts| clock.local(ts));
    if !recurring
        .recurrence
        .continues(Some(date_to_check), local_now, recurring.occurrences_count)
    {
        return Ok(None);
    }
    // For an overdue todo, count from yesterday instead of from its old date.
    // Otherwise finishing a daily todo five days late would produce one that
    // is already four days late. Yesterday, so the new one can be due today.
    let previous = if date_to_check.start_of_day() >= local_now.start_of_day() {
        date_to_check
    } else {
        local_now
            .checked_sub(1.day())
            .expect("yesterday is in range")
    };
    generate(conn, &recurring, Some(previous), now, clock).map(Some)
}

/// Validate and insert a series, then generate its first todo.
pub(crate) fn create_series(
    conn: &Connection,
    new: &NewRecurringTodo,
    now: Timestamp,
    clock: &UserClock,
) -> Result<(RecurringTodo, Todo)> {
    validate_series(conn, new)?;

    let id = insert_recurring(conn, new, now, clock)?;
    if let Some(tags) = &new.tags {
        replace_tags(conn, Tagged::RecurringTodo, id, &parse_tag_list(tags), now)?;
    }
    let recurring = load_recurring(conn, id, clock)?;
    let todo = generate(conn, &recurring, None, now, clock)?;
    Ok((load_recurring(conn, id, clock)?, todo))
}

impl Store {
    pub fn recurring_todo(&self, id: i64) -> Result<RecurringTodo> {
        load_recurring(&self.conn, id, &load_clock(&self.conn)?)
    }

    /// Every recurring todo: active first, then completed, oldest first.
    pub fn recurring_todos(&self) -> Result<Vec<RecurringTodo>> {
        let clock = load_clock(&self.conn)?;
        let sql = format!(
            "SELECT {RECURRING_COLUMNS} FROM recurring_todos
              ORDER BY state = 'completed', created_at, id"
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let raw = stmt
            .query_map([], RawRecurring::read)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        raw.into_iter()
            .map(|raw| raw.into_recurring(&clock))
            .collect()
    }

    /// Tag names on a recurring todo, sorted.
    pub fn recurring_todo_tags(&self, id: i64) -> Result<Vec<String>> {
        tag_names(&self.conn, Tagged::RecurringTodo, id)
    }

    /// Ids of the todos a series has generated, oldest first.
    pub fn todo_ids_of_recurring(&self, id: i64) -> Result<Vec<i64>> {
        let mut stmt = self
            .conn
            .prepare("SELECT id FROM todos WHERE recurring_todo_id = ?1 ORDER BY created_at, id")?;
        let ids = stmt
            .query_map([id], |row| row.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        Ok(ids)
    }

    /// Create a recurring series and generate its first todo.
    pub fn create_recurring_todo(
        &mut self,
        new: NewRecurringTodo,
        now: Timestamp,
    ) -> Result<(RecurringTodo, Todo)> {
        let tx = self.conn.transaction()?;
        let clock = load_clock(&tx)?;
        let created = create_series(&tx, &new, now, &clock)?;
        tx.commit()?;
        Ok(created)
    }

    /// Apply an edit form to a series. The change takes effect from the next
    /// todo the series generates; todos it already generated are not touched.
    pub fn update_recurring_todo(
        &mut self,
        id: i64,
        edit: NewRecurringTodo,
        now: Timestamp,
    ) -> Result<RecurringTodo> {
        let tx = self.conn.transaction()?;
        let clock = load_clock(&tx)?;
        load_recurring(&tx, id, &clock)?;
        validate_series(&tx, &edit)?;
        update_recurring(&tx, id, &edit, now, &clock)?;
        let tags = parse_tag_list(edit.tags.as_deref().unwrap_or_default());
        replace_tags(&tx, Tagged::RecurringTodo, id, &tags, now)?;
        delete_unused_tags(&tx)?;
        let recurring = load_recurring(&tx, id, &clock)?;
        tx.commit()?;
        Ok(recurring)
    }

    /// Stop an active series, or restart a completed one. Restarting resets
    /// the count of generated todos, so a "5 times" series runs 5 more times.
    pub fn toggle_recurring_completion(
        &mut self,
        id: i64,
        now: Timestamp,
    ) -> Result<RecurringTodo> {
        let clock = load_clock(&self.conn)?;
        let recurring = load_recurring(&self.conn, id, &clock)?;
        match recurring.state {
            RecurringState::Active => self.conn.execute(
                "UPDATE recurring_todos SET state = 'completed', completed_at = ?2, updated_at = ?2
                  WHERE id = ?1",
                params![id, time::to_db(now)],
            )?,
            RecurringState::Completed => self.conn.execute(
                "UPDATE recurring_todos
                    SET state = 'active', completed_at = NULL, occurrences_count = 0,
                        updated_at = ?2
                  WHERE id = ?1",
                params![id, time::to_db(now)],
            )?,
        };
        load_recurring(&self.conn, id, &clock)
    }

    /// Delete a series. Todos it already generated stay, as ordinary todos.
    pub fn delete_recurring_todo(&mut self, id: i64) -> Result<()> {
        let tx = self.conn.transaction()?;
        load_recurring(&tx, id, &load_clock(&tx)?)?;
        tx.execute("DELETE FROM recurring_todos WHERE id = ?1", [id])?;
        delete_unused_tags(&tx)?;
        tx.commit()?;
        Ok(())
    }
}
