//! Phase 1 behaviour through the store: ports of the Rails model tests that
//! need the database (`todo_test.rb`, `context_test.rb`, `project_test.rb`,
//! `project_from_todo_test.rb`, `is_taggable_test.rb`) plus the recurring
//! generation that Rails keeps in its controller.
//!
//! All tests start from the seed, which is the first Rails fixture user's data.
//! The seed's time zone is Europe/London; in March that is UTC.

use jiff::civil::{Date, Weekday, date};
use jiff::{Timestamp, ToSpan};
use tracks_core::context::ContextError;
use tracks_core::recurrence::{DayInMonth, Ends, Pattern, Recurrence, Target, WeekdaySet};
use tracks_core::todo::TodoError;
use tracks_core::{ContextState, Project, ProjectState, RecurringState, Todo, TodoState};
use tracks_store::{
    DueStyle, NewProject, NewRecurringTodo, NewTodo, Preferences, ProjectEdit, Store, StoreError,
    Theme, TodoEdit,
};

/// Wednesday 11 March 2026, mid-afternoon.
fn now() -> Timestamp {
    "2026-03-11T15:30:45Z".parse().unwrap()
}

fn today() -> Date {
    date(2026, 3, 11)
}

fn day(offset: i64) -> Date {
    today().checked_add(offset.days()).unwrap()
}

fn later(days: i64) -> Timestamp {
    now().checked_add((days * 24).hours()).unwrap()
}

fn midnight(day: Date) -> Timestamp {
    format!("{day}T00:00:00Z").parse().unwrap()
}

fn seeded() -> Store {
    let mut store = Store::open_in_memory().unwrap();
    store.load_test_seed(now()).unwrap();
    store
}

fn state(store: &Store, id: i64) -> TodoState {
    store.todo(id).unwrap().state
}

// ---- todo_test.rb ----

#[test]
fn completed_at_cleared_after_toggle_to_active() {
    let mut store = seeded();
    assert!(store.todo(8).unwrap().completed_at.is_some());
    let reopened = store.reopen_todo(8, now()).unwrap();
    assert_eq!(reopened.todo.state, TodoState::Active);
    assert_eq!(reopened.todo.completed_at, None);
}

#[test]
fn toggle_completion() {
    let mut store = seeded();
    let completed = store.complete_todo(1, now()).unwrap();
    assert_eq!(completed.todo.state, TodoState::Completed);
    assert_eq!(completed.todo.completed_at, Some(now()));
    assert_eq!(
        store.reopen_todo(1, now()).unwrap().todo.state,
        TodoState::Active
    );
}

#[test]
fn create_validates_text() {
    let mut store = seeded();
    let err = store.create_todo(NewTodo::new("", 1), now()).unwrap_err();
    assert!(matches!(err, StoreError::Todo(TodoError::DescriptionBlank)));
    let err = store
        .create_todo(NewTodo::new("x".repeat(301), 1), now())
        .unwrap_err();
    assert!(matches!(
        err,
        StoreError::Todo(TodoError::DescriptionTooLong)
    ));
    let long_notes = NewTodo {
        notes: Some("x".repeat(60_001)),
        ..NewTodo::new("ok", 1)
    };
    let err = store.create_todo(long_notes, now()).unwrap_err();
    assert!(matches!(err, StoreError::Todo(TodoError::NotesTooLong)));
    assert_eq!(
        store.todos_in_state(TodoState::Active).unwrap().len(),
        11,
        "nothing was added"
    );
}

#[test]
fn show_from_must_be_a_date_in_the_future() {
    let mut store = seeded();
    let err = store.set_show_from(2, Some(day(-7)), now()).unwrap_err();
    assert!(matches!(err, StoreError::Todo(TodoError::ShowFromInPast)));
    assert_eq!(store.todo(2).unwrap().show_from, None);

    let stale = NewTodo {
        show_from: Some(day(-1)),
        ..NewTodo::new("foo", 1)
    };
    let err = store.create_todo(stale, now()).unwrap_err();
    assert!(matches!(err, StoreError::Todo(TodoError::ShowFromInPast)));
}

#[test]
fn circular_dependencies_are_rejected() {
    let mut store = seeded();
    store.reopen_todo(8, now()).unwrap(); // a third active todo
    store.add_predecessor(1, 2, now()).unwrap(); // 2 -> 1
    store.add_predecessor(2, 8, now()).unwrap(); // 8 -> 2 -> 1
    // 1 -> 8 -> 2 -> 1 would be a circle.
    let err = store.add_predecessor(8, 1, now()).unwrap_err();
    assert!(matches!(
        err,
        StoreError::CircularDependency {
            successor: 8,
            predecessor: 1
        }
    ));
    assert!(store.predecessor_ids(8).unwrap().is_empty());

    let err = store.add_predecessor(1, 1, now()).unwrap_err();
    assert!(
        matches!(err, StoreError::CircularDependency { .. }),
        "a todo cannot wait on itself"
    );
}

#[test]
fn defer_an_existing_todo() {
    let mut store = seeded();
    let todo = store.set_show_from(2, Some(day(7)), now()).unwrap();
    assert_eq!(todo.state, TodoState::Deferred);
    assert_eq!(todo.show_from, Some(midnight(day(7))));
}

#[test]
fn create_a_new_deferred_todo() {
    let mut store = seeded();
    let new = NewTodo {
        show_from: Some(day(7)),
        ..NewTodo::new("foo", 1)
    };
    assert_eq!(
        store.create_todo(new, now()).unwrap().state,
        TodoState::Deferred
    );
}

#[test]
fn initial_state_defaults_to_active() {
    let mut store = seeded();
    let todo = store.create_todo(NewTodo::new("foo", 1), now()).unwrap();
    assert_eq!(todo.state, TodoState::Active);
    assert_eq!(todo.created_at, now());
    assert!(!todo.starred);
}

#[test]
fn toggle_completion_with_show_from_in_future() {
    let mut store = seeded();
    store.set_show_from(1, Some(day(7)), now()).unwrap();
    assert_eq!(state(&store, 1), TodoState::Deferred);
    let completed = store.complete_todo(1, now()).unwrap();
    assert_eq!(completed.todo.state, TodoState::Completed);
    assert_eq!(completed.todo.show_from, None);
}

#[test]
fn deferred_todos_return_when_their_day_comes() {
    let mut store = seeded();
    store.set_show_from(1, Some(day(1)), now()).unwrap();
    // Todo 15 is deferred to next week in the seed.
    assert!(
        store.activate_ready_todos(now()).unwrap().is_empty(),
        "nothing is ready yet"
    );

    let activated = store.activate_ready_todos(later(2)).unwrap();
    assert_eq!(activated.iter().map(|t| t.id).collect::<Vec<_>>(), [1]);
    let todo = store.todo(1).unwrap();
    assert_eq!(todo.state, TodoState::Active);
    assert_eq!(todo.show_from, None, "activating clears show_from");
    assert_eq!(state(&store, 15), TodoState::Deferred);
}

