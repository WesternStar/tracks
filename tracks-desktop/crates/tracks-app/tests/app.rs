//! The UI without a window: what the forms do, what each screen's data holds,
//! and the HTML each screen renders to.

use dioxus::prelude::*;
use jiff::civil::{Date, date};
use jiff::{Timestamp, ToSpan};
use tracks_app::forms::{self, ProjectForm, TodoForm, moved};
use tracks_app::view::{self, due_badge};
use tracks_app::{App, Route};
use tracks_core::{ContextState, ProjectState, TodoState};
use tracks_store::{DueStyle, NewTodo, Store, TodoFilter};

/// Wednesday 11 March 2026. The seed's zone is Europe/London, UTC in March.
fn now() -> Timestamp {
    "2026-03-11T15:30:45Z".parse().unwrap()
}

fn today() -> Date {
    date(2026, 3, 11)
}

fn seeded() -> Store {
    let mut store = Store::open_in_memory().unwrap();
    store.load_test_seed(now()).unwrap();
    store
}

fn demo() -> Store {
    let mut store = Store::open_in_memory().unwrap();
    store.load_demo_seed(Timestamp::now()).unwrap();
    store
}

fn render(store: Store, route: Route) -> String {
    tracks_app::install(store, route);
    let mut dom = VirtualDom::new(App);
    dom.rebuild_in_place();
    dioxus_ssr::render(&dom)
}

fn form(description: &str, context: &str) -> TodoForm {
    TodoForm {
        description: description.into(),
        context: context.into(),
        ..TodoForm::default()
    }
}

// --- forms ------------------------------------------------------------------

#[test]
fn adding_a_todo_creates_missing_context_and_project() {
    let mut store = seeded();
    let (contexts, projects) = (
        store.contexts().unwrap().len(),
        store.projects().unwrap().len(),
    );
    let data = TodoForm {
        project: "Brand new project".into(),
        tags: "one, two".into(),
        due: "2026-03-20".into(),
        notes: "  some notes ".into(),
        ..form("  Call the bank ", "brand new context")
    };
    let todo = forms::add_todo(&mut store, &data, now()).unwrap();
    assert_eq!(todo.description, "Call the bank");
    assert_eq!(todo.notes.as_deref(), Some("some notes"));
    assert_eq!(todo.state, TodoState::Active);
    assert_eq!(
        store.context(todo.context_id).unwrap().name,
        "brand new context"
    );
    assert_eq!(
        store.project(todo.project_id.unwrap()).unwrap().name,
        "Brand new project"
    );
    assert_eq!(store.todo_tags(todo.id).unwrap(), ["one", "two"]);
    assert_eq!(
        store.clock().unwrap().date(todo.due.unwrap()),
        date(2026, 3, 20)
    );
    assert_eq!(store.contexts().unwrap().len(), contexts + 1);
    assert_eq!(store.projects().unwrap().len(), projects + 1);
}

#[test]
fn adding_a_todo_finds_existing_names_ignoring_case() {
    let mut store = seeded();
    let context = store.contexts().unwrap()[0].clone();
    let contexts = store.contexts().unwrap().len();
    let todo =
        forms::add_todo(&mut store, &form("x", &context.name.to_uppercase()), now()).unwrap();
    assert_eq!(todo.context_id, context.id);
    assert_eq!(store.contexts().unwrap().len(), contexts);
}

#[test]
fn a_future_show_from_date_sends_the_new_todo_to_the_tickler() {
    let mut store = seeded();
    let context = store.contexts().unwrap()[0].name.clone();
    let data = TodoForm {
        show_from: "2026-03-18".into(),
        ..form("later", &context)
    };
    let todo = forms::add_todo(&mut store, &data, now()).unwrap();
    assert_eq!(todo.state, TodoState::Deferred);
}

#[test]
fn a_rejected_todo_form_leaves_nothing_behind() {
    let mut store = seeded();
    let counts = |store: &Store| {
        (
            store.contexts().unwrap().len(),
            store.projects().unwrap().len(),
            store.count_todos(&TodoFilter::default()).unwrap(),
        )
    };
    let before = counts(&store);
    let fresh = |f: TodoForm| TodoForm {
        project: "Fresh project".into(),
        ..f
    };
    let bad = [
        fresh(form("  ", "fresh context")),
        fresh(TodoForm {
            due: "next week".into(),
            ..form("x", "fresh context")
        }),
        fresh(TodoForm {
            show_from: "2026-03-01".into(),
            ..form("x", "fresh context")
        }),
        fresh(form(&"d".repeat(301), "fresh context")),
        form("x", &"c".repeat(300)),
    ];
    for data in bad {
        assert!(
            forms::add_todo(&mut store, &data, now()).is_err(),
            "{data:?}"
        );
        assert_eq!(counts(&store), before, "{data:?}");
    }
    // No context and no project to take a default from.
    assert!(forms::add_todo(&mut store, &form("x", ""), now()).is_err());
}

