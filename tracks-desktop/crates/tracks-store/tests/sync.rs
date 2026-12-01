//! Snapshots of the synced data: export, apply, and the sync bookkeeping.

use jiff::Timestamp;
use tracks_store::Store;
use tracks_store::sync::{
    CONTEXTS, DEPENDENCIES, PREFERENCES, PREFERENCES_KEY, REBASE, Snapshot, TODO_TAGS, TODOS,
    Value, tag_link_key,
};

fn now() -> Timestamp {
    "2026-03-11T15:30:45Z".parse().unwrap()
}

fn demo() -> Store {
    let mut store = Store::open_in_memory().unwrap();
    store.load_demo_seed(now()).unwrap();
    store
}

fn scalar(store: &Store, sql: &str) -> i64 {
    store
        .connection()
        .query_row(sql, [], |row| row.get(0))
        .unwrap()
}

fn uid_of(store: &Store, table: &str, id: i64) -> String {
    store
        .connection()
        .query_row(
            &format!("SELECT uid FROM {table} WHERE id = ?1"),
            [id],
            |row| row.get(0),
        )
        .unwrap()
}

#[test]
fn every_synced_row_has_a_unique_uid() {
    let mut store = demo();
    let context = store.create_context("new one", now()).unwrap();
    for table in ["contexts", "projects", "recurring_todos", "todos", "notes"] {
        assert_eq!(
            scalar(
                &store,
                &format!("SELECT count(*) FROM {table} WHERE uid IS NULL")
            ),
            0,
            "{table}"
        );
        assert_eq!(
            scalar(&store, &format!("SELECT count(DISTINCT uid) FROM {table}")),
            scalar(&store, &format!("SELECT count(*) FROM {table}")),
            "{table}"
        );
    }
    assert_eq!(uid_of(&store, "contexts", context.id).len(), 32);
}

#[test]
fn a_snapshot_applied_to_an_empty_database_reproduces_it() {
    let source = demo();
    let snapshot = source.sync_snapshot().unwrap();
    assert!(!snapshot.table(TODOS).is_empty());
    assert!(!snapshot.table(TODO_TAGS).is_empty());
    assert!(!snapshot.table(DEPENDENCIES).is_empty());

    let mut copy = Store::open_in_memory().unwrap();
    copy.apply_sync_snapshot(&snapshot, &[("applied_heads", "abc")], now())
        .unwrap();
    assert_eq!(copy.sync_snapshot().unwrap(), snapshot);
    assert_eq!(
        copy.sync_state("applied_heads").unwrap().as_deref(),
        Some("abc")
    );
    assert_eq!(
        scalar(&copy, "SELECT count(*) FROM tags"),
        scalar(&source, "SELECT count(*) FROM tags")
    );
}

