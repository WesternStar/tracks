//! Test seed data, translated from the Rails fixtures in `test/fixtures/*.yml`.
//!
//! The Rails fixtures hold several users. Only the first user's rows (the
//! `admin_user`, id 1) are carried over, because the desktop app is single
//! user. Ids are kept, so a ported Rails test can refer to "todo 6" and mean
//! the same row. That leaves gaps where other users' rows were: contexts 10,
//! 11, 13, 14; projects 4, 5; todos 16, 17, 20, 21.
//!
//! Every date in the fixtures is relative to the moment the tests run, so the
//! seed takes `now` and derives the rest from it.
//!
//! Differences from the fixtures, all forced by the schema:
//! - Recurrence columns use the desktop names (see section 2 of the plan).
//! - Rows the fixtures leave without `created_at`/`updated_at` get `now`, which
//!   is what Rails does when loading fixtures.
//! - The preference time zone "London" becomes the IANA name "Europe/London".

use jiff::tz::TimeZone;
use jiff::{Timestamp, ToSpan};
use rusqlite::{Transaction, params};
use tracks_core::time;

use crate::{Result, Store, StoreError};

impl Store {
    /// Load the test seed into an empty database.
    ///
    /// Fails with [`StoreError::NotEmpty`] if any data is present, so this can
    /// never overwrite or mix into real data.
    pub fn load_test_seed(&mut self, now: Timestamp) -> Result<()> {
        if !self.is_empty()? {
            return Err(StoreError::NotEmpty);
        }
        let dates = Dates::relative_to(now);
        let tx = self.conn.transaction()?;
        contexts(&tx, &dates)?;
        projects(&tx, &dates)?;
        recurring_todos(&tx, &dates)?;
        todos(&tx, &dates)?;
        dependencies(&tx)?;
        tags(&tx, &dates)?;
        notes(&tx, &dates)?;
        preferences(&tx)?;
        tx.commit()?;
        Ok(())
    }
}

/// The relative dates the fixtures use, already in storage format.
///
/// Apart from `now`, each is midnight UTC, matching the fixtures'
/// `Time.zone.now.utc.beginning_of_day`.
struct Dates {
    now: String,
    today: String,
    yesterday: String,
    last_week: String,
    two_weeks_ago: String,
    next_week: String,
    two_weeks_hence: String,
    /// 1 January 2008, the fixtures' fixed "long ago" start date.
    way_back: String,
}

impl Dates {
    fn relative_to(now: Timestamp) -> Self {
        let midnight = now
            .to_zoned_datetime(TimeZone::UTC)
            .start_of_day()
            .expect("UTC has no gaps, so every day has a midnight");
        let offset = |days: i64| {
            let shifted = midnight
                .checked_add(days.days())
                .expect("a few weeks either side of now is in range");
            time::to_db(shifted.timestamp())
        };
        Self {
            now: time::to_db(now),
            today: offset(0),
            yesterday: offset(-1),
            last_week: offset(-7),
            two_weeks_ago: offset(-14),
            next_week: offset(7),
            two_weeks_hence: offset(14),
            way_back: "2008-01-01T00:00:00Z".to_owned(),
        }
    }
}

fn contexts(tx: &Transaction<'_>, d: &Dates) -> Result<()> {
    // (id, name, position, state)
    let rows = [
        (1, "agenda", 1, "active"),
        (2, "call", 2, "active"),
        (3, "email", 3, "active"),
        (4, "errand", 4, "active"),
        (5, "lab", 5, "active"),
        (6, "library", 6, "active"),
        (7, "freetime", 7, "active"),
        (8, "office", 8, "active"),
        (9, "waiting for", 9, "active"),
        (12, "someday maybe", 10, "hidden"),
    ];
    let mut stmt = tx.prepare(
        "INSERT INTO contexts (id, name, position, state, created_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?5)",
    )?;
    for (id, name, position, state) in rows {
        stmt.execute(params![id, name, position, state, d.now])?;
    }
    Ok(())
}

fn projects(tx: &Transaction<'_>, d: &Dates) -> Result<()> {
    // (id, name, position, default_context_id, last_reviewed)
    let rows = [
        (1, "Build a working time machine", 1, Some(5), None),
        (
            2,
            "Make more money than Billy Gates",
            2,
            None,
            Some(d.yesterday.as_str()),
        ),
        (
            3,
            "Evict dinosaurs from the garden",
            3,
            None,
            Some(d.last_week.as_str()),
        ),
    ];
    let mut stmt = tx.prepare(
        "INSERT INTO projects (id, name, description, position, state, default_context_id,
                               last_reviewed, created_at, updated_at)
         VALUES (?1, ?2, '', ?3, 'active', ?4, ?5, ?6, ?6)",
    )?;
    for (id, name, position, default_context_id, last_reviewed) in rows {
        stmt.execute(params![
            id,
            name,
            position,
            default_context_id,
            last_reviewed,
            d.today
        ])?;
    }
    Ok(())
}