#[test]
fn a_blank_context_falls_back_to_the_projects_default() {
    let mut store = seeded();
    let context = store.contexts().unwrap()[0].clone();
    let data = ProjectForm {
        name: "With default".into(),
        default_context: context.name.clone(),
        default_tags: "auto".into(),
        ..ProjectForm::default()
    };
    let project = forms::add_project(&mut store, &data, now()).unwrap();
    assert_eq!(project.default_context_id, Some(context.id));

    let todo = TodoForm {
        project: "with default".into(),
        ..form("inherits", "")
    };
    // Project names match exactly, as the unique index does.
    assert!(forms::add_todo(&mut store, &todo, now()).is_err());
    let todo = TodoForm {
        project: "With default".into(),
        ..form("inherits", "")
    };
    let todo = forms::add_todo(&mut store, &todo, now()).unwrap();
    assert_eq!(todo.context_id, context.id);
    assert_eq!(store.todo_tags(todo.id).unwrap(), ["auto"]);
}

#[test]
fn the_edit_form_round_trips_and_saves_changes() {
    let mut store = seeded();
    for todo in store.find_todos(&TodoFilter::default()).unwrap() {
        let look = view::Lookup::load(&store, now()).unwrap();
        let row = look.row(&store, &todo).unwrap();
        let saved =
            forms::save_todo(&mut store, todo.id, &TodoForm::from_row(&row), now()).unwrap();
        assert_eq!(
            tracks_core::Todo {
                updated_at: todo.updated_at,
                ..saved
            },
            todo
        );
    }

    let id = store.todos_in_state(TodoState::Active).unwrap()[0].id;
    let look = view::Lookup::load(&store, now()).unwrap();
    let mut data = TodoForm::from_row(&look.row(&store, &store.todo(id).unwrap()).unwrap());
    data.description = "Edited".into();
    data.context = "edit context".into();
    data.project = String::new();
    data.show_from = "2026-03-15".into();
    data.tags = "edited".into();
    let saved = forms::save_todo(&mut store, id, &data, now()).unwrap();
    assert_eq!(saved.description, "Edited");
    assert_eq!(saved.project_id, None);
    assert_eq!(saved.state, TodoState::Deferred);
    assert_eq!(
        store.context(saved.context_id).unwrap().name,
        "edit context"
    );
    assert_eq!(store.todo_tags(id).unwrap(), ["edited"]);

    data.show_from = "2026-03-01".into();
    data.context = "never made".into();
    assert!(forms::save_todo(&mut store, id, &data, now()).is_err());
    assert!(store.context_by_name("never made").unwrap().is_none());
}

#[test]
fn project_forms_add_edit_and_refuse_duplicates() {
    let mut store = seeded();
    let existing = store.projects().unwrap()[0].clone();
    let dup = ProjectForm {
        name: existing.name.clone(),
        default_context: "stray".into(),
        ..ProjectForm::default()
    };
    assert!(forms::add_project(&mut store, &dup, now()).is_err());
    assert!(store.context_by_name("stray").unwrap().is_none());

    let made = forms::add_project(
        &mut store,
        &ProjectForm {
            name: "  Spaced   out ".into(),
            ..ProjectForm::default()
        },
        now(),
    )
    .unwrap();
    assert_eq!(made.name, "Spaced out");

    let mut data = ProjectForm::from_project(&store, &made);
    assert_eq!(data.name, "Spaced out");
    data.description = "Now described".into();
    data.default_context = "new default".into();
    let saved = forms::save_project(&mut store, made.id, &data, now()).unwrap();
    assert_eq!(saved.description.as_deref(), Some("Now described"));
    let context = store.context_by_name("new default").unwrap().unwrap();
    assert_eq!(saved.default_context_id, Some(context.id));
    assert_eq!(ProjectForm::from_project(&store, &saved), data);

    data.name = existing.name;
    assert!(forms::save_project(&mut store, made.id, &data, now()).is_err());
}

#[test]
fn moving_swaps_with_the_neighbour_in_the_same_section() {
    let all = [1, 2, 3, 4, 5];
    let peers = [1, 3, 5];
    assert_eq!(moved(&all, &peers, 3, true), [3, 2, 1, 4, 5]);
    assert_eq!(moved(&all, &peers, 3, false), [1, 2, 5, 4, 3]);
    assert_eq!(moved(&all, &peers, 1, true), all);
    assert_eq!(moved(&all, &peers, 5, false), all);
    assert_eq!(moved(&all, &peers, 2, true), all);
}

// --- view models ----------------------------------------------------------------

