//! Two (or three) devices syncing through a shared folder.

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use jiff::Timestamp;
use tracks_store::sync::APPLIED_HEADS;
use tracks_store::{NewTodo, Store};
use tracks_sync::{DirRemote, Report, Syncer};

fn now() -> Timestamp {
    "2026-03-11T15:30:45Z".parse().unwrap()
}

/// A scratch folder, removed when dropped.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "tracks-sync-test-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::SeqCst)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct Device {
    store: Store,
    syncer: Syncer,
    dir: PathBuf,
}

struct World {
    scratch: Scratch,
    remote: DirRemote,
}

impl World {
    fn new() -> Self {
        let scratch = Scratch::new();
        let remote = DirRemote::new(scratch.0.join("drive"));
        Self { scratch, remote }
    }

    fn device(&self, name: &str) -> Device {
        let dir = self.scratch.0.join(name);
        Device {
            store: Store::open_in_memory().unwrap(),
            syncer: Syncer::open(&dir).unwrap(),
            dir,
        }
    }

    fn sync(&mut self, device: &mut Device) -> Report {
        // Each sync must see the other devices' newest files; a folder's
        // modification time only has so much resolution.
        std::thread::sleep(std::time::Duration::from_millis(5));
        let report = device
            .syncer
            .sync(&mut device.store, &mut self.remote, now())
            .unwrap();
        assert!(report.skipped.is_empty(), "{:?}", report.skipped);
        report
    }

    /// Sync every device, twice round, so each has seen everything.
    fn settle(&mut self, devices: &mut [&mut Device]) {
        for _ in 0..2 {
            for device in devices.iter_mut() {
                self.sync(device);
            }
        }
    }
}

fn add_todo(store: &mut Store, context: &str, description: &str) -> i64 {
    let context = match store.context_by_name(context).unwrap() {
        Some(c) => c.id,
        None => store.create_context(context, now()).unwrap().id,
    };
    store
        .create_todo(NewTodo::new(description, context), now())
        .unwrap()
        .id
}