fn recurring_todos(tx: &Transaction<'_>, d: &Dates) -> Result<()> {
    struct Row<'a> {
        id: i64,
        description: &'a str,
        start_from: Option<&'a str>,
        show_from_delta: Option<i64>,
        show_always: bool,
        period: &'a str,
        interval: Option<i64>,
        only_work_days: bool,
        weekdays: Option<&'a str>,
        by_weekday: bool,
        day_of_month: Option<i64>,
        month: Option<i64>,
        ordinal: Option<i64>,
        weekday: Option<i64>,
    }
    let base = Row {
        id: 0,
        description: "",
        start_from: Some(&d.way_back),
        show_from_delta: Some(5),
        show_always: false,
        period: "",
        interval: None,
        only_work_days: false,
        weekdays: None,
        by_weekday: false,
        day_of_month: None,
        month: None,
        ordinal: None,
        weekday: None,
    };
    let rows = [
        Row {
            id: 1,
            description: "Call Bill Gates every day",
            show_from_delta: None,
            show_always: true,
            period: "daily",
            interval: Some(1),
            ..base
        },
        Row {
            id: 2,
            description: "Call Bill Gates every workday",
            start_from: None,
            show_from_delta: None,
            period: "daily",
            interval: Some(1),
            only_work_days: true,
            ..base
        },
        Row {
            id: 3,
            description: "Call Bill Gates every week",
            period: "weekly",
            interval: Some(2),
            weekdays: Some("smtwtfs"),
            ..base
        },
        // Rails: recurrence_selector 1, every_other2 = 2 (months),
        // every_other3 = 5 (last), every_count = 5 (Friday).
        Row {
            id: 4,
            description: "Check with Bill every last friday of the month",
            period: "monthly",
            interval: Some(2),
            by_weekday: true,
            ordinal: Some(5),
            weekday: Some(5),
            ..base
        },
        // Rails: recurrence_selector 0, every_other1 = 8 (day), every_other2 = 6 (June).
        Row {
            id: 5,
            description: "Congratulate Reinier on his birthday",
            period: "yearly",
            day_of_month: Some(8),
            month: Some(6),
            ..base
        },
    ];
    let mut stmt = tx.prepare(
        "INSERT INTO recurring_todos (
             id, context_id, project_id, description, state, start_from, ends_on, target,
             show_from_delta, show_always, period, interval, only_work_days, weekdays,
             by_weekday, day_of_month, month, ordinal, weekday, created_at, updated_at)
         VALUES (?1, 1, 2, ?2, 'active', ?3, 'no_end_date', 'due_date',
                 ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16)",
    )?;
    for r in rows {
        stmt.execute(params![
            r.id,
            r.description,
            r.start_from,
            r.show_from_delta,
            r.show_always,
            r.period,
            r.interval,
            r.only_work_days,
            r.weekdays,
            r.by_weekday,
            r.day_of_month,
            r.month,
            r.ordinal,
            r.weekday,
            d.last_week,
            d.now,
        ])?;
    }
    Ok(())
}