#[test]
fn clearing_show_from_activates_todo() {
    let mut store = seeded();
    store.set_show_from(1, Some(day(7)), now()).unwrap();
    let todo = store.set_show_from(1, None, now()).unwrap();
    assert_eq!(todo.state, TodoState::Active);
    assert_eq!(todo.show_from, None);
}

#[test]
fn defer_by_days_counts_from_today_then_from_the_show_from_date() {
    let mut store = seeded();
    let todo = store.defer_todo(1, 1, now()).unwrap();
    assert_eq!(todo.state, TodoState::Deferred);
    assert_eq!(todo.show_from, Some(midnight(day(1))));
    let todo = store.defer_todo(1, 7, now()).unwrap();
    assert_eq!(todo.show_from, Some(midnight(day(8))));
}

#[test]
fn todo_in_a_hidden_project_is_hidden() {
    let mut store = seeded();
    store
        .set_project_state(2, ProjectState::Hidden, now())
        .unwrap();
    assert!(store.is_todo_hidden(1).unwrap());

    // A todo created in the hidden project is active, and hidden.
    let new = NewTodo {
        project_id: Some(2),
        ..NewTodo::new("test", 1)
    };
    let todo = store.create_todo(new, now()).unwrap();
    assert_eq!(todo.state, TodoState::Active);
    assert!(store.is_todo_hidden(todo.id).unwrap());
    assert!(
        !store.is_todo_hidden(5).unwrap(),
        "other projects are unaffected"
    );
}

#[test]
fn starring() {
    let mut store = seeded();
    assert!(!store.todo(1).unwrap().starred);
    assert!(store.toggle_star(1, now()).unwrap().starred);
    assert!(!store.toggle_star(1, now()).unwrap().starred);
    assert!(store.set_starred(2, true, now()).unwrap().starred);
}

#[test]
fn hidden_todo_remains_hidden_after_getting_unblocked() {
    let mut store = seeded();
    store
        .set_project_state(2, ProjectState::Hidden, now())
        .unwrap();
    assert!(store.is_todo_hidden(1).unwrap());

    assert_eq!(
        store.add_predecessor(1, 2, now()).unwrap().state,
        TodoState::Pending
    );
    let todo = store.remove_predecessor(1, 2, now()).unwrap();
    assert_eq!(todo.state, TodoState::Active);
    assert!(
        store.is_todo_hidden(1).unwrap(),
        "still hidden by its project"
    );
}

#[test]
fn add_and_remove_predecessor() {
    let mut store = seeded();
    let todo = store.add_predecessor(1, 2, now()).unwrap();
    assert_eq!(
        todo.state,
        TodoState::Pending,
        "a todo with a predecessor is pending"
    );
    assert_eq!(store.predecessor_ids(1).unwrap(), [2]);

    let todo = store.remove_predecessor(1, 2, now()).unwrap();
    assert_eq!(
        todo.state,
        TodoState::Active,
        "removing the last predecessor activates it"
    );
    assert!(store.predecessor_ids(1).unwrap().is_empty());
}

#[test]
fn removing_one_of_two_predecessors_keeps_the_todo_pending() {
    let mut store = seeded();
    store.reopen_todo(8, now()).unwrap();
    store.add_predecessor(1, 2, now()).unwrap();
    store.add_predecessor(1, 8, now()).unwrap();
    let todo = store.remove_predecessor(1, 8, now()).unwrap();
    assert_eq!(todo.state, TodoState::Pending);
    assert_eq!(store.predecessor_ids(1).unwrap(), [2]);
}

#[test]
fn a_completed_todo_cannot_be_a_predecessor() {
    let mut store = seeded();
    let err = store.add_predecessor(1, 8, now()).unwrap_err();
    assert!(matches!(
        err,
        StoreError::PredecessorCompleted { predecessor: 8 }
    ));
    assert_eq!(state(&store, 1), TodoState::Active);
}

#[test]
fn completing_a_predecessor_unblocks_its_successor() {
    let mut store = seeded();
    // Seed: 19 "Ask about better stocks" waits on 11 "Buy shares".
    assert_eq!(state(&store, 19), TodoState::Pending);
    let completed = store.complete_todo(11, now()).unwrap();
    assert_eq!(
        completed.unblocked.iter().map(|t| t.id).collect::<Vec<_>>(),
        [19]
    );
    assert_eq!(state(&store, 19), TodoState::Active);

    // Undoing the completion blocks it again.
    let reopened = store.reopen_todo(11, now()).unwrap();
    assert_eq!(
        reopened.blocked.iter().map(|t| t.id).collect::<Vec<_>>(),
        [19]
    );
    assert_eq!(state(&store, 19), TodoState::Pending);
}

#[test]
fn a_successor_waits_for_all_of_its_predecessors() {
    let mut store = seeded();
    store.add_predecessor(19, 12, now()).unwrap();
    assert!(store.complete_todo(11, now()).unwrap().unblocked.is_empty());
    assert_eq!(state(&store, 19), TodoState::Pending);
    assert_eq!(store.complete_todo(12, now()).unwrap().unblocked.len(), 1);
    assert_eq!(state(&store, 19), TodoState::Active);
}

#[test]
fn an_unblocked_successor_with_a_future_show_from_goes_to_the_tickler() {
    let mut store = seeded();
    store.set_show_from(19, Some(day(3)), now()).unwrap();
    assert_eq!(
        state(&store, 19),
        TodoState::Pending,
        "setting show_from does not unblock"
    );
    let completed = store.complete_todo(11, now()).unwrap();
    assert_eq!(completed.unblocked[0].state, TodoState::Deferred);
    assert_eq!(completed.unblocked[0].show_from, Some(midnight(day(3))));
}

#[test]
fn reopening_a_completed_todo_behind_an_open_predecessor_makes_it_pending() {
    let mut store = seeded();
    store.complete_todo(19, now()).unwrap();
    assert_eq!(
        store.reopen_todo(19, now()).unwrap().todo.state,
        TodoState::Pending
    );
}

#[test]
fn a_todo_left_with_only_completed_predecessors_is_released() {
    // Rails would leave todo 19 pending here; see `Store::remove_predecessor`.
    let mut store = seeded();
    store.add_predecessor(19, 12, now()).unwrap();
    store.complete_todo(12, now()).unwrap();
    assert_eq!(state(&store, 19), TodoState::Pending, "11 is still open");
    let todo = store.remove_predecessor(19, 11, now()).unwrap();
    assert_eq!(todo.state, TodoState::Active);
    assert_eq!(store.predecessor_ids(19).unwrap(), [12]);
}