fn descriptions(store: &Store) -> Vec<String> {
    let mut stmt = store
        .connection()
        .prepare("SELECT description FROM todos ORDER BY description")
        .unwrap();
    stmt.query_map([], |row| row.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

fn id_of(store: &Store, description: &str) -> i64 {
    store
        .connection()
        .query_row(
            "SELECT id FROM todos WHERE description = ?1",
            [description],
            |row| row.get(0),
        )
        .unwrap()
}

fn assert_same(a: &Device, b: &Device) {
    assert_eq!(
        a.store.sync_snapshot().unwrap(),
        b.store.sync_snapshot().unwrap()
    );
}

#[test]
fn a_todo_made_on_one_device_reaches_the_other() {
    let mut world = World::new();
    let (mut a, mut b) = (world.device("a"), world.device("b"));
    add_todo(&mut a.store, "desk", "write report");
    let first = world.sync(&mut a);
    assert!(first.uploaded);
    let report = world.sync(&mut b);
    assert_eq!(report.downloaded, 1);
    assert!(report.changed);
    assert_eq!(descriptions(&b.store), ["write report"]);
    assert_same(&a, &b);

    // Nothing new: nothing to download, change or upload.
    world.sync(&mut b);
    let quiet = world.sync(&mut b);
    assert_eq!(quiet, Report::default());
}

#[test]
fn edits_to_different_fields_on_two_devices_both_survive() {
    let mut world = World::new();
    let (mut a, mut b) = (world.device("a"), world.device("b"));
    add_todo(&mut a.store, "desk", "call bank");
    world.settle(&mut [&mut a, &mut b]);

    let on_a = id_of(&a.store, "call bank");
    a.store
        .connection()
        .execute(
            "UPDATE todos SET description = 'call the bank' WHERE id = ?1",
            [on_a],
        )
        .unwrap();
    let on_b = id_of(&b.store, "call bank");
    b.store.set_starred(on_b, true, now()).unwrap();

    world.settle(&mut [&mut a, &mut b]);
    for device in [&a, &b] {
        let todo = device
            .store
            .todo(id_of(&device.store, "call the bank"))
            .unwrap();
        assert!(todo.starred);
    }
    assert_same(&a, &b);
}

#[test]
fn a_delete_beats_a_concurrent_edit() {
    let mut world = World::new();
    let (mut a, mut b) = (world.device("a"), world.device("b"));
    add_todo(&mut a.store, "desk", "old idea");
    world.settle(&mut [&mut a, &mut b]);

    let on_a = id_of(&a.store, "old idea");
    a.store.delete_todo(on_a, now()).unwrap();
    let on_b = id_of(&b.store, "old idea");
    b.store.set_starred(on_b, true, now()).unwrap();

    world.settle(&mut [&mut a, &mut b]);
    assert!(descriptions(&a.store).is_empty());
    assert!(descriptions(&b.store).is_empty());
}

#[test]
fn a_new_device_takes_the_preferences_instead_of_overwriting_them() {
    let mut world = World::new();
    let mut a = world.device("a");
    a.store.set_time_zone("Europe/Paris").unwrap();
    add_todo(&mut a.store, "desk", "anything");
    world.sync(&mut a);

    let mut b = world.device("b");
    world.settle(&mut [&mut b, &mut a]);
    assert_eq!(b.store.preferences().unwrap().time_zone, "Europe/Paris");
    assert_eq!(a.store.preferences().unwrap().time_zone, "Europe/Paris");
}

#[test]
fn the_same_context_made_on_both_devices_becomes_one() {
    let mut world = World::new();
    let (mut a, mut b) = (world.device("a"), world.device("b"));
    add_todo(&mut a.store, "home", "fix tap");
    add_todo(&mut b.store, "Home", "mow lawn");
    add_todo(&mut b.store, "garden", "plant bulbs");

    world.settle(&mut [&mut a, &mut b]);
    for device in [&a, &b] {
        let contexts = device.store.contexts().unwrap();
        assert_eq!(contexts.len(), 2, "{contexts:?}");
        let home = device.store.context_by_name("home").unwrap().unwrap();
        let in_home: i64 = device
            .store
            .connection()
            .query_row(
                "SELECT count(*) FROM todos WHERE context_id = ?1",
                [home.id],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(in_home, 2);
    }
    assert_same(&a, &b);
}

#[test]
fn tags_and_dependencies_sync() {
    let mut world = World::new();
    let (mut a, mut b) = (world.device("a"), world.device("b"));
    let first = add_todo(&mut a.store, "desk", "draft");
    let second = add_todo(&mut a.store, "desk", "send");
    a.store
        .set_todo_tags(first, "work, writing", now())
        .unwrap();
    a.store.add_predecessor(second, first, now()).unwrap();
    world.settle(&mut [&mut a, &mut b]);

    let send = id_of(&b.store, "send");
    assert_eq!(
        b.store.predecessor_ids(send).unwrap(),
        [id_of(&b.store, "draft")]
    );
    assert_eq!(b.store.tags().unwrap(), ["work", "writing"]);

    // Completing the first on B releases the second on A.
    b.store
        .complete_todo(id_of(&b.store, "draft"), now())
        .unwrap();
    world.settle(&mut [&mut b, &mut a]);
    assert_eq!(
        a.store.todo(second).unwrap().state,
        tracks_core::TodoState::Active
    );
    assert_same(&a, &b);
}

#[test]
fn stopping_between_saving_the_document_and_updating_the_store_loses_nothing() {
    let mut world = World::new();
    let (mut a, mut b) = (world.device("a"), world.device("b"));
    add_todo(&mut a.store, "desk", "first");
    world.settle(&mut [&mut a, &mut b]);

    // B's state before the next sync.
    let old_rows = b.store.sync_snapshot().unwrap();
    let old_heads = b.store.sync_state(APPLIED_HEADS).unwrap().unwrap();

    add_todo(&mut a.store, "desk", "second");
    world.sync(&mut a);
    world.sync(&mut b);
    assert_eq!(descriptions(&b.store), ["first", "second"]);

    // Pretend the store update never happened: the document on disk has the
    // merge, the store has neither the rows nor the heads.
    b.store
        .apply_sync_snapshot(&old_rows, &[(APPLIED_HEADS, &old_heads)], now())
        .unwrap();
    assert_eq!(descriptions(&b.store), ["first"]);
    b.syncer = Syncer::open(&b.dir).unwrap();

    world.settle(&mut [&mut b, &mut a]);
    assert_eq!(descriptions(&b.store), ["first", "second"]);
    assert_eq!(descriptions(&a.store), ["first", "second"]);
}

#[test]
fn a_device_that_lost_its_document_rejoins_without_deleting_anything() {
    let mut world = World::new();
    let (mut a, mut b) = (world.device("a"), world.device("b"));
    add_todo(&mut a.store, "desk", "keep me");
    world.settle(&mut [&mut a, &mut b]);

    std::fs::remove_dir_all(&b.dir).unwrap();
    b.syncer = Syncer::open(&b.dir).unwrap();
    add_todo(&mut a.store, "desk", "new on a");
    add_todo(&mut b.store, "desk", "new on b");

    world.settle(&mut [&mut b, &mut a]);
    for device in [&a, &b] {
        assert_eq!(
            descriptions(&device.store),
            ["keep me", "new on a", "new on b"]
        );
    }
    assert_same(&a, &b);
}

#[test]
fn restoring_a_backup_wins_over_what_was_synced_since() {
    let mut world = World::new();
    let (mut a, mut b) = (world.device("a"), world.device("b"));
    add_todo(&mut a.store, "desk", "before backup");
    world.settle(&mut [&mut a, &mut b]);

    let backup = world.scratch.0.join("backup.db");
    a.store.backup_to(&backup).unwrap();
    add_todo(&mut a.store, "desk", "after backup");
    world.settle(&mut [&mut a, &mut b]);
    assert_eq!(descriptions(&b.store), ["after backup", "before backup"]);

    a.store.restore_from(&backup).unwrap();
    world.settle(&mut [&mut a, &mut b]);
    assert_eq!(descriptions(&a.store), ["before backup"]);
    assert_eq!(descriptions(&b.store), ["before backup"]);
}

#[test]
fn three_devices_converge() {
    let mut world = World::new();
    let (mut a, mut b, mut c) = (world.device("a"), world.device("b"), world.device("c"));
    add_todo(&mut a.store, "desk", "from a");
    add_todo(&mut b.store, "phone", "from b");
    add_todo(&mut c.store, "desk", "from c");
    world.settle(&mut [&mut a, &mut b, &mut c]);
    for device in [&a, &b, &c] {
        assert_eq!(descriptions(&device.store), ["from a", "from b", "from c"]);
    }
    assert_same(&a, &b);
    assert_same(&b, &c);
}

#[test]
fn the_demo_data_round_trips() {
    let mut world = World::new();
    let (mut a, mut b) = (world.device("a"), world.device("b"));
    a.store.load_demo_seed(now()).unwrap();
    world.settle(&mut [&mut a, &mut b]);
    assert_same(&a, &b);
    assert_eq!(
        b.store.find_todos(&Default::default()).unwrap().len(),
        a.store.find_todos(&Default::default()).unwrap().len()
    );
}