fn todos(tx: &Transaction<'_>, d: &Dates) -> Result<()> {
    struct Row<'a> {
        id: i64,
        context_id: i64,
        project_id: Option<i64>,
        description: &'a str,
        notes: Option<&'a str>,
        state: &'a str,
        created_at: &'a str,
        due: Option<&'a str>,
        completed_at: Option<&'a str>,
        show_from: Option<&'a str>,
        recurring_todo_id: Option<i64>,
    }
    let base = Row {
        id: 0,
        context_id: 0,
        project_id: None,
        description: "",
        notes: None,
        state: "active",
        created_at: &d.today,
        due: None,
        completed_at: None,
        show_from: None,
        recurring_todo_id: None,
    };
    let rows = [
        Row {
            id: 1,
            context_id: 1,
            project_id: Some(2),
            description: "Call Bill Gates to find out how much he makes per day",
            created_at: &d.last_week,
            due: Some(&d.two_weeks_hence),
            ..base
        },
        Row {
            id: 2,
            context_id: 2,
            project_id: Some(3),
            description: "Call dinosaur exterminator",
            notes: Some("Ask him if I need to hire a skip for the corpses."),
            due: Some(&d.two_weeks_hence),
            ..base
        },
        Row {
            id: 3,
            context_id: 4,
            description: "Buy milk",
            state: "completed",
            completed_at: Some(&d.today),
            ..base
        },
        Row {
            id: 4,
            context_id: 4,
            description: "Buy bread",
            state: "completed",
            completed_at: Some(&d.today),
            ..base
        },
        Row {
            id: 5,
            context_id: 5,
            project_id: Some(1),
            description: "Construct time dilation device",
            ..base
        },
        Row {
            id: 6,
            context_id: 2,
            project_id: Some(1),
            description: "Phone Grandfather to ask about the paradox",
            notes: Some("Added some _notes_."),
            due: Some(&d.last_week),
            ..base
        },
        Row {
            id: 7,
            context_id: 6,
            project_id: Some(3),
            description: "Get a book out of the library",
            notes: Some("Dinosaurs'R"),
            ..base
        },
        Row {
            id: 8,
            context_id: 4,
            description: "Upgrade to Rails 0.9.1",
            state: "completed",
            due: Some(&d.today),
            completed_at: Some(&d.today),
            ..base
        },
        Row {
            id: 9,
            context_id: 1,
            description: "This should be due today",
            due: Some(&d.today),
            ..base
        },
        Row {
            id: 10,
            context_id: 1,
            description: "foo",
            state: "completed",
            created_at: &d.two_weeks_ago,
            due: Some(&d.two_weeks_hence),
            completed_at: Some(&d.last_week),
            ..base
        },
        Row {
            id: 11,
            context_id: 1,
            project_id: Some(2),
            description: "Buy shares",
            due: Some(&d.next_week),
            ..base
        },
        Row {
            id: 12,
            context_id: 1,
            project_id: Some(3),
            description: "Buy stegosaurus bait",
            due: Some(&d.next_week),
            ..base
        },
        Row {
            id: 13,
            context_id: 1,
            project_id: Some(3),
            description: "New action in context",
            notes: Some("Some notes"),
            due: Some(&d.next_week),
            ..base
        },
        Row {
            id: 14,
            context_id: 2,
            project_id: Some(2),
            description: "Call stock broker",
            notes: Some("tel: 12345"),
            created_at: &d.last_week,
            ..base
        },
        Row {
            id: 15,
            context_id: 6,
            project_id: Some(1),
            description: "Select Delorean model",
            state: "deferred",
            show_from: Some(&d.next_week),
            ..base
        },
        Row {
            id: 18,
            context_id: 1,
            project_id: Some(2),
            description: "Call Bill Gates every day",
            created_at: &d.last_week,
            due: Some(&d.last_week),
            recurring_todo_id: Some(1),
            ..base
        },
        // Blocked by todo 11; see `dependencies`.
        Row {
            id: 19,
            context_id: 3,
            description: "Ask about better stocks",
            state: "pending",
            created_at: &d.now,
            ..base
        },
    ];
    let mut stmt = tx.prepare(
        "INSERT INTO todos (id, context_id, project_id, description, notes, state, due, show_from,
                            completed_at, recurring_todo_id, created_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
    )?;
    for r in rows {
        stmt.execute(params![
            r.id,
            r.context_id,
            r.project_id,
            r.description,
            r.notes,
            r.state,
            r.due,
            r.show_from,
            r.completed_at,
            r.recurring_todo_id,
            r.created_at,
            d.now,
        ])?;
    }
    Ok(())
}

fn dependencies(tx: &Transaction<'_>) -> Result<()> {
    // "Buy shares" (11) must be done before "Ask about better stocks" (19).
    tx.execute(
        "INSERT INTO dependencies (predecessor_id, successor_id) VALUES (11, 19)",
        [],
    )?;
    Ok(())
}

fn tags(tx: &Transaction<'_>, d: &Dates) -> Result<()> {
    let mut tag =
        tx.prepare("INSERT INTO tags (id, name, created_at, updated_at) VALUES (?1, ?2, ?3, ?3)")?;
    for (id, name) in [(1, "foo"), (2, "bar"), (3, "baz")] {
        tag.execute(params![id, name, d.today])?;
    }
    // Todo 1 has foo and bar; todos 2 and 3 have foo. The fixtures also tag
    // todos 16 and 20, which belong to another user and are not seeded.
    let mut link = tx.prepare("INSERT INTO todo_tags (todo_id, tag_id) VALUES (?1, ?2)")?;
    for (todo_id, tag_id) in [(1, 1), (1, 2), (2, 1), (3, 1)] {
        link.execute(params![todo_id, tag_id])?;
    }
    Ok(())
}

fn notes(tx: &Transaction<'_>, d: &Dates) -> Result<()> {
    let mut stmt = tx.prepare(
        "INSERT INTO notes (id, project_id, body, created_at, updated_at)
         VALUES (?1, 1, ?2, ?3, ?3)",
    )?;
    for (id, body) in [
        (1, "Need to collect a catalogue from Time Machines R Us"),
        (2, "Should I go for a swirly effect or a whooshy one?"),
    ] {
        stmt.execute(params![id, body, d.now])?;
    }
    Ok(())
}

fn preferences(tx: &Transaction<'_>) -> Result<()> {
    // `admin_user_prefs`. Columns not listed keep the schema defaults, which
    // equal the fixture values.
    tx.execute(
        "UPDATE preferences
            SET week_starts = 1,
                time_zone = 'Europe/London',
                verbose_action_descriptors = 1
          WHERE id = 1",
        [],
    )?;
    Ok(())
}