#[test]
fn destroying_action_activates_successors() {
    let mut store = seeded();
    store.add_predecessor(1, 2, now()).unwrap();
    let deleted = store.delete_todo(2, now()).unwrap();
    assert_eq!(
        deleted.unblocked.iter().map(|t| t.id).collect::<Vec<_>>(),
        [1]
    );
    assert_eq!(state(&store, 1), TodoState::Active);
    assert!(matches!(
        store.todo(2),
        Err(StoreError::NotFound {
            kind: "todo",
            id: 2
        })
    ));
}

#[test]
fn only_a_completed_todo_can_be_reopened() {
    let mut store = seeded();
    assert!(matches!(
        store.reopen_todo(1, now()),
        Err(StoreError::Todo(_))
    ));
    assert!(matches!(
        store.reopen_todo(15, now()),
        Err(StoreError::Todo(_))
    ));
    assert_eq!(
        state(&store, 15),
        TodoState::Deferred,
        "a deferred todo was not activated"
    );
}

#[test]
fn completing_twice_is_an_error_and_changes_nothing() {
    let mut store = seeded();
    let first = store.complete_todo(1, now()).unwrap().todo;
    assert!(matches!(
        store.complete_todo(1, later(1)),
        Err(StoreError::Todo(_))
    ));
    assert_eq!(store.todo(1).unwrap(), first);
}

// ---- tags: todo_test.rb and is_taggable_test.rb ----

#[test]
fn finding_todos_with_a_tag() {
    let mut store = seeded();
    store.set_todo_tags(1, "a, b, c", now()).unwrap();
    assert_eq!(store.todo_ids_with_tag("a").unwrap(), [1]);
    assert_eq!(store.todo_ids_with_tag("b").unwrap(), [1]);

    store.set_todo_tags(2, "a, c, d", now()).unwrap();
    assert_eq!(store.todo_ids_with_tag("a").unwrap(), [1, 2]);
    assert_eq!(store.todo_ids_with_tag("d").unwrap(), [2]);
    assert_eq!(
        store.todo_ids_with_tag(" A ").unwrap(),
        [1, 2],
        "lookup normalises the name"
    );
}

#[test]
fn editing_tags() {
    let mut store = seeded();
    let id = store
        .create_todo(NewTodo::new("test", 1), now())
        .unwrap()
        .id;
    assert_eq!(
        store.set_todo_tags(id, "a, b, c", now()).unwrap(),
        ["a", "b", "c"]
    );
    assert_eq!(
        store.set_todo_tags(id, "a, b", now()).unwrap(),
        ["a", "b"],
        "removes c"
    );
    assert_eq!(
        store.set_todo_tags(id, "a, b, c, d", now()).unwrap(),
        ["a", "b", "c", "d"]
    );
    assert_eq!(
        store.set_todo_tags(id, "a, b, e, f", now()).unwrap(),
        ["a", "b", "e", "f"]
    );
    assert_eq!(store.set_todo_tags(id, "d, e", now()).unwrap(), ["d", "e"]);
    assert_eq!(store.todo_tags(id).unwrap(), ["d", "e"]);
}

#[test]
fn tags_are_listed_sorted_and_normalised() {
    let mut store = seeded();
    let names = store
        .set_todo_tags(5, "one, Two,  three  , one", now())
        .unwrap();
    assert_eq!(names, ["one", "three", "two"]);
}

#[test]
fn a_tag_with_no_uses_left_is_deleted() {
    let mut store = seeded();
    // Seed tags: foo (todos 1, 2, 3), bar (todo 1), baz (unused).
    store.set_todo_tags(1, "foo", now()).unwrap();
    assert_eq!(
        store.tags().unwrap(),
        ["foo"],
        "bar lost its only use; baz had none"
    );
    store.delete_todo(1, now()).unwrap();
    store.delete_todo(2, now()).unwrap();
    assert_eq!(store.tags().unwrap(), ["foo"], "todo 3 still uses it");
    store.delete_todo(3, now()).unwrap();
    assert!(store.tags().unwrap().is_empty());
}

#[test]
fn a_new_todo_takes_its_projects_default_context_and_tags() {
    let mut store = seeded();
    let project = store
        .create_project(
            NewProject {
                default_context_id: Some(5),
                default_tags: Some("lab, urgent".into()),
                ..NewProject::named("Flux capacitor")
            },
            now(),
        )
        .unwrap();

    let new = NewTodo {
        project_id: Some(project.id),
        description: "Order parts".into(),
        ..NewTodo::default()
    };
    let todo = store.create_todo(new, now()).unwrap();
    assert_eq!(todo.context_id, 5);
    assert_eq!(store.todo_tags(todo.id).unwrap(), ["lab", "urgent"]);

    // Explicit values win.
    let new = NewTodo {
        project_id: Some(project.id),
        tags: Some("mine".into()),
        ..NewTodo::new("x", 2)
    };
    let todo = store.create_todo(new, now()).unwrap();
    assert_eq!(todo.context_id, 2);
    assert_eq!(store.todo_tags(todo.id).unwrap(), ["mine"]);

    // No context anywhere is an error.
    let orphan = NewTodo {
        description: "nowhere".into(),
        ..NewTodo::default()
    };
    assert!(matches!(
        store.create_todo(orphan, now()),
        Err(StoreError::ContextRequired)
    ));
}

// ---- context_test.rb ----

#[test]
fn context_name_is_unique_ignoring_case() {
    let mut store = seeded();
    let err = store.create_context("Agenda", now()).unwrap_err();
    assert!(matches!(
        err,
        StoreError::NameTaken {
            kind: "context",
            ..
        }
    ));
    assert!(matches!(
        store.create_context("  ", now()),
        Err(StoreError::Context(ContextError::NameBlank))
    ));
}

#[test]
fn new_context_goes_to_the_bottom() {
    let mut store = seeded();
    let context = store.create_context("phone booth", now()).unwrap();
    assert_eq!(context.state, ContextState::Active);
    assert_eq!(context.position, 11);
    assert_eq!(store.contexts().unwrap().last().unwrap().id, context.id);
    assert_eq!(
        store.context_by_name("PHONE BOOTH").unwrap().unwrap().id,
        context.id
    );
}

#[test]
fn delete_context_deletes_todos_within_it() {
    let mut store = seeded();
    let agenda_todos = [1, 9, 10, 11, 12, 13, 18];
    store.delete_context(1, now()).unwrap();
    for id in agenda_todos {
        assert!(matches!(store.todo(id), Err(StoreError::NotFound { .. })));
    }
    assert!(store.todo(2).is_ok());
}

#[test]
fn deleting_a_context_releases_todos_that_waited_on_its_todos() {
    let mut store = seeded();
    // 19 (context 3) waits on 11 (context 1).
    let released = store.delete_context(1, now()).unwrap();
    assert_eq!(released.iter().map(|t| t.id).collect::<Vec<_>>(), [19]);
    assert_eq!(state(&store, 19), TodoState::Active);
}

