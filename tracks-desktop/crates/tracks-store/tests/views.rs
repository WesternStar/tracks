//! Phase 2: view queries, search, statistics, export, backup and the demo
//! seed. The seed-based tests assert exact results against the Rails fixture
//! data; the demo-seed tests assert invariants.

use std::path::PathBuf;

use jiff::{Timestamp, ToSpan};
use tracks_core::{ProjectState, TodoState};
use tracks_store::{
    NewTodo, Period, Running, Store, StoreError, TodoFilter, Visibility, inspect_backup,
};

/// Wednesday 11 March 2026, mid-afternoon. The seed's zone is Europe/London,
/// which is UTC in March, and its weeks start on Monday.
fn now() -> Timestamp {
    "2026-03-11T15:30:45Z".parse().unwrap()
}

fn later(days: i64) -> Timestamp {
    now().checked_add((days * 24).hours()).unwrap()
}

fn seeded() -> Store {
    let mut store = Store::open_in_memory().unwrap();
    store.load_test_seed(now()).unwrap();
    store
}

fn demo() -> Store {
    let mut store = Store::open_in_memory().unwrap();
    store.load_demo_seed(now()).unwrap();
    store
}

fn ids(todos: &[tracks_core::Todo]) -> Vec<i64> {
    todos.iter().map(|t| t.id).collect()
}