#[test]
fn due_badges_word_the_distance() {
    let badge = |offset: i64| {
        let due = today().checked_add(offset.days()).unwrap();
        let b = due_badge(due, today(), "DATE", DueStyle::InDays);
        (b.class, b.text)
    };
    assert_eq!(badge(-3), ("overdue", "Overdue by 3 days".into()));
    assert_eq!(badge(-1), ("overdue", "Overdue by 1 day".into()));
    assert_eq!(badge(0), ("due-today", "Due today".into()));
    assert_eq!(badge(1), ("due-soon", "Due tomorrow".into()));
    assert_eq!(badge(7), ("due-week", "Due in 7 days".into()));
    assert_eq!(badge(8), ("due-later", "Due DATE".into()));
}

#[test]
fn home_matches_the_store_and_rows_carry_names() {
    let store = seeded();
    let home = view::home(&store, now()).unwrap();
    let expected = store.home().unwrap();
    assert!(!home.groups.is_empty());
    assert_eq!(home.groups.len(), expected.len());
    for (group, want) in home.groups.iter().zip(&expected) {
        assert_eq!(group.name, want.context.name);
        let ids: Vec<i64> = group.rows.iter().map(|row| row.id).collect();
        assert_eq!(ids, want.todos.iter().map(|t| t.id).collect::<Vec<_>>());
        for row in &group.rows {
            assert_eq!(row.context_name, group.name);
            assert_eq!(row.state, TodoState::Active);
            assert_eq!(row.project_name.is_some(), row.project_id.is_some());
        }
    }
    let limit = store.preferences().unwrap().show_number_completed as usize;
    let completed = store.count_todos(&TodoFilter::completed()).unwrap() as usize;
    assert!(completed > 0);
    assert_eq!(home.completed.len(), limit.min(completed));
    assert!(
        home.completed
            .iter()
            .all(|row| row.is_completed() && row.badges[0].class == "done")
    );
}

#[test]
fn sections_partition_a_projects_open_todos() {
    let store = demo();
    let now = Timestamp::now();
    for project in store.projects().unwrap() {
        let screen = view::project_screen(&store, project.id, now).unwrap();
        let open = store
            .count_todos(&TodoFilter {
                states: vec![TodoState::Active, TodoState::Deferred, TodoState::Pending],
                ..TodoFilter::default().project(project.id)
            })
            .unwrap() as usize;
        let s = &screen.sections;
        assert_eq!(s.active.len() + s.waiting.len(), open);
        assert!(s.active.iter().all(|row| row.state == TodoState::Active));
        assert!(
            s.waiting
                .iter()
                .all(|row| row.state != TodoState::Active && !row.is_completed())
        );
        assert!(s.waiting.iter().all(|row| !row.badges.is_empty()));
        assert!(s.completed.iter().all(|row| row.is_completed()));
    }
}

#[test]
fn pending_rows_name_what_they_wait_on() {
    let mut store = seeded();
    let active = store.todos_in_state(TodoState::Active).unwrap();
    let (first, second) = (active[0].id, active[1].id);
    store.add_predecessor(second, first, now()).unwrap();
    let tickler = view::tickler(&store, now()).unwrap();
    let row = tickler.pending.iter().find(|row| row.id == second).unwrap();
    assert_eq!(row.waiting_on, [(first, active[0].description.clone())]);
    assert!(
        tickler
            .deferred
            .iter()
            .all(|row| row.state == TodoState::Deferred)
    );

    let candidates = view::predecessor_candidates(&store, second).unwrap();
    assert!(
        candidates
            .iter()
            .all(|(id, _)| *id != second && *id != first)
    );
    let open = store
        .count_todos(&TodoFilter::in_states(&[
            TodoState::Active,
            TodoState::Deferred,
            TodoState::Pending,
        ]))
        .unwrap() as usize;
    assert_eq!(candidates.len(), open - 2);
}

#[test]
fn the_sidebar_honours_its_preferences() {
    let store = seeded();
    let side = view::sidebar(&store).unwrap();
    let count = |state| {
        store
            .projects()
            .unwrap()
            .iter()
            .filter(|p| p.state == state)
            .count()
    };
    assert_eq!(side.projects.len(), count(ProjectState::Active));
    assert_eq!(
        side.completed_projects.len(),
        count(ProjectState::Completed)
    );
    assert!(
        side.contexts
            .iter()
            .all(|c| c.state == ContextState::Active)
    );

    store
        .connection()
        .execute(
            "UPDATE preferences SET show_completed_projects_in_sidebar = 0,
                    show_hidden_projects_in_sidebar = 0, show_hidden_contexts_in_sidebar = 0",
            [],
        )
        .unwrap();
    let side = view::sidebar(&store).unwrap();
    assert!(side.completed_projects.is_empty());
    assert!(side.hidden_projects.is_empty());
    assert!(side.hidden_contexts.is_empty());
    assert_eq!(side.projects.len(), count(ProjectState::Active));
}