#[test]
fn closing_context_guarded_for_active_todos() {
    let mut store = seeded();
    let err = store.close_context(1, now()).unwrap_err();
    assert!(matches!(
        err,
        StoreError::Context(ContextError::HasActiveTodos)
    ));
    assert_eq!(store.context(1).unwrap().state, ContextState::Active);

    for id in [1, 9, 11, 12, 13, 18] {
        store.complete_todo(id, now()).unwrap();
    }
    // Completing 18 generated the next todo of its daily series; finish with
    // the series stopped so nothing new appears.
    store.toggle_recurring_completion(1, now()).unwrap();
    for todo in store.todos_in_state(TodoState::Active).unwrap() {
        if todo.context_id == 1 {
            store.complete_todo(todo.id, now()).unwrap();
        }
    }
    assert_eq!(
        store.close_context(1, now()).unwrap().state,
        ContextState::Closed
    );
    assert_eq!(
        store.activate_context(1, now()).unwrap().state,
        ContextState::Active
    );
}

#[test]
fn hide_context() {
    let mut store = seeded();
    assert_eq!(
        store.hide_context(1, now()).unwrap().state,
        ContextState::Hidden
    );
    assert!(store.is_todo_hidden(1).unwrap());
    assert!(
        store
            .home()
            .unwrap()
            .iter()
            .all(|group| group.context.id != 1)
    );
}

// ---- project_test.rb ----

#[test]
fn project_name_is_unique() {
    let mut store = seeded();
    let err = store.create_project(NewProject::named("Build a working time machine"), now());
    assert!(matches!(
        err,
        Err(StoreError::NameTaken {
            kind: "project",
            ..
        })
    ));
    // The name is normalised before the check.
    let err = store.create_project(
        NewProject::named("  Build a   working time machine "),
        now(),
    );
    assert!(matches!(err, Err(StoreError::NameTaken { .. })));
}

#[test]
fn new_project_is_reviewed_active_and_last() {
    let mut store = seeded();
    let project = store
        .create_project(NewProject::named("These   Words  Have Issues  "), now())
        .unwrap();
    assert_eq!(project.name, "These Words Have Issues");
    assert_eq!(project.state, ProjectState::Active);
    assert_eq!(project.position, 4);
    assert_eq!(project.last_reviewed, Some(now()));
    assert!(
        !store
            .project_status(project.id, now())
            .unwrap()
            .needs_review
    );
}

#[test]
fn review_status() {
    let mut store = seeded();
    // Seed: project 1 never reviewed, 2 yesterday, 3 a week ago. Period is 14 days.
    assert!(store.project_status(1, now()).unwrap().needs_review);
    assert!(!store.project_status(2, now()).unwrap().needs_review);
    assert!(!store.project_status(3, now()).unwrap().needs_review);
    assert!(store.project_status(3, later(10)).unwrap().needs_review);

    store.mark_project_reviewed(1, now()).unwrap();
    assert!(!store.project_status(1, now()).unwrap().needs_review);

    store
        .set_project_state(1, ProjectState::Completed, now())
        .unwrap();
    assert!(
        !store.project_status(1, later(100)).unwrap().needs_review,
        "completed never does"
    );
}

#[test]
fn project_state_changes() {
    let mut store = seeded();
    let project = store
        .set_project_state(1, ProjectState::Hidden, now())
        .unwrap();
    assert_eq!(project.state, ProjectState::Hidden);
    let project = store
        .set_project_state(1, ProjectState::Completed, now())
        .unwrap();
    assert_eq!(project.completed_at, Some(now()));
    let project = store
        .set_project_state(1, ProjectState::Active, now())
        .unwrap();
    assert_eq!(project.state, ProjectState::Active);
    assert_eq!(project.completed_at, None);
    assert_eq!(
        project.position, 4,
        "back in the active list, at the bottom"
    );
    // Same state: nothing happens.
    let again = store
        .set_project_state(1, ProjectState::Active, later(1))
        .unwrap();
    assert_eq!(again, project);
}

#[test]
fn delete_project_deletes_todos_within_it() {
    let mut store = seeded();
    store.delete_project(1, now()).unwrap();
    for id in [5, 6, 15] {
        assert!(matches!(store.todo(id), Err(StoreError::NotFound { .. })));
    }
    assert!(store.todo(1).is_ok());
}

#[test]
fn project_blocked() {
    let mut store = seeded();
    let blocked = |store: &Store| store.project_status(1, now()).unwrap().blocked;
    assert!(!blocked(&store), "it has next actions");
    store
        .set_project_state(1, ProjectState::Completed, now())
        .unwrap();
    assert!(!blocked(&store), "completed projects are not blocked");
    store
        .set_project_state(1, ProjectState::Active, now())
        .unwrap();

    for id in [5, 6, 15] {
        store.set_show_from(id, Some(day(14)), now()).unwrap();
    }
    assert!(blocked(&store), "only deferred todos");
    store.complete_todo(5, now()).unwrap();
    assert!(blocked(&store), "a completed todo does not change that");
}

#[test]
fn project_stalled() {
    let mut store = seeded();
    let stalled = |store: &Store| store.project_status(1, now()).unwrap().stalled;
    assert!(!stalled(&store));
    store
        .set_project_state(1, ProjectState::Hidden, now())
        .unwrap();
    assert!(!stalled(&store), "hidden projects are not stalled");
    store
        .set_project_state(1, ProjectState::Completed, now())
        .unwrap();
    assert!(!stalled(&store), "completed projects are not stalled");
    store
        .set_project_state(1, ProjectState::Active, now())
        .unwrap();
    for id in [5, 6, 15] {
        store.complete_todo(id, now()).unwrap();
    }
    assert!(stalled(&store));
    assert!(
        !store.project_status(1, now()).unwrap().blocked,
        "stalled and blocked exclude each other"
    );
}

// ---- project_from_todo_test.rb ----

#[test]
fn create_project_from_todo() {
    let mut store = seeded();
    store.set_todo_tags(8, "a, b", now()).unwrap();
    let todo = store.todo(8).unwrap();
    let project = store.todo_to_project(8, now()).unwrap();

    assert_eq!(project.name, todo.description);
    assert_eq!(project.description, todo.notes);
    assert_eq!(project.default_context_id, Some(todo.context_id));
    assert_eq!(project.default_tags.as_deref(), Some("a, b"));
    assert!(
        !store
            .project_status(project.id, now())
            .unwrap()
            .needs_review
    );
    assert!(
        matches!(store.todo(8), Err(StoreError::NotFound { .. })),
        "the todo is gone"
    );
}

#[test]
fn a_failed_conversion_leaves_the_todo_alone() {
    let mut store = seeded();
    let id = store
        .create_todo(NewTodo::new("Build a working time machine", 1), now())
        .unwrap()
        .id;
    let err = store.todo_to_project(id, now()).unwrap_err();
    assert!(matches!(err, StoreError::NameTaken { .. }));
    assert!(store.todo(id).is_ok());
}