/// A fresh directory under the system temp dir, removed when dropped.
struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("tracks-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn path(&self, file: &str) -> PathBuf {
        self.0.join(file)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Every row of every table, for comparing two databases.
fn dump(store: &Store) -> Vec<String> {
    let conn = store.connection();
    let mut out = Vec::new();
    for table in [
        "contexts",
        "projects",
        "todos",
        "recurring_todos",
        "dependencies",
        "tags",
        "todo_tags",
        "recurring_todo_tags",
        "notes",
        "preferences",
    ] {
        let mut stmt = conn
            .prepare(&format!("SELECT * FROM {table} ORDER BY 1, 2"))
            .unwrap();
        // uids are random, so two equal databases differ in them.
        let columns: Vec<usize> = (0..stmt.column_count())
            .filter(|&i| stmt.column_name(i).unwrap() != "uid")
            .collect();
        let rows = stmt
            .query_map([], |row| {
                let cells: Vec<String> = columns
                    .iter()
                    .map(|&i| format!("{:?}", row.get_ref(i).unwrap()))
                    .collect();
                Ok(format!("{table}: {}", cells.join(" | ")))
            })
            .unwrap();
        out.extend(rows.map(Result::unwrap));
    }
    out
}

// ---- filters and views ----

#[test]
fn filter_by_state_context_project_and_tag() {
    let store = seeded();
    let all = store.find_todos(&TodoFilter::default()).unwrap();
    assert_eq!(all.len(), 17);
    assert_eq!(store.count_todos(&TodoFilter::default()).unwrap(), 17);

    let agenda = store
        .find_todos(&TodoFilter::next_actions().context(1))
        .unwrap();
    assert_eq!(
        ids(&agenda),
        [18, 9, 11, 12, 13, 1],
        "due first by date, then by age"
    );

    let time_machine = TodoFilter::in_states(&[TodoState::Active, TodoState::Deferred]).project(1);
    assert_eq!(ids(&store.find_todos(&time_machine).unwrap()), [6, 5, 15]);

    // The tag view: next actions carrying the tag. Todo 3 has it too but is completed.
    let foo = store
        .find_todos(&TodoFilter::next_actions().tagged("foo"))
        .unwrap();
    assert_eq!(ids(&foo), [1, 2]);
    let done_foo = store
        .find_todos(&TodoFilter::completed().tagged("FOO "))
        .unwrap();
    assert_eq!(ids(&done_foo), [3]);
    assert!(
        store
            .find_todos(&TodoFilter::default().tagged("no such tag"))
            .unwrap()
            .is_empty()
    );
}

#[test]
fn filter_by_star_due_and_limit() {
    let mut store = seeded();
    store.set_starred(5, true, now()).unwrap();
    store.set_starred(3, true, now()).unwrap();
    let starred = TodoFilter {
        starred: Some(true),
        ..TodoFilter::next_actions()
    };
    assert_eq!(ids(&store.find_todos(&starred).unwrap()), [5]);

    let due_within_a_week = TodoFilter {
        due_by: Some(later(7)),
        ..TodoFilter::next_actions()
    };
    // 18 and 6 are due the same day; the older todo comes first.
    assert_eq!(
        ids(&store.find_todos(&due_within_a_week).unwrap()),
        [18, 6, 9, 11, 12, 13]
    );

    let first_two = TodoFilter {
        limit: Some(2),
        ..TodoFilter::next_actions()
    };
    assert_eq!(store.find_todos(&first_two).unwrap().len(), 2);
    assert_eq!(
        store.count_todos(&first_two).unwrap(),
        11,
        "count ignores the limit"
    );
}

#[test]
fn hidden_todos() {
    let mut store = seeded();
    assert!(store.hidden_todos().unwrap().is_empty());
    store
        .set_project_state(3, ProjectState::Hidden, now())
        .unwrap();
    assert_eq!(ids(&store.hidden_todos().unwrap()), [12, 13, 2, 7]);

    let visible = TodoFilter {
        visibility: Visibility::VisibleOnly,
        ..TodoFilter::default()
    };
    assert_eq!(store.count_todos(&visible).unwrap(), 13);
    // Home no longer shows them.
    let home: Vec<i64> = store
        .home()
        .unwrap()
        .iter()
        .flat_map(|g| ids(&g.todos))
        .collect();
    assert!(!home.contains(&2) && !home.contains(&12));
}

#[test]
fn done_view_buckets() {
    let store = seeded();
    let done = store.done(&TodoFilter::default(), now()).unwrap();
    assert_eq!(ids(&done.today), [8, 4, 3]);
    assert!(
        done.rest_of_week.is_empty(),
        "the week began on Monday the 9th"
    );
    assert_eq!(ids(&done.rest_of_month), [10], "completed on the 4th");
    assert_eq!(done.len(), 4);

    // Two days on, today's become the rest of the week.
    let done = store.done(&TodoFilter::default(), later(2)).unwrap();
    assert!(done.today.is_empty());
    assert_eq!(ids(&done.rest_of_week), [8, 4, 3]);

    // Next month nothing is recent any more.
    assert!(
        store
            .done(&TodoFilter::default(), later(40))
            .unwrap()
            .is_empty()
    );
}

#[test]
fn done_view_can_be_scoped() {
    let store = seeded();
    let errands = store
        .done(&TodoFilter::default().context(4), now())
        .unwrap();
    assert_eq!(ids(&errands.today), [8, 4, 3]);
    assert!(errands.rest_of_month.is_empty());
    let tagged = store
        .done(&TodoFilter::default().tagged("foo"), now())
        .unwrap();
    assert_eq!(ids(&tagged.today), [3]);
}

#[test]
fn all_done_is_paged_newest_first() {
    let store = seeded();
    let first = store.all_done(&TodoFilter::default(), 1, 2).unwrap();
    assert_eq!((ids(&first.todos), first.total), (vec![8, 4], 4));
    let second = store.all_done(&TodoFilter::default(), 2, 2).unwrap();
    assert_eq!(ids(&second.todos), [3, 10]);
    assert!(
        store
            .all_done(&TodoFilter::default(), 3, 2)
            .unwrap()
            .todos
            .is_empty()
    );
}

#[test]
fn calendar_view() {
    let store = seeded();
    let calendar = store.calendar(now()).unwrap();
    assert_eq!(
        ids(&calendar.due_today),
        [6, 18, 9],
        "overdue and due today"
    );
    assert!(calendar.due_this_week.is_empty());
    assert_eq!(ids(&calendar.due_next_week), [11, 12, 13]);
    assert_eq!(ids(&calendar.due_this_month), [1, 2]);
    assert!(calendar.due_after_this_month.is_empty());
    // Todo 10 has a due date but is completed, so it is nowhere.
}

#[test]
fn review_view() {
    let mut store = seeded();
    let review = store.review(now()).unwrap();
    let project_ids =
        |projects: &[tracks_core::Project]| projects.iter().map(|p| p.id).collect::<Vec<_>>();
    assert_eq!(project_ids(&review.needs_review), [1], "never reviewed");
    assert_eq!(
        project_ids(&review.current),
        [3, 2],
        "least recently reviewed first"
    );
    assert!(review.stalled.is_empty() && review.blocked.is_empty());

    // Finish everything in project 1: it stalls. Defer everything in 3: it blocks.
    for id in [5, 6, 15] {
        store.complete_todo(id, now()).unwrap();
    }
    for id in [2, 7, 12, 13] {
        store.defer_todo(id, 5, now()).unwrap();
    }
    let review = store.review(now()).unwrap();
    assert_eq!(project_ids(&review.stalled), [1]);
    assert_eq!(project_ids(&review.blocked), [3]);
}

#[test]
fn search() {
    let store = seeded();
    let found = store.search("bill").unwrap();
    assert_eq!(ids(&found.open_todos), [18, 1], "matches ignore case");
    assert!(found.completed_todos.is_empty());
    assert_eq!(found.projects.len(), 1);
    assert_eq!(found.projects[0].name, "Make more money than Billy Gates");
    assert_eq!(found.number_of_finds(), 3);

    let found = store.search("foo").unwrap();
    assert_eq!(ids(&found.completed_todos), [10]);
    assert_eq!(found.tags, ["foo"]);

    // Notes on todos and project notes are both searched.
    assert_eq!(
        ids(&store.search("skip for the corpses").unwrap().open_todos),
        [2]
    );
    let found = store.search("catalogue").unwrap();
    assert_eq!(found.notes.len(), 1);
    assert_eq!(found.notes[0].project_id, 1);

    assert_eq!(
        store.search("waiting").unwrap().contexts[0].name,
        "waiting for"
    );
    assert_eq!(
        store
            .search("no such thing anywhere")
            .unwrap()
            .number_of_finds(),
        0
    );
}

#[test]
fn search_treats_wildcards_literally() {
    let mut store = seeded();
    let found = store.search("%").unwrap();
    assert_eq!(found.number_of_finds(), 0, "{found:?}");
    // One seed todo has a literal underscore in its notes; a wildcard would match all 17.
    assert_eq!(ids(&store.search("_").unwrap().open_todos), [6]);
    let id = store
        .create_todo(NewTodo::new("Reach 100% coverage_now", 1), now())
        .unwrap()
        .id;
    assert_eq!(ids(&store.search("100%").unwrap().open_todos), [id]);
    assert_eq!(ids(&store.search("coverage_").unwrap().open_todos), [id]);
}

#[test]
fn project_notes() {
    let mut store = seeded();
    assert_eq!(store.project_notes(1).unwrap().len(), 2);
    let note = store
        .add_note(2, "Sell high.\n\n*Buy* low.", later(1))
        .unwrap();
    assert_eq!(store.notes().unwrap()[0], note, "newest first");
    let edited = store.update_note(note.id, "Sell high.", later(2)).unwrap();
    assert_eq!(edited.body, "Sell high.");
    assert_eq!(edited.created_at, note.created_at);
    assert_eq!(edited.updated_at, later(2));

    assert!(matches!(
        store.add_note(2, "  \n", now()),
        Err(StoreError::BlankNote)
    ));
    assert!(matches!(
        store.add_note(99, "x", now()),
        Err(StoreError::NotFound { .. })
    ));
    store.delete_note(note.id).unwrap();
    assert!(matches!(
        store.note(note.id),
        Err(StoreError::NotFound { kind: "note", .. })
    ));

    // Notes go with their project.
    store.delete_project(1, now()).unwrap();
    assert!(store.notes().unwrap().is_empty());
}

// ---- statistics ----

#[test]
fn totals() {
    let store = seeded();
    let totals = store.totals().unwrap();
    // The first three assertions are the Rails stats controller test.
    assert_eq!(totals.tags, 4);
    assert_eq!(totals.unique_tags, 2);
    assert_eq!(
        totals.first_action_at,
        Some("2026-02-25T00:00:00Z".parse().unwrap())
    );
    assert_eq!((totals.projects, totals.active_projects), (3, 3));
    assert_eq!(
        (
            totals.contexts,
            totals.visible_contexts,
            totals.hidden_contexts
        ),
        (10, 9, 1)
    );
    assert_eq!(
        (
            totals.all_actions,
            totals.completed_actions,
            totals.incomplete_actions
        ),
        (17, 4, 13)
    );
    assert_eq!((totals.deferred_actions, totals.blocked_actions), (1, 1));

    let recent = store.recent_counts(now()).unwrap();
    assert_eq!(
        (recent.created_last_30_days, recent.done_last_30_days),
        (17, 4)
    );
    assert_eq!(
        (recent.created_last_12_months, recent.done_last_12_months),
        (17, 4)
    );
}

#[test]
fn time_to_complete() {
    let store = seeded();
    let ttc = store.time_to_complete().unwrap();
    // Three done the moment they were made, one after 7 days.
    assert_eq!((ttc.min, ttc.max, ttc.avg), (0.0, 7.0, 1.8));
    assert_eq!(ttc.min_text(), "00:00:00");
}

#[test]
fn tag_cloud() {
    let store = seeded();
    // Both cases are the Rails tag cloud query test.
    let cloud = store.tag_cloud(None).unwrap();
    let pairs: Vec<(&str, u32)> = cloud
        .tags
        .iter()
        .map(|t| (t.name.as_str(), t.count))
        .collect();
    assert_eq!(pairs, [("bar", 1), ("foo", 3)]);

    let recent = store.tag_cloud(Some(later(-7))).unwrap();
    let pairs: Vec<(&str, u32)> = recent
        .tags
        .iter()
        .map(|t| (t.name.as_str(), t.count))
        .collect();
    assert_eq!(
        pairs,
        [("foo", 2)],
        "todo 1 was created at the start of that day, so before the cut-off"
    );
}

#[test]
fn top_contexts_and_projects() {
    let store = seeded();
    let pairs = |rows: Vec<tracks_store::NamedCount>| -> Vec<(String, u32)> {
        rows.into_iter().map(|r| (r.name, r.count)).collect()
    };
    let top = pairs(store.top_contexts(false, Some(5)).unwrap());
    assert_eq!(
        top,
        [
            ("agenda", 7),
            ("call", 3),
            ("errand", 3),
            ("library", 2),
            ("email", 1)
        ]
        .map(|(n, c)| (n.to_owned(), c))
    );
    let running = pairs(store.top_contexts(true, None).unwrap());
    assert_eq!(running[0], ("agenda".to_owned(), 6));
    assert!(
        running.iter().all(|(name, _)| name != "errand"),
        "everything there is completed"
    );

    let projects = pairs(store.top_projects(None).unwrap());
    assert_eq!(
        projects.iter().map(|(_, c)| *c).collect::<Vec<_>>(),
        [4, 4, 3]
    );
    assert_eq!(projects[2].0, "Build a working time machine");
    // Since yesterday: todos 1, 14 and 18 are older and drop out of project 2.
    let recent = pairs(store.top_projects(Some(later(-1))).unwrap());
    assert_eq!(recent[0], ("Evict dinosaurs from the garden".to_owned(), 4));

    // Rails test: longest running equals projects by creation, reversed.
    let longest: Vec<i64> = store
        .longest_running_projects(now())
        .unwrap()
        .iter()
        .map(|(p, _)| p.id)
        .collect();
    assert_eq!(longest, [3, 2, 1]);
}

#[test]
fn activity_charts() {
    let store = seeded();
    let daily = store.daily_activity(now()).unwrap();
    assert_eq!(
        (daily.created[0], daily.created[7], daily.created[14]),
        (13, 3, 1)
    );
    assert_eq!(daily.created.iter().sum::<u32>(), 17);
    assert_eq!((daily.completed[0], daily.completed[7]), (3, 1));

    let monthly = store.monthly_activity(now()).unwrap();
    assert_eq!(
        (monthly.created[0], monthly.created[1]),
        (16, 1),
        "one was created in February"
    );
    assert_eq!(monthly.completed[0], 4);
    assert_eq!(monthly.avg_created_per_month, 17.0 / 12.0);

    // 11 March 2026 is a Wednesday, as are the 4th and 25 February.
    let weekdays = store.by_day_of_week(Period::AllTime, now()).unwrap();
    assert_eq!(weekdays.created, [0, 0, 0, 17, 0, 0, 0]);
    assert_eq!(weekdays.completed, [0, 0, 0, 4, 0, 0, 0]);
    let hours = store.by_hour_of_day(Period::LastMonth, now()).unwrap();
    assert_eq!(hours.created[0], 16, "midnight stamps");
    assert_eq!(
        hours.created[15], 1,
        "todo 19 was stamped with the seed time"
    );
}

#[test]
fn running_time_charts_and_drill_down() {
    let store = seeded();
    let all = store.running_time(Running::All, now()).unwrap();
    assert_eq!(all.counts, [10, 3], "three open todos are a week old");
    let visible = store.running_time(Running::Visible, now()).unwrap();
    assert_eq!(
        visible.counts,
        [8, 3],
        "without the deferred and the pending one"
    );

    let week_one = store
        .todos_running_in_week(Running::All, 1, false, now())
        .unwrap();
    assert_eq!(ids(&week_one), [1, 14, 18]);
    let everything = store
        .todos_running_in_week(Running::All, 0, true, now())
        .unwrap();
    assert_eq!(everything.len(), 13);
    assert!(
        store
            .todos_running_in_week(Running::Visible, 5, true, now())
            .unwrap()
            .is_empty()
    );

    assert_eq!(store.open_per_week(now()).unwrap(), [16, 4]);
    let completion = store.completion_time(now()).unwrap();
    assert_eq!(
        completion.counts,
        [3, 1],
        "three within a week, one took a week"
    );
}

// ---- export ----

#[test]
fn todos_csv() {
    let mut store = seeded();
    store.set_starred(1, true, now()).unwrap();
    let mut out = Vec::new();
    store.export_todos_csv(&mut out).unwrap();
    let text = String::from_utf8(out).unwrap();
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), 18, "a header and 17 todos");
    assert_eq!(
        lines[0],
        "id,Context,Project,Description,Notes,Tags,Created at,Due,Completed at,Show from,state,Starred"
    );
    assert_eq!(
        lines[1],
        "1,agenda,Make more money than Billy Gates,Call Bill Gates to find out how much he makes \
         per day,,\"bar, foo\",2026-03-04 00:00:00,2026-03-25 00:00:00,,,active,yes"
    );
    assert!(lines[3].starts_with(
        "3,errand,,Buy milk,,foo,2026-03-11 00:00:00,,2026-03-11 00:00:00,,completed,"
    ));
}