#[test]
fn starred_lists_only_open_starred_todos() {
    let mut store = seeded();
    assert!(
        view::starred(&store, now())
            .unwrap()
            .iter()
            .all(|row| row.starred)
    );
    let active = store.todos_in_state(TodoState::Active).unwrap()[0].id;
    let done = store.todos_in_state(TodoState::Completed).unwrap()[0].id;
    store.set_starred(active, true, now()).unwrap();
    store.set_starred(done, true, now()).unwrap();
    let ids: Vec<i64> = view::starred(&store, now())
        .unwrap()
        .iter()
        .map(|row| row.id)
        .collect();
    assert!(ids.contains(&active));
    assert!(!ids.contains(&done));
}

// --- rendered screens -------------------------------------------------------------

/// Writes each main screen as an HTML file into `TRACKS_RENDER_DIR`, for
/// looking at the layout in a browser. Does nothing when the variable is unset.
#[test]
fn write_screens_for_inspection() {
    let Ok(dir) = std::env::var("TRACKS_RENDER_DIR") else {
        return;
    };
    let store = demo();
    let project = store.projects().unwrap()[0].id;
    let context = store.contexts().unwrap()[0].id;
    drop(store);
    let screens = [
        ("home", Route::Home),
        ("tickler", Route::Tickler),
        ("projects", Route::Projects),
        ("contexts", Route::Contexts),
        ("project", Route::Project(project)),
        ("context", Route::Context(context)),
        ("stats", Route::Stats),
        ("recurring", Route::Recurring),
        ("review", Route::Review),
        ("preferences", Route::Preferences),
        ("notes", Route::Notes),
    ];
    for (name, route) in screens {
        let body = render(demo(), route);
        let page = format!("<!doctype html><meta charset=utf-8><div id=main>{body}</div>");
        std::fs::write(format!("{dir}/{name}.html"), page).unwrap();
    }
}

#[test]
fn home_renders_every_next_action_and_the_frame() {
    let store = seeded();
    let home = view::home(&store, Timestamp::now()).unwrap();
    let html = render(store, Route::Home);
    assert!(html.contains("<nav class=\"top\""));
    assert!(html.contains("class=\"nav current\""));
    assert!(html.contains("<datalist id=\"context-names\""));
    assert!(html.contains("Add todo"));
    for group in &home.groups {
        assert!(html.contains(&format!("@{}", group.name)), "{}", group.name);
        for row in &group.rows {
            assert!(
                html.contains(&format!("data-id=\"{}\"", row.id)),
                "{}",
                row.description
            );
        }
    }
    let shown = html.matches("<li class=\"todo ").count();
    let expected: usize =
        home.groups.iter().map(|g| g.rows.len()).sum::<usize>() + home.completed.len();
    assert_eq!(shown, expected);
}

#[test]
fn text_from_the_database_is_escaped() {
    let mut store = seeded();
    let context = store
        .contexts()
        .unwrap()
        .iter()
        .find(|c| c.state == ContextState::Active)
        .unwrap()
        .id;
    store
        .create_todo(
            NewTodo::new("<script>alert(1)</script> & co", context),
            now(),
        )
        .unwrap();
    let html = render(store, Route::Context(context));
    assert!(!html.contains("<script>alert"));
    assert!(html.contains("&#60;script&#62;alert(1)&#60;/script&#62; &#38; co"));
}

#[test]
fn every_screen_renders_for_seed_and_demo_data() {
    for make in [seeded as fn() -> Store, demo] {
        let store = make();
        let mut routes = vec![
            (Route::Home, "Home"),
            (Route::Starred, "Starred"),
            (Route::Tickler, "Tickler"),
            (Route::Projects, "Add project"),
            (Route::Contexts, "Add context"),
            (Route::Recurring, "New recurring todo"),
            (Route::Notes, "Add note"),
            (Route::Review, "Due for review"),
            (Route::Calendar, "Calendar"),
            (Route::Done, "Everything completed"),
            (Route::Stats, "Todos per month"),
            (Route::Search("the".into()), "found."),
            (Route::Search(String::new()), "Type something"),
            (Route::Preferences, "Time zone"),
            (Route::Data, "Back up now"),
        ];
        let contexts = store.contexts().unwrap();
        let projects = store.projects().unwrap();
        let tags = store.tags().unwrap();
        drop(store);
        for context in &contexts {
            routes.push((Route::Context(context.id), context.name.as_str()));
        }
        for project in &projects {
            routes.push((Route::Project(project.id), project.name.as_str()));
        }
        for tag in &tags {
            routes.push((Route::Tag(tag.clone()), "Tagged"));
        }
        for (route, expect) in routes {
            let html = render(make(), route.clone());
            assert!(!html.contains("Could not load"), "{route:?}");
            assert!(html.contains("<main>"), "{route:?}");
            assert!(html.contains("class=\"screen\""), "{route:?}");
            let escaped = expect.replace('&', "&#38;").replace('\'', "&#39;");
            assert!(
                html.contains(expect) || html.contains(&escaped),
                "{route:?} lacks {expect:?}"
            );
        }
    }
}