// ---- recurring todos ----

fn daily(tags: Option<&str>) -> NewRecurringTodo {
    NewRecurringTodo {
        description: "Water the plants".into(),
        notes: Some("Not the cactus".into()),
        context_id: 7,
        project_id: Some(3),
        recurrence: Recurrence {
            start_from: None,
            ends: Ends::Never,
            target: Target::DueDate {
                show_days_before: None,
            },
            pattern: Pattern::EveryNDays(1),
        },
        tags: tags.map(Into::into),
    }
}

#[test]
fn creating_a_series_generates_its_first_todo() {
    let mut store = seeded();
    let (series, todo) = store
        .create_recurring_todo(daily(Some("home, plants")), now())
        .unwrap();

    assert_eq!(series.state, RecurringState::Active);
    assert_eq!(series.occurrences_count, 1);
    assert_eq!(
        series.recurrence,
        daily(None).recurrence,
        "the pattern round-trips"
    );

    assert_eq!(todo.description, "Water the plants");
    assert_eq!(todo.notes.as_deref(), Some("Not the cactus"));
    assert_eq!((todo.context_id, todo.project_id), (7, Some(3)));
    assert_eq!(todo.recurring_todo_id, Some(series.id));
    assert_eq!(todo.state, TodoState::Active);
    assert_eq!(
        todo.due,
        Some(midnight(today())),
        "the first one is due today"
    );
    assert_eq!(todo.show_from, None);
    assert_eq!(store.todo_tags(todo.id).unwrap(), ["home", "plants"]);
    assert_eq!(
        store.recurring_todo_tags(series.id).unwrap(),
        ["home", "plants"]
    );
}

#[test]
fn completing_a_recurring_todo_generates_the_next() {
    let mut store = seeded();
    let (series, first) = store.create_recurring_todo(daily(None), now()).unwrap();
    let next = store
        .complete_todo(first.id, now())
        .unwrap()
        .next_recurring
        .unwrap();

    assert_eq!(next.due, Some(midnight(day(1))), "due tomorrow");
    assert_eq!(next.state, TodoState::Active);
    assert_eq!(next.recurring_todo_id, Some(series.id));
    assert_eq!(
        store.recurring_todo(series.id).unwrap().occurrences_count,
        2
    );
    assert_eq!(
        store.todo_ids_of_recurring(series.id).unwrap(),
        [first.id, next.id]
    );
}

#[test]
fn an_overdue_recurring_todo_is_followed_by_one_due_today() {
    let mut store = seeded();
    // Seed todo 18: daily series 1, due a week ago.
    let next = store
        .complete_todo(18, now())
        .unwrap()
        .next_recurring
        .unwrap();
    assert_eq!(next.due, Some(midnight(today())));
    assert_eq!(next.description, "Call Bill Gates every day");
}

#[test]
fn no_next_todo_while_another_of_the_series_is_still_open() {
    let mut store = seeded();
    let (series, first) = store.create_recurring_todo(daily(None), now()).unwrap();
    let second = store
        .complete_todo(first.id, now())
        .unwrap()
        .next_recurring
        .unwrap();

    // Reopen the first: now two of the series exist and one is open.
    store.reopen_todo(first.id, now()).unwrap();
    assert!(
        store
            .complete_todo(second.id, now())
            .unwrap()
            .next_recurring
            .is_none()
    );
    // Finishing the last open one continues the series.
    assert!(
        store
            .complete_todo(first.id, now())
            .unwrap()
            .next_recurring
            .is_some()
    );
    assert_eq!(store.todo_ids_of_recurring(series.id).unwrap().len(), 3);
}

#[test]
fn a_series_limited_to_two_occurrences_stops_after_two() {
    let mut store = seeded();
    let mut new = daily(None);
    new.recurrence.ends = Ends::after_occurrences(2).unwrap();
    let (series, first) = store.create_recurring_todo(new, now()).unwrap();
    assert_eq!(series.state, RecurringState::Active);

    let second = store
        .complete_todo(first.id, now())
        .unwrap()
        .next_recurring
        .unwrap();
    let series = store.recurring_todo(series.id).unwrap();
    assert_eq!(series.occurrences_count, 2);
    assert_eq!(
        series.state,
        RecurringState::Completed,
        "the second is the last"
    );
    assert_eq!(series.completed_at, Some(now()));

    assert!(
        store
            .complete_todo(second.id, now())
            .unwrap()
            .next_recurring
            .is_none()
    );
    assert_eq!(store.todo_ids_of_recurring(series.id).unwrap().len(), 2);
}

#[test]
fn a_series_with_an_end_date_stops_at_it() {
    let mut store = seeded();
    let mut new = daily(None);
    // Ends at midnight starting the day after tomorrow.
    new.recurrence.ends = Ends::OnDate(day(2).at(0, 0, 0, 0));
    let (series, first) = store.create_recurring_todo(new, now()).unwrap();

    let second = store
        .complete_todo(first.id, now())
        .unwrap()
        .next_recurring
        .unwrap();
    assert_eq!(second.due, Some(midnight(day(1))));
    let third = store
        .complete_todo(second.id, later(1))
        .unwrap()
        .next_recurring
        .unwrap();
    assert_eq!(third.due, Some(midnight(day(2))));
    assert_eq!(
        store.recurring_todo(series.id).unwrap().state,
        RecurringState::Completed
    );
    assert!(
        store
            .complete_todo(third.id, later(2))
            .unwrap()
            .next_recurring
            .is_none()
    );
}

#[test]
fn restarting_a_series_resets_its_count() {
    let mut store = seeded();
    let (series, _) = store.create_recurring_todo(daily(None), now()).unwrap();
    let stopped = store.toggle_recurring_completion(series.id, now()).unwrap();
    assert_eq!(stopped.state, RecurringState::Completed);
    assert_eq!(stopped.completed_at, Some(now()));
    assert_eq!(stopped.occurrences_count, 1);

    let restarted = store.toggle_recurring_completion(series.id, now()).unwrap();
    assert_eq!(restarted.state, RecurringState::Active);
    assert_eq!(restarted.completed_at, None);
    assert_eq!(restarted.occurrences_count, 0);
}

#[test]
fn a_stopped_series_generates_nothing() {
    let mut store = seeded();
    let (series, first) = store.create_recurring_todo(daily(None), now()).unwrap();
    store.toggle_recurring_completion(series.id, now()).unwrap();
    assert!(
        store
            .complete_todo(first.id, now())
            .unwrap()
            .next_recurring
            .is_none()
    );
}