#[test]
fn csv_dates_are_in_the_users_zone() {
    let mut store = seeded();
    store.set_time_zone("Asia/Tokyo").unwrap();
    let mut out = Vec::new();
    store.export_todos_csv(&mut out).unwrap();
    let text = String::from_utf8(out).unwrap();
    assert!(text.lines().nth(1).unwrap().contains("2026-03-04 09:00:00"));
}

#[test]
fn notes_csv() {
    let store = seeded();
    let mut out = Vec::new();
    store.export_notes_csv(&mut out).unwrap();
    let text = String::from_utf8(out).unwrap();
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines[0], "id,Project,Note,Created at,Updated at");
    assert_eq!(lines.len(), 3);
    assert!(lines[1].starts_with("1,Build a working time machine,Need to collect a catalogue"));
}

#[test]
fn ical_export() {
    let store = seeded();
    let mut out = Vec::new();
    store.export_ical(&mut out).unwrap();
    let text = String::from_utf8(out).unwrap();
    assert!(text.starts_with("BEGIN:VCALENDAR\r\nVERSION:2.0\r\n"));
    assert!(text.ends_with("END:VCALENDAR\r\n"));
    assert_eq!(text.matches("BEGIN:VTODO").count(), 11, "the next actions");
    assert_eq!(text.matches("END:VTODO").count(), 11);
    assert!(text.lines().all(|line| line.len() <= 75));

    assert!(text.contains("UID:todo-2@tracks-desktop\r\n"));
    assert!(text.contains("SUMMARY:Call dinosaur exterminator\r\n"));
    assert!(text.contains("DUE;VALUE=DATE:20260325\r\n"));
    assert!(text.contains("CATEGORIES:bar,foo\r\n"));
    assert!(!text.contains("Buy milk"), "completed todos are left out");
    assert!(
        !text.contains("Select Delorean model"),
        "and so are deferred ones"
    );
}