#[test]
fn a_missing_context_or_project_shows_an_error_not_a_blank_screen() {
    assert!(render(seeded(), Route::Context(9999)).contains("Could not load this screen"));
    assert!(render(seeded(), Route::Project(9999)).contains("Could not load this screen"));
}

#[test]
fn an_empty_database_renders_with_guidance() {
    let html = render(Store::open_in_memory().unwrap(), Route::Home);
    assert!(html.contains("No next actions. Add one above."));
    let html = render(Store::open_in_memory().unwrap(), Route::Tickler);
    assert!(html.contains("Nothing is deferred."));
}

// --- Phase 4: recurring form ------------------------------------------------------

use tracks_app::data::{self, Export};
use tracks_app::recurring_form::{self, RecurringForm, describe};
use tracks_core::recurrence::{DayInMonth, Ends, Pattern, Recurrence, Target, WeekdaySet};

fn recurring_form(context: &str) -> RecurringForm {
    RecurringForm {
        description: "Recurs".into(),
        context: context.into(),
        ..RecurringForm::default()
    }
}

#[test]
fn the_recurring_form_builds_each_kind_of_pattern() {
    let base = RecurringForm::default();
    assert_eq!(base.recurrence().unwrap().pattern, Pattern::EveryNDays(1));
    assert_eq!(
        base.recurrence().unwrap().target,
        Target::DueDate {
            show_days_before: None
        }
    );
    assert_eq!(base.recurrence().unwrap().ends, Ends::Never);

    let work = RecurringForm {
        work_days_only: true,
        every: "junk".into(),
        ..base.clone()
    };
    assert_eq!(work.recurrence().unwrap().pattern, Pattern::WorkDays);

    let mut weekly = RecurringForm {
        period: "weekly".into(),
        every: "2".into(),
        ..base.clone()
    };
    assert!(weekly.recurrence().is_err(), "no weekday chosen");
    weekly.weekdays[1] = true;
    weekly.weekdays[5] = true;
    let days =
        WeekdaySet::new([jiff::civil::Weekday::Monday, jiff::civil::Weekday::Friday]).unwrap();
    assert_eq!(
        weekly.recurrence().unwrap().pattern,
        Pattern::Weekly { interval: 2, days }
    );

    let monthly = RecurringForm {
        period: "monthly".into(),
        every: "3".into(),
        day: "15".into(),
        ..base.clone()
    };
    assert_eq!(
        monthly.recurrence().unwrap().pattern,
        Pattern::Monthly {
            interval: 3,
            day: DayInMonth::fixed(15).unwrap()
        }
    );

    let yearly = RecurringForm {
        period: "yearly".into(),
        by_weekday: true,
        ordinal: "5".into(),
        weekday: "5".into(),
        month: "11".into(),
        start_from: "2026-04-01".into(),
        ends: "times".into(),
        ends_times: "3".into(),
        target: "show_from".into(),
        ..base.clone()
    };
    let r = yearly.recurrence().unwrap();
    assert_eq!(
        r.pattern,
        Pattern::Yearly {
            month: 11,
            day: DayInMonth::relative(5, 5).unwrap()
        }
    );
    assert_eq!(r.start_from, Some(date(2026, 4, 1).at(0, 0, 0, 0)));
    assert_eq!(r.ends, Ends::AfterOccurrences(3));
    assert_eq!(r.target, Target::ShowFromDate);

    let until = RecurringForm {
        ends: "date".into(),
        ends_date: "2026-12-31".into(),
        show_days_before: "4".into(),
        ..base.clone()
    };
    let r = until.recurrence().unwrap();
    assert_eq!(r.ends, Ends::OnDate(date(2026, 12, 31).at(0, 0, 0, 0)));
    assert_eq!(
        r.target,
        Target::DueDate {
            show_days_before: Some(4)
        }
    );

    for bad in [
        RecurringForm {
            every: "0".into(),
            ..base.clone()
        },
        RecurringForm {
            every: "two".into(),
            ..base.clone()
        },
        RecurringForm {
            period: "monthly".into(),
            day: "32".into(),
            ..base.clone()
        },
        RecurringForm {
            period: "yearly".into(),
            month: "13".into(),
            ..base.clone()
        },
        RecurringForm {
            ends: "times".into(),
            ends_times: "0".into(),
            ..base.clone()
        },
        RecurringForm {
            ends: "date".into(),
            ..base.clone()
        },
        RecurringForm {
            show_days_before: "-1".into(),
            ..base.clone()
        },
    ] {
        assert!(bad.recurrence().is_err(), "{bad:?}");
    }
}