#[test]
fn a_series_targeting_show_from_generates_tickler_todos() {
    let mut store = seeded();
    let mut new = daily(None);
    new.recurrence.target = Target::ShowFromDate;
    new.recurrence.pattern = Pattern::Weekly {
        interval: 1,
        days: WeekdaySet::new([Weekday::Friday]).unwrap(),
    };
    let (_, todo) = store.create_recurring_todo(new, now()).unwrap();

    // Now is a Wednesday; the first Friday is the 13th.
    assert_eq!(todo.due, None);
    assert_eq!(todo.show_from, Some(midnight(date(2026, 3, 13))));
    assert_eq!(todo.state, TodoState::Deferred);

    // Completing it from the tickler continues from now, to the same Friday.
    let next = store
        .complete_todo(todo.id, now())
        .unwrap()
        .next_recurring
        .unwrap();
    assert_eq!(next.show_from, Some(midnight(date(2026, 3, 13))));
}

#[test]
fn a_due_series_can_hold_todos_in_the_tickler_until_shortly_before() {
    let mut store = seeded();
    let mut new = daily(None);
    new.recurrence.target = Target::DueDate {
        show_days_before: Some(5),
    };
    new.recurrence.pattern = Pattern::Yearly {
        month: 6,
        day: DayInMonth::Fixed(8),
    };
    let (_, todo) = store.create_recurring_todo(new, now()).unwrap();

    // June is in British Summer Time, so local midnight is 23:00 UTC the day before.
    assert_eq!(todo.due, Some("2026-06-07T23:00:00Z".parse().unwrap()));
    assert_eq!(
        todo.show_from,
        Some("2026-06-02T23:00:00Z".parse().unwrap())
    );
    assert_eq!(todo.state, TodoState::Deferred);
}

#[test]
fn deleting_a_recurring_todo_generates_the_next() {
    let mut store = seeded();
    let (series, first) = store.create_recurring_todo(daily(None), now()).unwrap();
    let next = store
        .delete_todo(first.id, now())
        .unwrap()
        .next_recurring
        .unwrap();
    assert_eq!(next.due, Some(midnight(day(1))));
    assert_eq!(store.todo_ids_of_recurring(series.id).unwrap(), [next.id]);
}

#[test]
fn deleting_a_series_keeps_its_todos() {
    let mut store = seeded();
    let (series, first) = store
        .create_recurring_todo(daily(Some("plants")), now())
        .unwrap();
    store.delete_recurring_todo(series.id).unwrap();
    let todo = store.todo(first.id).unwrap();
    assert_eq!(todo.recurring_todo_id, None);
    assert_eq!(
        store.todo_tags(first.id).unwrap(),
        ["plants"],
        "the todo keeps its own tags"
    );
    assert!(
        store
            .complete_todo(first.id, now())
            .unwrap()
            .next_recurring
            .is_none()
    );
}

#[test]
fn recurring_description_is_limited_to_100_characters() {
    let mut store = seeded();
    let mut new = daily(None);
    new.description = "x".repeat(101);
    let err = store.create_recurring_todo(new, now()).unwrap_err();
    assert!(matches!(err, StoreError::DescriptionTooLong { max: 100 }));
    assert_eq!(
        store.recurring_todos().unwrap().len(),
        5,
        "only the seed's five"
    );
}

#[test]
fn seed_recurrences_load_as_the_fixtures_describe() {
    let store = seeded();
    let patterns: Vec<Pattern> = store
        .recurring_todos()
        .unwrap()
        .iter()
        .map(|r| r.recurrence.pattern)
        .collect();
    assert_eq!(patterns[0], Pattern::EveryNDays(1));
    assert_eq!(patterns[1], Pattern::WorkDays);
    assert!(matches!(patterns[2], Pattern::Weekly { interval: 2, .. }));
    assert!(matches!(
        patterns[3],
        Pattern::Monthly {
            interval: 2,
            day: DayInMonth::Relative {
                weekday: Weekday::Friday,
                ..
            }
        }
    ));
    assert_eq!(
        patterns[4],
        Pattern::Yearly {
            month: 6,
            day: DayInMonth::Fixed(8)
        }
    );

    let first = store.recurring_todo(1).unwrap();
    assert_eq!(
        first.recurrence.start_from,
        Some(date(2008, 1, 1).at(0, 0, 0, 0))
    );
    assert_eq!(
        first.recurrence.target,
        Target::DueDate {
            show_days_before: None
        }
    );
    let weekly = store.recurring_todo(3).unwrap();
    assert_eq!(
        weekly.recurrence.target,
        Target::DueDate {
            show_days_before: Some(5)
        }
    );
}

// ---- time zones ----

#[test]
fn today_is_the_users_today() {
    let mut store = seeded();
    store.set_time_zone("Asia/Tokyo").unwrap();
    // 15:30 UTC on the 11th is 00:30 on the 12th in Tokyo.
    let (_, todo) = store.create_recurring_todo(daily(None), now()).unwrap();
    assert_eq!(
        todo.due,
        Some("2026-03-11T15:00:00Z".parse().unwrap()),
        "midnight on the 12th, Tokyo"
    );

    // "Tomorrow" for a new todo is the 13th there.
    let todo = store.defer_todo(1, 1, now()).unwrap();
    assert_eq!(
        todo.show_from,
        Some("2026-03-12T15:00:00Z".parse().unwrap())
    );

    assert!(matches!(
        store.set_time_zone("Tokyo"),
        Err(StoreError::InvalidData { .. })
    ));
}

// --- Editing and ordering -------------------------------------------------

fn edit_of(store: &Store, id: i64) -> TodoEdit {
    let todo = store.todo(id).unwrap();
    let clock = store.clock().unwrap();
    TodoEdit {
        description: todo.description.clone(),
        notes: todo.notes.clone(),
        context_id: todo.context_id,
        project_id: todo.project_id,
        due: todo.due.map(|at| clock.date(at)),
        show_from: todo.show_from.map(|at| clock.date(at)),
        tags: store.todo_tags(id).unwrap().join(", "),
    }
}

fn first_in(store: &Store, state: TodoState) -> i64 {
    store.todos_in_state(state).unwrap()[0].id
}

#[test]
fn saving_an_unchanged_edit_changes_nothing_but_the_timestamp() {
    let mut store = seeded();
    for state in [
        TodoState::Active,
        TodoState::Deferred,
        TodoState::Pending,
        TodoState::Completed,
    ] {
        let id = first_in(&store, state);
        let before = store.todo(id).unwrap();
        let tags = store.todo_tags(id).unwrap();
        let after = store
            .update_todo(id, edit_of(&store, id), later(1))
            .unwrap();
        assert_eq!(after.updated_at, later(1));
        assert_eq!(
            Todo {
                updated_at: before.updated_at,
                ..after
            },
            before
        );
        assert_eq!(store.todo_tags(id).unwrap(), tags);
    }
}