#[test]
fn applying_changes_keeps_the_ids_of_rows_that_stay() {
    let mut store = demo();
    let before = store.sync_snapshot().unwrap();
    let mut target = before.clone();

    let todo_ids: Vec<i64> = {
        let mut stmt = store
            .connection()
            .prepare("SELECT id FROM todos ORDER BY id")
            .unwrap();
        stmt.query_map([], |row| row.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    };
    let (kept, removed) = (todo_ids[0], todo_ids[1]);
    let kept_uid = uid_of(&store, "todos", kept);
    let removed_uid = uid_of(&store, "todos", removed);

    target
        .table_mut(TODOS)
        .get_mut(&kept_uid)
        .unwrap()
        .insert("description".into(), "changed elsewhere".into());
    target.table_mut(TODOS).remove(&removed_uid);
    target
        .table_mut(TODO_TAGS)
        .retain(|_, link| link.get("todo") != Some(&Value::Text(removed_uid.clone())));
    target.table_mut(DEPENDENCIES).retain(|_, dep| {
        dep.get("predecessor") != Some(&Value::Text(removed_uid.clone()))
            && dep.get("successor") != Some(&Value::Text(removed_uid.clone()))
    });
    let mut added = target.table(TODOS)[&kept_uid].clone();
    added.insert("description".into(), "made elsewhere".into());
    target.table_mut(TODOS).insert("f".repeat(32), added);

    store.apply_sync_snapshot(&target, &[], now()).unwrap();

    assert_eq!(store.todo(kept).unwrap().description, "changed elsewhere");
    assert!(store.todo(removed).is_err());
    assert_eq!(
        scalar(
            &store,
            "SELECT count(*) FROM todos WHERE description = 'made elsewhere'"
        ),
        1
    );
    assert_eq!(store.sync_snapshot().unwrap(), target);
}

#[test]
fn contexts_can_swap_names() {
    let mut store = Store::open_in_memory().unwrap();
    let a = store.create_context("home", now()).unwrap();
    let b = store.create_context("work", now()).unwrap();
    let mut target = store.sync_snapshot().unwrap();
    let contexts = target.table_mut(CONTEXTS);
    let (ua, ub) = (
        uid_of(&store, "contexts", a.id),
        uid_of(&store, "contexts", b.id),
    );
    contexts
        .get_mut(&ua)
        .unwrap()
        .insert("name".into(), "work".into());
    contexts
        .get_mut(&ub)
        .unwrap()
        .insert("name".into(), "home".into());

    store.apply_sync_snapshot(&target, &[], now()).unwrap();
    assert_eq!(store.context(a.id).unwrap().name, "work");
    assert_eq!(store.context(b.id).unwrap().name, "home");
}

#[test]
fn tags_follow_their_links() {
    let mut store = Store::open_in_memory().unwrap();
    let context = store.create_context("desk", now()).unwrap();
    let todo = store
        .create_todo(tracks_store::NewTodo::new("call", context.id), now())
        .unwrap();
    store.set_todo_tags(todo.id, "phone", now()).unwrap();
    let uid = uid_of(&store, "todos", todo.id);

    let mut target = store.sync_snapshot().unwrap();
    let links = target.table_mut(TODO_TAGS);
    links.remove(&tag_link_key(&uid, "phone"));
    links.insert(
        tag_link_key(&uid, "Errand"),
        [
            ("todo".to_owned(), Value::Text(uid.clone())),
            ("tag".to_owned(), "Errand".into()),
        ]
        .into(),
    );
    store.apply_sync_snapshot(&target, &[], now()).unwrap();

    assert_eq!(store.todo_tags(todo.id).unwrap(), vec!["Errand".to_owned()]);
    assert_eq!(store.tags().unwrap(), vec!["Errand".to_owned()]);
}

#[test]
fn synced_preferences_apply_and_device_ones_stay() {
    let mut store = Store::open_in_memory().unwrap();
    store
        .connection()
        .execute("UPDATE preferences SET theme = 'dark'", [])
        .unwrap();
    let mut target = store.sync_snapshot().unwrap();
    let prefs = target
        .table_mut(PREFERENCES)
        .get_mut(PREFERENCES_KEY)
        .unwrap();
    assert!(
        !prefs.contains_key("theme"),
        "the theme belongs to the device"
    );
    prefs.insert("time_zone".into(), "Europe/Paris".into());
    store.apply_sync_snapshot(&target, &[], now()).unwrap();

    let prefs = store.preferences().unwrap();
    assert_eq!(prefs.time_zone, "Europe/Paris");
    assert_eq!(prefs.theme, tracks_store::Theme::Dark);
}

#[test]
fn a_broken_reference_changes_nothing() {
    let mut store = demo();
    let before = store.sync_snapshot().unwrap();
    let mut target = before.clone();
    let (_, todo) = target.table_mut(TODOS).iter_mut().next().unwrap();
    todo.insert("context".into(), "missing".into());
    target.table_mut(CONTEXTS).clear();

    assert!(
        store
            .apply_sync_snapshot(&target, &[("x", "y")], now())
            .is_err()
    );
    assert_eq!(store.sync_snapshot().unwrap(), before);
    assert_eq!(store.sync_state("x").unwrap(), None);
}

#[test]
fn an_empty_snapshot_empties_the_synced_tables() {
    let mut store = demo();
    store
        .apply_sync_snapshot(&Snapshot::empty(), &[], now())
        .unwrap();
    assert!(store.is_empty().unwrap());
}

#[test]
fn a_restore_asks_the_next_sync_to_rebase() {
    let dir = std::env::temp_dir().join(format!("tracks-sync-restore-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let backup = dir.join("backup.db");
    let _ = std::fs::remove_file(&backup);

    let mut store = demo();
    store.backup_to(&backup).unwrap();
    assert_eq!(store.sync_state(REBASE).unwrap(), None);
    store.restore_from(&backup).unwrap();
    assert_eq!(store.sync_state(REBASE).unwrap().as_deref(), Some("1"));
    std::fs::remove_dir_all(&dir).unwrap();
}