#[test]
fn every_stored_series_round_trips_through_the_form() {
    for store in [seeded(), demo()] {
        let all = store.recurring_todos().unwrap();
        assert!(!all.is_empty());
        for series in all {
            let form = RecurringForm::from_series(&store, &series);
            assert_eq!(
                form.recurrence().unwrap(),
                series.recurrence,
                "{}",
                series.description
            );
            assert_eq!(form.description, series.description);
        }
    }
}

#[test]
fn adding_and_saving_a_recurring_todo_through_the_form() {
    let mut store = seeded();
    let before = store.contexts().unwrap().len();
    let mut blank = recurring_form("new recurring context");
    blank.description = " ".into();
    assert!(recurring_form::add_recurring(&mut store, &blank, now()).is_err());
    assert!(recurring_form::add_recurring(&mut store, &recurring_form(""), now()).is_err());
    let mut bad = recurring_form("new recurring context");
    bad.every = "0".into();
    assert!(recurring_form::add_recurring(&mut store, &bad, now()).is_err());
    assert_eq!(
        store.contexts().unwrap().len(),
        before,
        "a rejected form creates nothing"
    );

    let mut form = recurring_form("new recurring context");
    form.tags = "chore".into();
    let (series, first) = recurring_form::add_recurring(&mut store, &form, now()).unwrap();
    assert_eq!(first.recurring_todo_id, Some(series.id));
    assert_eq!(store.clock().unwrap().date(first.due.unwrap()), today());
    assert_eq!(store.todo_tags(first.id).unwrap(), ["chore"]);

    let mut edit = RecurringForm::from_series(&store, &series);
    assert_eq!(edit, form);
    edit.description = "Recurs weekly".into();
    edit.period = "weekly".into();
    edit.weekdays[3] = true;
    let saved = recurring_form::save_recurring(&mut store, series.id, &edit, now()).unwrap();
    assert_eq!(saved.description, "Recurs weekly");
    assert_eq!(RecurringForm::from_series(&store, &saved), edit);
}

#[test]
fn patterns_are_described_in_words() {
    let iso = |d: Date| d.to_string();
    let with = |pattern| Recurrence {
        start_from: None,
        ends: Ends::Never,
        target: Target::ShowFromDate,
        pattern,
    };
    let days =
        WeekdaySet::new([jiff::civil::Weekday::Monday, jiff::civil::Weekday::Friday]).unwrap();
    assert_eq!(describe(&with(Pattern::EveryNDays(1)), iso), "Every day");
    assert_eq!(describe(&with(Pattern::EveryNDays(3)), iso), "Every 3 days");
    assert_eq!(describe(&with(Pattern::WorkDays), iso), "Every work day");
    assert_eq!(
        describe(&with(Pattern::Weekly { interval: 2, days }), iso),
        "Every 2 weeks on Monday, Friday"
    );
    assert_eq!(
        describe(
            &with(Pattern::Monthly {
                interval: 1,
                day: DayInMonth::fixed(15).unwrap()
            }),
            iso
        ),
        "Every month on day 15"
    );
    assert_eq!(
        describe(
            &with(Pattern::Monthly {
                interval: 2,
                day: DayInMonth::relative(5, 5).unwrap()
            }),
            iso
        ),
        "Every 2 months on the last Friday"
    );
    assert_eq!(
        describe(
            &with(Pattern::Yearly {
                month: 3,
                day: DayInMonth::fixed(14).unwrap()
            }),
            iso
        ),
        "Every year on 14 March"
    );
    assert_eq!(
        describe(
            &with(Pattern::Yearly {
                month: 11,
                day: DayInMonth::relative(4, 4).unwrap()
            }),
            iso
        ),
        "Every year on the fourth Thursday of November"
    );
    let bounded = Recurrence {
        start_from: Some(date(2026, 4, 1).at(0, 0, 0, 0)),
        ends: Ends::OnDate(date(2026, 9, 1).at(0, 0, 0, 0)),
        ..with(Pattern::EveryNDays(1))
    };
    assert_eq!(
        describe(&bounded, iso),
        "Every day, from 2026-04-01, until 2026-09-01"
    );
    let counted = Recurrence {
        ends: Ends::AfterOccurrences(5),
        ..with(Pattern::WorkDays)
    };
    assert_eq!(describe(&counted, iso), "Every work day, 5 times");
}

// --- Phase 4: view models -----------------------------------------------------------