#[test]
fn update_todo_changes_every_field() {
    let mut store = seeded();
    let id = first_in(&store, TodoState::Active);
    let context = store.create_context("somewhere new", now()).unwrap();
    let project = store
        .create_project(NewProject::named("A new one"), now())
        .unwrap();
    let edit = TodoEdit {
        description: "  rewritten  ".into(),
        notes: Some("   ".into()),
        context_id: context.id,
        project_id: Some(project.id),
        due: Some(day(3)),
        show_from: None,
        tags: "Alpha, beta, alpha".into(),
    };
    let todo = store.update_todo(id, edit, now()).unwrap();
    assert_eq!(todo.description, "rewritten");
    assert_eq!(todo.notes, None);
    assert_eq!(todo.context_id, context.id);
    assert_eq!(todo.project_id, Some(project.id));
    assert_eq!(todo.due, Some(midnight(day(3))));
    assert_eq!(todo.state, TodoState::Active);
    assert_eq!(store.todo_tags(id).unwrap(), ["alpha", "beta"]);
}

#[test]
fn update_todo_moves_in_and_out_of_the_tickler() {
    let mut store = seeded();
    let id = first_in(&store, TodoState::Active);
    let mut edit = edit_of(&store, id);
    edit.show_from = Some(day(5));
    let todo = store.update_todo(id, edit.clone(), now()).unwrap();
    assert_eq!(todo.state, TodoState::Deferred);
    assert_eq!(todo.show_from, Some(midnight(day(5))));

    edit.show_from = None;
    let todo = store.update_todo(id, edit.clone(), now()).unwrap();
    assert_eq!(todo.state, TodoState::Active);
    assert_eq!(todo.show_from, None);

    edit.show_from = Some(day(-1));
    let err = store.update_todo(id, edit, now()).unwrap_err();
    assert!(matches!(err, StoreError::Todo(TodoError::ShowFromInPast)));
}

#[test]
fn update_todo_rejects_bad_input_and_changes_nothing() {
    let mut store = seeded();
    let id = first_in(&store, TodoState::Active);
    let before = store.todo(id).unwrap();

    let mut blank = edit_of(&store, id);
    blank.description = " ".into();
    assert!(matches!(
        store.update_todo(id, blank, now()),
        Err(StoreError::Todo(TodoError::DescriptionBlank))
    ));
    let mut nowhere = edit_of(&store, id);
    nowhere.context_id = 9999;
    nowhere.tags = "should-not-stick".into();
    assert!(matches!(
        store.update_todo(id, nowhere, now()),
        Err(StoreError::NotFound {
            kind: "context",
            ..
        })
    ));
    assert_eq!(store.todo(id).unwrap(), before);
    assert!(
        !store
            .tags()
            .unwrap()
            .contains(&"should-not-stick".to_owned())
    );
}

#[test]
fn update_todo_drops_tags_nothing_uses_any_more() {
    let mut store = seeded();
    let id = first_in(&store, TodoState::Active);
    let mut edit = edit_of(&store, id);
    edit.tags = "only-here".into();
    store.update_todo(id, edit.clone(), now()).unwrap();
    assert!(store.tags().unwrap().contains(&"only-here".to_owned()));
    edit.tags = String::new();
    store.update_todo(id, edit, now()).unwrap();
    assert!(!store.tags().unwrap().contains(&"only-here".to_owned()));
}

#[test]
fn rename_context_keeps_names_unique_ignoring_case() {
    let mut store = seeded();
    let contexts = store.contexts().unwrap();
    let (first, second) = (&contexts[0], &contexts[1]);
    let err = store
        .rename_context(first.id, &second.name.to_uppercase(), now())
        .unwrap_err();
    assert!(matches!(
        err,
        StoreError::NameTaken {
            kind: "context",
            ..
        }
    ));
    assert!(matches!(
        store.rename_context(first.id, "  ", now()),
        Err(StoreError::Context(ContextError::NameBlank))
    ));
    // Changing only the case of its own name is allowed.
    let renamed = store
        .rename_context(first.id, &first.name.to_uppercase(), now())
        .unwrap();
    assert_eq!(renamed.name, first.name.to_uppercase());
    assert_eq!(
        store
            .rename_context(first.id, " desk ", now())
            .unwrap()
            .name,
        "desk"
    );
}

#[test]
fn update_project_edits_fields_and_keeps_names_unique() {
    let mut store = seeded();
    let projects = store.projects().unwrap();
    let (first, second) = (&projects[0], &projects[1]);
    let context = store.contexts().unwrap()[0].id;
    let edit = ProjectEdit {
        name: "Renamed   project".into(),
        description: Some("what it is for".into()),
        default_context_id: Some(context),
        default_tags: Some(" ".into()),
    };
    let project = store.update_project(first.id, edit.clone(), now()).unwrap();
    assert_eq!(project.name, "Renamed project");
    assert_eq!(project.description.as_deref(), Some("what it is for"));
    assert_eq!(project.default_context_id, Some(context));
    assert_eq!(project.default_tags, None);
    assert_eq!(project.state, first.state);
    assert_eq!(project.position, first.position);

    let clash = ProjectEdit {
        name: second.name.clone(),
        ..edit.clone()
    };
    assert!(matches!(
        store.update_project(first.id, clash, now()),
        Err(StoreError::NameTaken {
            kind: "project",
            ..
        })
    ));
    let nowhere = ProjectEdit {
        default_context_id: Some(9999),
        ..edit
    };
    assert!(matches!(
        store.update_project(first.id, nowhere, now()),
        Err(StoreError::NotFound {
            kind: "context",
            ..
        })
    ));
}

#[test]
fn reorder_contexts_puts_listed_ones_first() {
    let mut store = seeded();
    let ids: Vec<i64> = store.contexts().unwrap().iter().map(|c| c.id).collect();
    assert!(ids.len() >= 4);
    let (last, third) = (ids[ids.len() - 1], ids[2]);
    store.reorder_contexts(&[last, third]).unwrap();
    let after: Vec<i64> = store.contexts().unwrap().iter().map(|c| c.id).collect();
    let mut expected = vec![last, third];
    expected.extend(ids.iter().filter(|id| **id != last && **id != third));
    assert_eq!(after, expected);
    let positions: Vec<i64> = store
        .contexts()
        .unwrap()
        .iter()
        .map(|c| c.position)
        .collect();
    assert_eq!(positions, (1..=ids.len() as i64).collect::<Vec<_>>());

    assert!(matches!(
        store.reorder_contexts(&[9999]),
        Err(StoreError::NotFound {
            kind: "context",
            id: 9999
        })
    ));
}