// ---- backup and restore ----

#[test]
fn backup_round_trips() {
    let dir = TempDir::new("backup");
    let mut store = Store::open(dir.path("tracks.db")).unwrap();
    store.load_test_seed(now()).unwrap();
    store.set_todo_tags(5, "lab, urgent", now()).unwrap();
    let before = dump(&store);

    let backup = dir.path("backup.db");
    store.backup_to(&backup).unwrap();
    let info = inspect_backup(&backup).unwrap();
    assert_eq!(
        (
            info.schema_version,
            info.todos,
            info.projects,
            info.contexts
        ),
        (4, 17, 3, 10)
    );
    assert!(
        !dir.path("backup.db-wal").exists(),
        "a backup is a single file"
    );

    // Wreck the live data, then restore.
    store.delete_context(1, now()).unwrap();
    store.delete_project(1, now()).unwrap();
    store.complete_todo(2, now()).unwrap();
    assert_ne!(dump(&store), before);

    store.restore_from(&backup).unwrap();
    assert_eq!(dump(&store), before);
    // The restored database is fully usable, with foreign keys still enforced.
    store.complete_todo(11, now()).unwrap();
    assert_eq!(store.todo(19).unwrap().state, TodoState::Active);
    assert!(
        store
            .connection()
            .execute("DELETE FROM contexts WHERE id = 99", [])
            .is_ok()
    );
    let orphan = store.connection().execute(
        "INSERT INTO todos (context_id, description, created_at, updated_at)
         VALUES (999, 'x', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')",
        [],
    );
    assert!(orphan.is_err());

    // And it survives reopening.
    drop(store);
    let reopened = Store::open(dir.path("tracks.db")).unwrap();
    assert_eq!(reopened.todo(19).unwrap().state, TodoState::Active);
}

#[test]
fn backup_restores_into_a_fresh_database() {
    let dir = TempDir::new("fresh");
    let backup = dir.path("backup.db");
    let original = seeded();
    original.backup_to(&backup).unwrap();

    let mut fresh = Store::open(dir.path("new.db")).unwrap();
    assert!(fresh.is_empty().unwrap());
    fresh.restore_from(&backup).unwrap();
    assert_eq!(dump(&fresh), dump(&original));
}

#[test]
fn backup_does_not_overwrite() {
    let dir = TempDir::new("overwrite");
    let store = seeded();
    let target = dir.path("backup.db");
    store.backup_to(&target).unwrap();
    assert!(matches!(
        store.backup_to(&target),
        Err(StoreError::Backup(_))
    ));
}

#[test]
fn restore_refuses_anything_that_is_not_a_tracks_backup() {
    let dir = TempDir::new("bad");
    let mut store = seeded();
    let before = dump(&store);

    let missing = store.restore_from(dir.path("nope.db"));
    assert!(matches!(missing, Err(StoreError::BadBackup { .. })));

    let garbage = dir.path("garbage.db");
    std::fs::write(
        &garbage,
        "this is not a database, just some text\n".repeat(50),
    )
    .unwrap();
    assert!(matches!(
        store.restore_from(&garbage),
        Err(StoreError::BadBackup { .. })
    ));

    // A real SQLite file that is not ours.
    let other = dir.path("other.db");
    rusqlite_free_other_database(&other);
    let err = store.restore_from(&other).unwrap_err();
    assert!(err.to_string().contains("not a Tracks database"), "{err}");

    // A Tracks database from a future version.
    let future = dir.path("future.db");
    store.backup_to(&future).unwrap();
    {
        let newer = Store::open(&future).unwrap();
        newer
            .connection()
            .pragma_update(None, "user_version", 99)
            .unwrap();
    }
    let err = store.restore_from(&future).unwrap_err();
    assert!(err.to_string().contains("newer version"), "{err}");

    assert_eq!(
        dump(&store),
        before,
        "nothing was changed by the failed restores"
    );
}

/// Make an SQLite database with no Tracks marker, using the store's own
/// connection type so the test needs no extra dependency.
fn rusqlite_free_other_database(path: &std::path::Path) {
    let scratch = Store::open_in_memory().unwrap();
    let conn = scratch.connection();
    conn.execute("ATTACH DATABASE ?1 AS other", [path.to_str().unwrap()])
        .unwrap();
    conn.execute(
        "CREATE TABLE other.recipes (id INTEGER PRIMARY KEY, name TEXT)",
        [],
    )
    .unwrap();
    conn.execute("DETACH DATABASE other", []).unwrap();
}

// ---- demo seed ----

#[test]
fn demo_seed_is_consistent() {
    let store = demo();
    let conn = store.connection();
    let count = |sql: &str| -> i64 { conn.query_row(sql, [], |row| row.get(0)).unwrap() };

    // 420 generated plus the first todo of each of three recurring series.
    assert_eq!(count("SELECT count(*) FROM todos"), 423);
    assert_eq!(count("SELECT count(*) FROM projects"), 12);
    assert_eq!(count("SELECT count(*) FROM contexts"), 8);
    assert_eq!(count("SELECT count(*) FROM recurring_todos"), 3);
    assert!(count("SELECT count(*) FROM dependencies") > 0);
    assert!(count("SELECT count(*) FROM todo_tags") > 50);
    assert!(count("SELECT count(*) FROM notes") > 0);

    assert_eq!(count("SELECT count(*) FROM pragma_foreign_key_check"), 0);
    assert_eq!(
        count("SELECT count(*) FROM todos WHERE completed_at < created_at"),
        0,
        "nothing is completed before it is created"
    );
    assert_eq!(
        count(
            "SELECT count(*) FROM todos t WHERE t.state = 'pending' AND NOT EXISTS (
                 SELECT 1 FROM dependencies d JOIN todos p ON p.id = d.predecessor_id
                  WHERE d.successor_id = t.id AND p.state <> 'completed')"
        ),
        0,
        "every pending todo waits on something open"
    );
    assert_eq!(
        count(
            "SELECT count(*) FROM todos JOIN projects ON projects.id = todos.project_id
              WHERE projects.state = 'completed' AND todos.state <> 'completed'"
        ),
        0,
        "completed projects have no open todos"
    );
    for state in ["active", "deferred", "pending", "completed"] {
        assert!(
            count(&format!(
                "SELECT count(*) FROM todos WHERE state = '{state}'"
            )) > 0,
            "{state}"
        );
    }
    assert_eq!(
        count("SELECT count(*) FROM todos WHERE created_at > '2026-03-11T15:30:45Z'"),
        0
    );
    assert_eq!(
        count("SELECT count(*) FROM todos WHERE state = 'deferred' AND due <= show_from"),
        0,
        "nothing is hidden past its own due date"
    );
}

