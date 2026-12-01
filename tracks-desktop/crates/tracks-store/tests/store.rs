use jiff::Timestamp;
use tracks_core::{ContextState, TodoState};
use tracks_store::{Store, StoreError};

/// A Wednesday, mid-afternoon, so "today at midnight" differs from "now".
fn now() -> Timestamp {
    "2026-03-11T15:30:45Z".parse().unwrap()
}

fn seeded() -> Store {
    let mut store = Store::open_in_memory().unwrap();
    store.load_test_seed(now()).unwrap();
    store
}

fn count(store: &Store, table: &str) -> i64 {
    store
        .connection()
        .query_row(&format!("SELECT count(*) FROM {table}"), [], |row| {
            row.get(0)
        })
        .unwrap()
}

#[test]
fn a_new_database_is_migrated_and_empty() {
    let store = Store::open_in_memory().unwrap();
    assert_eq!(store.schema_version().unwrap(), 4);
    assert!(store.is_empty().unwrap());
    // The single preferences row exists from the start.
    assert_eq!(count(&store, "preferences"), 1);
}

#[test]
fn foreign_keys_are_enforced() {
    let store = Store::open_in_memory().unwrap();
    let on: i64 = store
        .connection()
        .pragma_query_value(None, "foreign_keys", |row| row.get(0))
        .unwrap();
    assert_eq!(on, 1);

    let result = store.connection().execute(
        "INSERT INTO todos (context_id, description, created_at, updated_at)
         VALUES (999, 'orphan', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')",
        [],
    );
    assert!(
        result.is_err(),
        "a todo in a missing context must be rejected"
    );
}

#[test]
fn opening_a_file_twice_keeps_the_data_and_the_schema_version() {
    let dir = std::env::temp_dir().join(format!("tracks-store-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("tracks.db");

    {
        let mut store = Store::open(&path).unwrap();
        store.load_test_seed(now()).unwrap();
    }
    let store = Store::open(&path).unwrap();
    assert_eq!(store.schema_version().unwrap(), 4);
    assert_eq!(count(&store, "todos"), 17);

    drop(store);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn seed_has_the_first_users_fixture_rows() {
    let store = seeded();
    assert_eq!(count(&store, "contexts"), 10);
    assert_eq!(count(&store, "projects"), 3);
    assert_eq!(count(&store, "todos"), 17);
    assert_eq!(count(&store, "recurring_todos"), 5);
    assert_eq!(count(&store, "dependencies"), 1);
    assert_eq!(count(&store, "tags"), 3);
    assert_eq!(count(&store, "todo_tags"), 4);
    assert_eq!(count(&store, "notes"), 2);
    assert_eq!(count(&store, "preferences"), 1);
    assert!(!store.is_empty().unwrap());
}

#[test]
fn seed_todo_states_match_the_fixtures() {
    let store = seeded();
    let by_state = |state: TodoState| -> i64 {
        store
            .connection()
            .query_row(
                "SELECT count(*) FROM todos WHERE state = ?1",
                [state.as_str()],
                |row| row.get(0),
            )
            .unwrap()
    };
    assert_eq!(by_state(TodoState::Active), 11);
    assert_eq!(by_state(TodoState::Completed), 4);
    assert_eq!(by_state(TodoState::Deferred), 1);
    assert_eq!(by_state(TodoState::Pending), 1);
}

#[test]
fn seed_leaves_no_broken_references() {
    let store = seeded();
    let mut stmt = store
        .connection()
        .prepare("PRAGMA foreign_key_check")
        .unwrap();
    let violations = stmt.query_map([], |_| Ok(())).unwrap().count();
    assert_eq!(violations, 0);
}

#[test]
fn seed_dates_are_relative_to_now() {
    let store = seeded();
    let get = |sql: &str| -> Option<String> {
        store
            .connection()
            .query_row(sql, [], |row| row.get(0))
            .unwrap()
    };
    // Contexts are stamped with the exact moment; most other rows with midnight.
    assert_eq!(
        get("SELECT created_at FROM contexts WHERE id = 1").as_deref(),
        Some("2026-03-11T15:30:45Z")
    );
    assert_eq!(
        get("SELECT created_at FROM todos WHERE id = 5").as_deref(),
        Some("2026-03-11T00:00:00Z")
    );
    assert_eq!(
        get("SELECT due FROM todos WHERE id = 6").as_deref(),
        Some("2026-03-04T00:00:00Z")
    );
    assert_eq!(
        get("SELECT due FROM todos WHERE id = 1").as_deref(),
        Some("2026-03-25T00:00:00Z")
    );
    assert_eq!(
        get("SELECT show_from FROM todos WHERE id = 15").as_deref(),
        Some("2026-03-18T00:00:00Z")
    );
    assert_eq!(
        get("SELECT last_reviewed FROM projects WHERE id = 2").as_deref(),
        Some("2026-03-10T00:00:00Z")
    );
    assert_eq!(get("SELECT due FROM todos WHERE id = 5"), None);
}

#[test]
fn seed_refuses_a_database_that_already_has_data() {
    let mut store = seeded();
    let err = store.load_test_seed(now()).unwrap_err();
    assert!(matches!(err, StoreError::NotEmpty));
    assert_eq!(
        count(&store, "todos"),
        17,
        "the failed load must not add rows"
    );
}

#[test]
fn contexts_come_back_in_position_order() {
    let store = seeded();
    let contexts = store.contexts().unwrap();
    let names: Vec<&str> = contexts.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(
        names,
        [
            "agenda",
            "call",
            "email",
            "errand",
            "lab",
            "library",
            "freetime",
            "office",
            "waiting for",
            "someday maybe"
        ]
    );
    assert_eq!(contexts.last().unwrap().state, ContextState::Hidden);
}

#[test]
fn home_lists_active_todos_grouped_by_context() {
    let store = seeded();
    let home = store.home().unwrap();

    let summary: Vec<(&str, Vec<i64>)> = home
        .iter()
        .map(|g| {
            (
                g.context.name.as_str(),
                g.todos.iter().map(|t| t.id).collect(),
            )
        })
        .collect();

    // Within a context: due items first by due date, then undated by age.
    // Not shown: completed (3, 4, 8, 10), deferred (15), pending (19), and
    // contexts left with nothing active (email, errand, freetime, office, ...).
    assert_eq!(
        summary,
        [
            ("agenda", vec![18, 9, 11, 12, 13, 1]),
            ("call", vec![6, 2, 14]),
            ("lab", vec![5]),
            ("library", vec![7]),
        ]
    );
    assert!(
        home.iter()
            .flat_map(|g| &g.todos)
            .all(|t| t.state == TodoState::Active)
    );
}

#[test]
fn home_hides_todos_in_hidden_contexts_and_projects() {
    let store = seeded();
    let conn = store.connection();
    conn.execute("UPDATE projects SET state = 'hidden' WHERE id = 3", [])
        .unwrap();
    conn.execute("UPDATE contexts SET state = 'hidden' WHERE id = 5", [])
        .unwrap();

    let home = store.home().unwrap();
    let ids: Vec<i64> = home.iter().flat_map(|g| &g.todos).map(|t| t.id).collect();

    // Project 3 held todos 2, 7, 12, 13; context 5 (lab) held todo 5.
    assert_eq!(ids, [18, 9, 11, 1, 6, 14]);
    assert!(
        home.iter()
            .all(|g| g.context.name != "lab" && g.context.name != "library")
    );
}

#[test]
fn schema_rejects_invalid_rows() {
    let store = seeded();
    let conn = store.connection();
    let rejected = |sql: &str| conn.execute(sql, []).is_err();

    assert!(
        rejected("UPDATE todos SET state = 'blocked' WHERE id = 1"),
        "unknown state"
    );
    assert!(
        rejected("UPDATE todos SET state = 'completed' WHERE id = 1"),
        "no completed_at"
    );
    assert!(
        rejected("UPDATE todos SET state = 'deferred' WHERE id = 1"),
        "no show_from"
    );
    assert!(
        rejected("UPDATE recurring_todos SET weekdays = NULL WHERE id = 3"),
        "weekly mask"
    );
    assert!(
        rejected("UPDATE recurring_todos SET ordinal = NULL WHERE id = 4"),
        "monthly ordinal"
    );
    assert!(
        rejected("UPDATE recurring_todos SET month = NULL WHERE id = 5"),
        "yearly month"
    );
    assert!(
        rejected("INSERT INTO preferences (id) VALUES (2)"),
        "second preferences row"
    );
    assert!(
        rejected("INSERT INTO dependencies VALUES (1, 1)"),
        "self dependency"
    );
    assert!(
        rejected(
            "INSERT INTO tags (name, created_at, updated_at)
             VALUES ('FOO', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')"
        ),
        "tag names are unique ignoring case"
    );
}

#[test]
fn deleting_a_todo_removes_its_links() {
    let store = seeded();
    let conn = store.connection();
    conn.execute("DELETE FROM todos WHERE id = 11", []).unwrap();
    assert_eq!(count(&store, "dependencies"), 0);

    conn.execute("DELETE FROM todos WHERE id = 1", []).unwrap();
    assert_eq!(count(&store, "todo_tags"), 2);
    assert_eq!(count(&store, "tags"), 3, "tags themselves stay");
}