#[test]
fn reorder_and_alphabetize_projects_stay_within_one_state() {
    let mut store = seeded();
    for name in ["zebra", "Apple", "mango"] {
        store
            .create_project(NewProject::named(name), now())
            .unwrap();
    }
    let in_state = |store: &Store, state: ProjectState| -> Vec<Project> {
        store
            .projects()
            .unwrap()
            .into_iter()
            .filter(|p| p.state == state)
            .collect()
    };
    let other_before: Vec<Project> = in_state(&store, ProjectState::Completed)
        .into_iter()
        .chain(in_state(&store, ProjectState::Hidden))
        .collect();

    let active = in_state(&store, ProjectState::Active);
    let last = active[active.len() - 1].id;
    store
        .reorder_projects(ProjectState::Active, &[last])
        .unwrap();
    assert_eq!(in_state(&store, ProjectState::Active)[0].id, last);

    store.alphabetize_projects(ProjectState::Active).unwrap();
    let names: Vec<String> = in_state(&store, ProjectState::Active)
        .iter()
        .map(|p| p.name.to_lowercase())
        .collect();
    let mut sorted = names.clone();
    sorted.sort();
    assert_eq!(names, sorted);

    let other_after: Vec<Project> = in_state(&store, ProjectState::Completed)
        .into_iter()
        .chain(in_state(&store, ProjectState::Hidden))
        .collect();
    assert_eq!(other_after, other_before);

    // A project of another state is not part of this list.
    if let Some(other) = other_before.first() {
        assert!(matches!(
            store.reorder_projects(ProjectState::Active, &[other.id]),
            Err(StoreError::NotFound {
                kind: "project",
                ..
            })
        ));
    }
}

// --- Editing recurring todos and preferences --------------------------------

#[test]
fn update_recurring_todo_rewrites_the_series_but_not_its_todos() {
    let mut store = seeded();
    let context = store.contexts().unwrap()[0].id;
    let other = store.contexts().unwrap()[1].id;
    let daily = Recurrence {
        start_from: None,
        ends: Ends::Never,
        target: Target::due_date(None).unwrap(),
        pattern: Pattern::every_n_days(1).unwrap(),
    };
    let new = NewRecurringTodo {
        description: "Water the plants".into(),
        notes: None,
        context_id: context,
        project_id: None,
        recurrence: daily,
        tags: Some("garden".into()),
    };
    let (series, first) = store.create_recurring_todo(new.clone(), now()).unwrap();

    let weekly = Recurrence {
        start_from: Some(day(2).at(0, 0, 0, 0)),
        ends: Ends::after_occurrences(4).unwrap(),
        target: Target::ShowFromDate,
        pattern: Pattern::weekly(
            2,
            WeekdaySet::new([Weekday::Monday, Weekday::Friday]).unwrap(),
        )
        .unwrap(),
    };
    let edit = NewRecurringTodo {
        description: "Water the garden".into(),
        notes: Some("front and back".into()),
        context_id: other,
        recurrence: weekly,
        tags: Some("outdoors, weekly".into()),
        ..new.clone()
    };
    let saved = store
        .update_recurring_todo(series.id, edit, later(1))
        .unwrap();
    assert_eq!(saved.description, "Water the garden");
    assert_eq!(saved.notes.as_deref(), Some("front and back"));
    assert_eq!(saved.context_id, other);
    assert_eq!(saved.recurrence, weekly);
    assert_eq!(saved.state, RecurringState::Active);
    assert_eq!(saved.occurrences_count, series.occurrences_count);
    assert_eq!(
        store.recurring_todo_tags(series.id).unwrap(),
        ["outdoors", "weekly"]
    );
    // The todo generated before the edit keeps its own tags.
    assert_eq!(store.todo_tags(first.id).unwrap(), ["garden"]);
    assert_eq!(store.todo(first.id).unwrap(), first);

    // The next todo follows the edited series.
    let done = store.complete_todo(first.id, later(1)).unwrap();
    let next = done.next_recurring.unwrap();
    assert_eq!(next.description, "Water the garden");
    assert_eq!(next.context_id, other);
    assert_eq!(next.due, None);
    assert!(next.show_from.is_some());
    assert_eq!(store.todo_tags(next.id).unwrap(), ["outdoors", "weekly"]);

    let too_long = NewRecurringTodo {
        description: "x".repeat(101),
        ..new.clone()
    };
    assert!(matches!(
        store.update_recurring_todo(series.id, too_long, later(1)),
        Err(StoreError::DescriptionTooLong { .. })
    ));
    assert!(matches!(
        store.update_recurring_todo(9999, new, later(1)),
        Err(StoreError::NotFound { .. })
    ));
}

#[test]
fn update_preferences_saves_everything_or_nothing() {
    let mut store = seeded();
    let before = store.preferences().unwrap();
    let mut prefs = before.clone();
    prefs.time_zone = "America/New_York".into();
    prefs.week_starts = Weekday::Monday;
    prefs.review_period = 30;
    prefs.staleness_starts = 3;
    prefs.date_format = "%Y-%m-%d".into();
    prefs.show_number_completed = 2;
    prefs.show_completed_projects_in_sidebar = !before.show_completed_projects_in_sidebar;
    prefs.show_hidden_projects_in_sidebar = !before.show_hidden_projects_in_sidebar;
    prefs.show_hidden_contexts_in_sidebar = !before.show_hidden_contexts_in_sidebar;
    prefs.title_date_format = "%d %B".into();
    prefs.due_style = DueStyle::OnWeekday;
    prefs.locale = Some("de".into());
    prefs.theme = Theme::Dark;
    prefs.backup_daily = !before.backup_daily;
    prefs.backup_keep = 3;
    prefs.notify_due = !before.notify_due;
    prefs.quick_add_hotkey = "Ctrl+Alt+A".into();
    prefs.keep_in_tray = !before.keep_in_tray;
    prefs.external_editor = "gvim -f".into();
    store.update_preferences(&prefs).unwrap();
    assert_eq!(store.preferences().unwrap(), prefs);

    for spoil in [
        (|p: &mut Preferences| p.time_zone = "Mars/Olympus".into()) as fn(&mut Preferences),
        |p| p.date_format = "%Q".into(),
        |p| p.date_format = "  ".into(),
        |p| p.review_period = 0,
        |p| p.staleness_starts = -1,
        |p| p.title_date_format = "%Q".into(),
        |p| p.backup_keep = 0,
    ] {
        let mut bad = before.clone();
        bad.show_number_completed = 99;
        spoil(&mut bad);
        assert!(store.update_preferences(&bad).is_err());
        assert_eq!(store.preferences().unwrap(), prefs);
    }

    // English and the desktop's theme are stored as "not set".
    prefs.locale = None;
    prefs.theme = Theme::System;
    store.update_preferences(&prefs).unwrap();
    assert_eq!(store.preferences().unwrap(), prefs);
}

#[test]
fn a_new_database_has_the_desktop_defaults() {
    let prefs = Store::open_in_memory().unwrap().preferences().unwrap();
    assert!(prefs.backup_daily);
    assert_eq!(prefs.backup_keep, 14);
    assert!(prefs.notify_due);
    assert_eq!(prefs.quick_add_hotkey, "");
    assert!(!prefs.keep_in_tray);
    assert_eq!(prefs.external_editor, "");
    assert_eq!(prefs.locale, None);
    assert_eq!(prefs.theme, Theme::System);
    assert_eq!(prefs.due_style, DueStyle::InDays);
}