#[test]
fn demo_seed_is_reproducible() {
    assert_eq!(dump(&demo()), dump(&demo()));
}

#[test]
fn demo_seed_refuses_a_database_with_data() {
    let mut store = seeded();
    assert!(matches!(
        store.load_demo_seed(now()),
        Err(StoreError::NotEmpty)
    ));
}

#[test]
fn every_query_runs_on_the_demo_seed() {
    let store = demo();
    let everything = TodoFilter::default();

    let home = store.home().unwrap();
    assert!(home.len() >= 5, "most contexts have next actions");
    assert!(!store.tickler().unwrap().is_empty());
    assert!(
        !store.hidden_todos().unwrap().is_empty(),
        "the hidden context and project have todos"
    );

    let done = store.done(&everything, now()).unwrap();
    assert!(
        !done.today.is_empty(),
        "some of the fresh todos were completed today"
    );
    let page = store.all_done(&everything, 1, 20).unwrap();
    assert_eq!(page.todos.len(), 20);
    assert!(page.total > 200);

    let calendar = store.calendar(now()).unwrap();
    let dated = calendar.due_today.len()
        + calendar.due_this_week.len()
        + calendar.due_next_week.len()
        + calendar.due_this_month.len()
        + calendar.due_after_this_month.len();
    assert!(dated > 20);
    assert!(!calendar.due_today.is_empty() && !calendar.due_after_this_month.is_empty());

    let review = store.review(now()).unwrap();
    assert_eq!(
        review.needs_review.len() + review.current.len(),
        9,
        "the uncompleted projects"
    );
    assert!(!review.needs_review.is_empty() && !review.current.is_empty());

    assert!(store.search("plumber").unwrap().number_of_finds() > 0);

    // Statistics agree with each other.
    let totals = store.totals().unwrap();
    assert_eq!(totals.all_actions, 423);
    assert_eq!(
        totals.completed_actions + totals.incomplete_actions,
        totals.all_actions
    );
    let all = store.running_time(Running::All, now()).unwrap();
    assert_eq!(all.counts.iter().sum::<u32>(), totals.incomplete_actions);
    assert_eq!(all.counts.len(), 53, "two years of history fills the chart");
    assert!((all.cumulative_percent.last().unwrap() - 100.0).abs() < 1e-6);
    let visible = store.running_time(Running::Visible, now()).unwrap();
    assert!(visible.counts.iter().sum::<u32>() < totals.incomplete_actions);

    let drill: usize = (0..52)
        .map(|week| {
            store
                .todos_running_in_week(Running::All, week, false, now())
                .unwrap()
                .len()
        })
        .sum::<usize>()
        + store
            .todos_running_in_week(Running::All, 52, true, now())
            .unwrap()
            .len();
    assert_eq!(
        drill as u32, totals.incomplete_actions,
        "the drill-down covers every bar"
    );

    let weekdays = store.by_day_of_week(Period::AllTime, now()).unwrap();
    assert_eq!(weekdays.created.iter().sum::<u32>(), totals.all_actions);
    assert_eq!(
        weekdays.completed.iter().sum::<u32>(),
        totals.completed_actions
    );
    let hours = store.by_hour_of_day(Period::AllTime, now()).unwrap();
    assert_eq!(hours.created.iter().sum::<u32>(), totals.all_actions);

    let monthly = store.monthly_activity(now()).unwrap();
    assert!(
        monthly.created.iter().all(|n| *n > 0),
        "history in every month of the last year"
    );
    let daily = store.daily_activity(now()).unwrap();
    assert!(daily.created.iter().sum::<u32>() >= 12);
    assert_eq!(store.open_per_week(now()).unwrap().len(), 52);
    let completion = store.completion_time(now()).unwrap();
    assert_eq!(completion.counts.len(), 11);
    assert!(
        completion.counts[0] > completion.counts[5],
        "most things are done quickly"
    );

    assert!(store.time_to_complete().unwrap().avg > 0.0);
    assert_eq!(store.top_contexts(false, Some(5)).unwrap().len(), 5);
    assert_eq!(store.top_projects(None).unwrap().len(), 10);
    assert_eq!(store.longest_running_projects(now()).unwrap().len(), 10);
    assert_eq!(store.tag_cloud(None).unwrap().tags.len(), 10);

    let mut csv = Vec::new();
    store.export_todos_csv(&mut csv).unwrap();
    assert_eq!(String::from_utf8(csv).unwrap().lines().count(), 424);
    let mut ical = Vec::new();
    store.export_ical(&mut ical).unwrap();
    assert!(String::from_utf8(ical).unwrap().contains("BEGIN:VTODO"));
}

#[test]
fn the_demo_seed_behaves_like_real_data() {
    let mut store = demo();
    // Completing a blocker releases what waited on it.
    let (predecessor, successor): (i64, i64) = store
        .connection()
        .query_row(
            "SELECT predecessor_id, successor_id FROM dependencies LIMIT 1",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    let others: i64 = store
        .connection()
        .query_row(
            "SELECT count(*) FROM dependencies WHERE successor_id = ?1 AND predecessor_id <> ?2",
            [successor, predecessor],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(others, 0, "each pending demo todo has one predecessor");
    let completed = store.complete_todo(predecessor, now()).unwrap();
    assert!(completed.unblocked.iter().any(|todo| todo.id == successor));

    // A recurring series carries on.
    let series = store.recurring_todos().unwrap();
    let first = store.todo_ids_of_recurring(series[0].id).unwrap()[0];
    assert!(
        store
            .complete_todo(first, now())
            .unwrap()
            .next_recurring
            .is_some()
    );
}