#[test]
fn done_pages_cover_every_completed_todo_once() {
    let store = demo();
    let now = Timestamp::now();
    let total = store.count_todos(&TodoFilter::completed()).unwrap();
    assert!(total > view::DONE_PER_PAGE);
    let first = view::done(&store, 1, now).unwrap();
    assert_eq!(first.total, total);
    assert_eq!(first.pages, total.div_ceil(view::DONE_PER_PAGE));
    let mut seen = std::collections::HashSet::new();
    for page in 1..=first.pages {
        let data = view::done(&store, page, now).unwrap();
        assert_eq!(data.page, page);
        for row in data.all {
            assert!(row.is_completed());
            assert!(seen.insert(row.id), "todo {} on two pages", row.id);
        }
    }
    assert_eq!(seen.len() as u32, total);
    // Out-of-range pages clamp instead of showing nothing.
    assert_eq!(view::done(&store, 999, now).unwrap().page, first.pages);
    assert_eq!(view::done(&store, 0, now).unwrap().page, 1);
}

#[test]
fn calendar_sections_hold_every_open_dated_todo_in_order() {
    let store = demo();
    let sections = view::calendar(&store, Timestamp::now()).unwrap();
    assert_eq!(sections.len(), 5);
    let rows: Vec<&view::TodoRow> = sections.iter().flat_map(|(_, rows)| rows).collect();
    let dated = store
        .find_todos(&TodoFilter::in_states(&[
            TodoState::Active,
            TodoState::Deferred,
            TodoState::Pending,
        ]))
        .unwrap()
        .iter()
        .filter(|t| t.due.is_some())
        .count();
    assert!(dated > 0);
    assert_eq!(rows.len(), dated);
    assert!(rows.windows(2).all(|pair| pair[0].due <= pair[1].due));
}

#[test]
fn review_lists_match_the_store_and_marking_reviewed_moves_a_project() {
    let mut store = demo();
    let now = Timestamp::now();
    let review = view::review(&store, now).unwrap();
    let due: Vec<i64> = review.sections[0].2.iter().map(|l| l.project.id).collect();
    assert_eq!(
        due,
        store
            .review(now)
            .unwrap()
            .needs_review
            .iter()
            .map(|p| p.id)
            .collect::<Vec<_>>()
    );
    assert!(!due.is_empty(), "the demo data has projects due for review");
    store.mark_project_reviewed(due[0], now).unwrap();
    let review = view::review(&store, now).unwrap();
    assert!(review.sections[0].2.iter().all(|l| l.project.id != due[0]));
    let current = review.sections[3]
        .2
        .iter()
        .find(|l| l.project.id == due[0])
        .unwrap();
    assert_eq!(current.reviewed, "Reviewed today");
}

#[test]
fn stats_charts_are_well_formed_and_agree_with_the_totals() {
    for store in [seeded(), demo()] {
        let now = Timestamp::now();
        let stats = view::stats(&store, now).unwrap();
        let ids: Vec<&str> = stats.charts.iter().map(|c| c.id).collect();
        assert_eq!(
            ids,
            [
                "monthly",
                "daily",
                "completion-time",
                "running-all",
                "running-visible",
                "open-per-week",
                "weekday-all",
                "weekday-month",
                "hour-all",
                "hour-month"
            ]
        );
        for chart in &stats.charts {
            assert!(!chart.series.is_empty(), "{}", chart.id);
            for series in &chart.series {
                assert_eq!(series.values.len(), chart.labels.len(), "{}", chart.id);
                assert!(series.values.iter().all(|v| *v >= 0.0));
            }
            if let Some((_, extra)) = &chart.extra {
                assert_eq!(extra.len(), chart.labels.len(), "{}", chart.id);
            }
        }
        let chart = |id: &str| stats.charts.iter().find(|c| c.id == id).unwrap();
        let sum =
            |id: &str, series: usize| chart(id).series[series].values.iter().sum::<f64>() as u32;
        let totals = store.totals().unwrap();
        assert_eq!(sum("weekday-all", 0), totals.all_actions);
        assert_eq!(sum("weekday-all", 1), totals.completed_actions);
        assert_eq!(sum("hour-all", 0), totals.all_actions);
        assert_eq!(sum("running-all", 0), totals.incomplete_actions);
        assert_eq!(chart("monthly").labels.len(), 13);
        assert_eq!(chart("daily").labels.len(), 31);
        assert_eq!(chart("hour-all").labels.len(), 24);

        // Selecting each bar of a running-time chart lists exactly its todos.
        for (id, visible) in [("running-all", false), ("running-visible", true)] {
            let values = &chart(id).series[0].values;
            for (week, value) in values.iter().enumerate() {
                let last = week + 1 == values.len();
                let rows = view::running_todos(&store, visible, week as i64, last, now).unwrap();
                assert_eq!(rows.len() as f64, *value, "{id} week {week}");
            }
        }
        assert_eq!(stats.rankings.len(), 5);
        assert_eq!(stats.tag_clouds.len(), 2);
        assert!(stats.tag_clouds[0].1.iter().all(|(_, _, size)| *size <= 9));
    }
}

#[test]
fn search_finds_across_kinds_and_notes_render_as_markdown() {
    let mut store = seeded();
    let project = store.projects().unwrap()[0].id;
    store
        .add_note(
            project,
            "Remember the **zanzibar** plan\n\n<script>x()</script>",
            now(),
        )
        .unwrap();
    let context = store.contexts().unwrap()[0].id;
    store
        .create_todo(NewTodo::new("Book zanzibar flights", context), now())
        .unwrap();
    let found = view::search(&store, "ZANZIBAR", now()).unwrap();
    assert_eq!(found.open.len(), 1);
    assert_eq!(found.notes.len(), 1);
    assert_eq!(found.total, 2);
    assert!(found.notes[0].html.contains("<strong>zanzibar</strong>"));
    assert!(!found.notes[0].html.contains("script"));

    let html = render(store, Route::Project(project));
    assert!(
        html.contains("<strong>zanzibar</strong>"),
        "note Markdown is rendered on the project screen"
    );
    assert!(!html.contains("<script>x()"));
}

// --- Phase 4: data files -------------------------------------------------------------

fn scratch_dir(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("tracks-app-test-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn exports_write_stamped_files_and_never_overwrite() {
    let dir = scratch_dir("export");
    let store = seeded();
    let folder = dir.display().to_string();
    let todos = data::export(&store, Export::TodosCsv, &folder, now()).unwrap();
    let notes = data::export(&store, Export::NotesCsv, &folder, now()).unwrap();
    let ical = data::export(&store, Export::Ical, &folder, now()).unwrap();
    assert_eq!(
        todos.file_name().unwrap(),
        "tracks-todos-20260311T153045Z.csv"
    );
    let rows = std::fs::read_to_string(&todos).unwrap().lines().count() as u32;
    assert!(
        rows > store.count_todos(&TodoFilter::default()).unwrap(),
        "a header and every todo"
    );
    assert!(
        !std::fs::read_to_string(&notes).unwrap().trim().is_empty(),
        "at least a header"
    );
    assert!(
        std::fs::read_to_string(&ical)
            .unwrap()
            .starts_with("BEGIN:VCALENDAR")
    );
    assert!(
        data::export(&store, Export::TodosCsv, &folder, now()).is_err(),
        "same name again"
    );
    assert!(data::export(&store, Export::TodosCsv, "/no/such/folder", now()).is_err());
    assert!(data::export(&store, Export::TodosCsv, "  ", now()).is_err());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn backup_then_restore_brings_back_the_data_and_keeps_a_safety_copy() {
    let dir = scratch_dir("restore");
    let db = dir.join("tracks.db");
    let mut store = Store::open(&db).unwrap();
    store.load_test_seed(now()).unwrap();
    let folder = dir.display().to_string();
    let count = |store: &Store| store.count_todos(&TodoFilter::default()).unwrap();
    let original = count(&store);

    let backup = data::backup(&store, &folder, now()).unwrap();
    let context = store.contexts().unwrap()[0].id;
    store
        .create_todo(NewTodo::new("made after the backup", context), now())
        .unwrap();
    assert_eq!(count(&store), original + 1);

    let listed = data::list_backups(&[data::backups_folder(&db), dir.clone()], Some(&db));
    assert_eq!(listed.len(), 1, "the backup, not the live database");
    assert_eq!(listed[0].path, backup);
    assert_eq!(listed[0].info.todos, original);

    // Something that is not a backup is refused and changes nothing.
    let junk = dir.join("junk.db");
    std::fs::write(&junk, "not a database").unwrap();
    assert!(data::restore(&mut store, Some(&db), &junk.display().to_string(), now()).is_err());
    assert!(data::restore(&mut store, Some(&db), "/no/such/file.db", now()).is_err());
    assert_eq!(count(&store), original + 1);
    assert!(
        !data::backups_folder(&db).exists(),
        "a refused restore saves no safety copy"
    );

    let done = data::restore(&mut store, Some(&db), &backup.display().to_string(), now()).unwrap();
    assert_eq!(done.info.todos, original);
    assert_eq!(count(&store), original);
    let safety = done.previous.unwrap();
    assert_eq!(
        tracks_store::inspect_backup(&safety).unwrap().todos,
        original + 1
    );
    assert_eq!(
        data::list_backups(&[data::backups_folder(&db), dir.clone()], Some(&db)).len(),
        2
    );
    drop(store);
    std::fs::remove_dir_all(dir).unwrap();
}
