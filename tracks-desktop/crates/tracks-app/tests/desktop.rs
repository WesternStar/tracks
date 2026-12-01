//! The desktop polish, without a window: translations, links, daily backups,
//! notification wording, drag-and-drop ordering, and the preferences behind
//! them.

use std::path::PathBuf;

use dioxus::prelude::*;
use jiff::civil::date;
use jiff::{Timestamp, ToSpan};
use tracks_app::forms::{TodoForm, dropped};
use tracks_app::links::{self, Action, Link};
use tracks_app::view::due_badge;
use tracks_app::{App, Route, data, i18n, notices};
use tracks_store::{DueStyle, NewTodo, Store, Theme};

/// Wednesday 11 March 2026.
fn now() -> Timestamp {
    "2026-03-11T15:30:45Z".parse().unwrap()
}

fn seeded() -> Store {
    let mut store = Store::open_in_memory().unwrap();
    store.load_test_seed(now()).unwrap();
    store
}

fn render(store: Store, route: Route) -> String {
    tracks_app::install(store, route);
    let mut dom = VirtualDom::new(App);
    dom.rebuild_in_place();
    dioxus_ssr::render(&dom)
}

fn scratch_dir(name: &str) -> PathBuf {
    let dir =
        std::env::temp_dir().join(format!("tracks-desktop-test-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

// --- translations -----------------------------------------------------------------

/// Every `t("...")` and `tf("...")` in the source names a key in `en.txt`.
#[test]
fn every_phrase_the_source_looks_up_exists() {
    let keys = i18n::keys();
    let src = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = vec![];
    let mut dirs = vec![src];
    while let Some(dir) = dirs.pop() {
        for entry in std::fs::read_dir(dir).unwrap().flatten() {
            let path = entry.path();
            if path.is_dir() {
                dirs.push(path);
            } else if path.extension().is_some_and(|ext| ext == "rs") {
                files.push(path);
            }
        }
    }
    let mut looked_up = 0;
    for file in files {
        let text = std::fs::read_to_string(&file).unwrap();
        for marker in ["t(\"", "tf(\"", "t(\\\""] {
            for (at, _) in text.match_indices(marker) {
                // Skip longer names that merely end in `t(`, such as `format(`.
                let before = text[..at].chars().next_back();
                if before.is_some_and(|c| c.is_alphanumeric() || c == '_') {
                    continue;
                }
                let rest = &text[at + marker.len()..];
                let key = &rest[..rest.find(['"', '\\']).unwrap()];
                assert!(
                    keys.contains(&key),
                    "{}: {key:?} is not in locales/en.txt",
                    file.display()
                );
                looked_up += 1;
            }
        }
    }
    assert!(looked_up > 40, "found only {looked_up} lookups");
}

/// The generated files hold only keys the app knows, and keep placeholders.
#[test]
fn locale_files_match_the_english_keys() {
    let keys = i18n::keys();
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("locales");
    let mut files = 0;
    for entry in std::fs::read_dir(dir).unwrap().flatten() {
        let path = entry.path();
        let code = path.file_stem().unwrap().to_str().unwrap().to_owned();
        assert!(
            i18n::LOCALES.iter().any(|(known, _)| *known == code),
            "{code} has a file but is not offered"
        );
        files += 1;
        for line in std::fs::read_to_string(&path).unwrap().lines() {
            if line.starts_with('#') || line.trim().is_empty() {
                continue;
            }
            let (key, text) = line.split_once('=').unwrap();
            let key = key.trim();
            assert!(keys.contains(&key), "{code}: unknown key {key:?}");
            i18n::set_locale(None);
            for placeholder in ["%{days}", "%{date}"] {
                assert_eq!(
                    i18n::t(keys[keys.iter().position(|k| *k == key).unwrap()])
                        .contains(placeholder),
                    text.contains(placeholder),
                    "{code}: {key} and its English differ over {placeholder}"
                );
            }
        }
    }
    assert_eq!(files, i18n::LOCALES.len());
}

#[test]
fn phrases_follow_the_language_and_fall_back_to_english() {
    i18n::set_locale(Some("de"));
    assert_eq!(i18n::locale(), "de");
    assert_eq!(i18n::t("nav.preferences"), "Einstellungen");
    // Not translated by Rails, so English.
    assert_eq!(i18n::t("nav.data"), "Data");
    assert_eq!(
        i18n::tf("due.in_days", &[("days", "3")]),
        "Fällig in 3 Tagen"
    );
    assert_eq!(i18n::weekday_names()[1], "Montag");
    assert_eq!(i18n::month_names()[2], "März");

    i18n::set_locale(Some("xx"));
    assert_eq!(i18n::locale(), "en");
    assert_eq!(i18n::t("nav.preferences"), "Preferences");
    i18n::set_locale(None);
    assert_eq!(i18n::t("no.such.key"), "no.such.key");
}

#[test]
fn dates_use_the_languages_day_and_month_names() {
    let day = date(2026, 3, 11);
    i18n::set_locale(None);
    assert_eq!(
        i18n::format_date("%A, %d %B %Y", day).unwrap(),
        "Wednesday, 11 March 2026"
    );
    assert_eq!(i18n::format_date("%a %-d %b", day).unwrap(), "Wed 11 Mar");
    i18n::set_locale(Some("de"));
    assert_eq!(
        i18n::format_date("%A, %d %B %Y", day).unwrap(),
        "Mittwoch, 11 März 2026"
    );
    // A literal percent sign and an unknown code behave as before.
    assert_eq!(i18n::format_date("100%% %Y", day).unwrap(), "100% 2026");
    assert!(i18n::format_date("%Q", day).is_err());
    i18n::set_locale(None);
}

#[test]
fn due_labels_follow_the_style_and_the_language() {
    let today = date(2026, 3, 11);
    let label = |offset: i64, style| {
        let due = today.checked_add(offset.days()).unwrap();
        due_badge(due, today, "DATE", style).text
    };
    i18n::set_locale(None);
    assert_eq!(label(3, DueStyle::InDays), "Due in 3 days");
    assert_eq!(label(3, DueStyle::OnWeekday), "Due on Saturday");
    // Beyond a week both styles show the date.
    assert_eq!(label(9, DueStyle::OnWeekday), "Due DATE");
    assert_eq!(label(0, DueStyle::OnWeekday), "Due today");
    i18n::set_locale(Some("de"));
    assert_eq!(label(3, DueStyle::OnWeekday), "Fällig am Samstag");
    assert_eq!(label(-2, DueStyle::InDays), "Überfällig mit 2 Tagen");
    i18n::set_locale(None);
}

#[test]
fn the_window_renders_in_the_chosen_language_and_theme() {
    let mut store = seeded();
    let english = render(seeded(), Route::Home);
    assert!(english.contains(">Preferences<"));
    assert!(english.contains("prefers-color-scheme: dark"));

    let mut prefs = store.preferences().unwrap();
    prefs.locale = Some("de".into());
    prefs.theme = Theme::Dark;
    prefs.title_date_format = "%A %Y".into();
    store.update_preferences(&prefs).unwrap();
    let html = render(store, Route::Home);
    assert!(html.contains(">Einstellungen<"), "navigation is German");
    assert!(html.contains(">Aktive Kontexte<"), "sidebar is German");
    assert!(html.contains("color-scheme: dark;"));
    assert!(!html.contains("prefers-color-scheme"), "theme is forced");
    let weekday = i18n::format_date(
        "%A",
        Store::open_in_memory()
            .unwrap()
            .clock()
            .unwrap()
            .date(Timestamp::now()),
    )
    .unwrap();
    assert!(html.contains(&weekday), "the heading date is German");
    i18n::set_locale(None);
}

#[test]
fn preferences_screen_offers_every_setting() {
    let html = render(seeded(), Route::Preferences);
    for name in [
        "title_date_format",
        "due_style",
        "locale",
        "theme",
        "backup_daily",
        "backup_keep",
        "notify_due",
        "quick_add_hotkey",
        "keep_in_tray",
        "external_editor",
    ] {
        assert!(html.contains(&format!("name=\"{name}\"")), "{name} missing");
    }
    for (_, language) in i18n::LOCALES {
        assert!(html.contains(language), "{language} missing");
    }
}

// --- links ------------------------------------------------------------------------

#[test]
fn links_name_screens_and_carry_todos() {
    let show = |link: &str| links::parse(link).unwrap();
    assert_eq!(show("tracks:"), Link::Activate);
    assert_eq!(show("tracks://"), Link::Activate);
    assert_eq!(show("tracks:tickler"), Link::Show(Route::Tickler));
    assert_eq!(show("tracks://stats/"), Link::Show(Route::Stats));
    assert_eq!(
        show("tracks:search?q=call+the%20plumber"),
        Link::Show(Route::Search("call the plumber".into()))
    );
    assert_eq!(
        show("tracks:tag/caf%C3%A9"),
        Link::Show(Route::Tag("café".into()))
    );
    assert_eq!(
        show("tracks:project/Build%20a+b"),
        Link::Project("Build a+b".into())
    );
    assert_eq!(show("tracks:quick-add"), Link::QuickAdd);
    assert_eq!(
        show("tracks:add?description=Buy+milk&context=errand&due=2026-12-01&tags=a%2Cb&x=1"),
        Link::Add(TodoForm {
            description: "Buy milk".into(),
            context: "errand".into(),
            due: "2026-12-01".into(),
            tags: "a,b".into(),
            ..TodoForm::default()
        })
    );

    for bad in [
        "https://example.com",
        "tracks:nonsense",
        "tracks:project",
        "tracks:tag/",
        "tracks:home/extra",
        "tracks:tag/%ZZ",
        "tracks:tag/%FF",
        "tracks:search?q=%2",
    ] {
        assert!(links::parse(bad).is_err(), "{bad} should be refused");
    }
}

#[test]
fn links_resolve_names_and_never_change_data() {
    let store = seeded();
    let project = store.projects().unwrap().remove(0);
    let context = store.contexts().unwrap().remove(0);
    let todos = store.count_todos(&Default::default()).unwrap();
    let act = |link: Link| links::resolve(&store, link);

    assert_eq!(
        act(Link::Project(project.name.clone())).unwrap(),
        Action::Go(Route::Project(project.id))
    );
    assert_eq!(
        act(Link::Context(context.name.clone())).unwrap(),
        Action::Go(Route::Context(context.id))
    );
    assert!(act(Link::Project("No such project".into())).is_err());
    assert!(act(Link::Context("No such context".into())).is_err());
    assert_eq!(
        act(Link::QuickAdd).unwrap(),
        Action::Draft(TodoForm::default())
    );
    let form = TodoForm {
        description: "From a link".into(),
        context: "A context that does not exist".into(),
        ..TodoForm::default()
    };
    assert_eq!(act(Link::Add(form.clone())).unwrap(), Action::Draft(form));
    assert_eq!(store.count_todos(&Default::default()).unwrap(), todos);
    assert_eq!(store.contexts().unwrap().len(), 10);
}

#[test]
fn a_second_start_finds_the_first_and_leaves_it_links() {
    let dir = scratch_dir("links");
    let db = dir.join("tracks.db");
    assert!(links::receive(&db).is_empty(), "no inbox yet");

    let first = links::claim(&db).unwrap();
    assert!(first.is_some());
    assert!(links::claim(&db).unwrap().is_none(), "already running");

    links::send(&db, "tracks:tickler").unwrap();
    links::send(&db, "tracks:add?description=Two").unwrap();
    // A half-written link is not picked up.
    std::fs::write(dir.join("tracks.db.inbox").join("0-1.part"), "tracks:home").unwrap();
    assert_eq!(
        links::receive(&db),
        ["tracks:tickler", "tracks:add?description=Two"]
    );
    assert!(
        links::receive(&db).is_empty(),
        "each link is delivered once"
    );

    drop(first);
    // Another test starting a program at this moment holds a copy of the lock
    // until that program is running, so allow it a moment.
    let freed = (0..50).any(|_| {
        let free = links::claim(&db).unwrap().is_some();
        if !free {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        free
    });
    assert!(freed, "free again after exit");
    // A different database beside it is not affected.
    let _held = links::claim(&db).unwrap();
    assert!(links::claim(&dir.join("other.db")).unwrap().is_some());
    let _ = std::fs::remove_dir_all(dir);
}

// --- daily backups ----------------------------------------------------------------

#[test]
fn daily_backups_are_made_once_a_day_and_pruned() {
    let dir = scratch_dir("daily");
    let db = dir.join("tracks.db");
    let mut store = Store::open(&db).unwrap();
    store.load_test_seed(now()).unwrap();
    let backups = dir.join("backups");

    // Files that are not daily backups are never touched.
    std::fs::create_dir_all(&backups).unwrap();
    for other in [
        "before-restore-20260101T000000Z.db",
        "daily-notes.db",
        "daily-2026-01-01.txt",
    ] {
        std::fs::write(backups.join(other), "keep me").unwrap();
    }

    let first = data::daily_backup(&store, &db, 3, now()).unwrap();
    assert_eq!(first, Some(backups.join("daily-2026-03-11.db")));
    assert_eq!(
        tracks_store::inspect_backup(first.unwrap()).unwrap().todos,
        17
    );
    // Later the same day: nothing new.
    let later = now().checked_add(3.hours()).unwrap();
    assert_eq!(data::daily_backup(&store, &db, 3, later).unwrap(), None);

    for day in 1..=4 {
        let at = now().checked_add((24 * day).hours()).unwrap();
        assert!(data::daily_backup(&store, &db, 3, at).unwrap().is_some());
    }
    let mut names: Vec<String> = std::fs::read_dir(&backups)
        .unwrap()
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    assert_eq!(
        names,
        [
            "before-restore-20260101T000000Z.db",
            "daily-2026-01-01.txt",
            "daily-2026-03-13.db",
            "daily-2026-03-14.db",
            "daily-2026-03-15.db",
            "daily-notes.db",
        ]
    );
    // The day is the user's, not UTC's: late evening in New York is the next
    // day in UTC but still the same day there.
    store.set_time_zone("America/New_York").unwrap();
    let evening: Timestamp = "2026-03-16T02:00:00Z".parse().unwrap();
    assert_eq!(data::daily_backup(&store, &db, 3, evening).unwrap(), None);
    drop(store);
    let _ = std::fs::remove_dir_all(dir);
}

// --- notifications ------------------------------------------------------------------

#[test]
fn the_due_notice_counts_todos_due_today_or_overdue() {
    let mut store = Store::open_in_memory().unwrap();
    let context = store.create_context("desk", now()).unwrap();
    let nothing = notices::due(&store, now()).unwrap();
    assert_eq!(nothing.day, date(2026, 3, 11));
    assert_eq!(nothing.notice(), None);
    assert_eq!(nothing.tooltip(), "Tracks: nothing due today");

    let add = |store: &mut Store, description: &str, offset: i64| {
        let mut todo = NewTodo::new(description, context.id);
        todo.due = Some(date(2026, 3, 11).checked_add(offset.days()).unwrap());
        store.create_todo(todo, now()).unwrap()
    };
    add(&mut store, "Due today", 0);
    add(&mut store, "Due tomorrow", 1);
    let one = notices::due(&store, now()).unwrap();
    assert_eq!(one.todos, ["Due today"]);
    assert_eq!(one.tooltip(), "Tracks: 1 todo due today or overdue");
    let notice = one.notice().unwrap();
    assert_eq!(notice.title, "1 todo due today or overdue");
    assert_eq!(notice.body, "Due today");

    for n in 0..6 {
        add(&mut store, &format!("Overdue {n}"), -1 - n);
    }
    let done = add(&mut store, "Finished", 0);
    store.complete_todo(done.id, now()).unwrap();
    let many = notices::due(&store, now()).unwrap();
    assert_eq!(many.todos.len(), 7);
    let notice = many.notice().unwrap();
    assert_eq!(notice.title, "7 todos due today or overdue");
    assert_eq!(notice.body.lines().count(), 6);
    assert!(notice.body.ends_with("and 2 more"));
}

#[test]
fn the_tickler_notice_names_what_came_back() {
    assert_eq!(notices::returned(&[]), None);
    let one = notices::returned(&["Call the bank".into()]).unwrap();
    assert_eq!(one.title, "1 todo is back from the tickler");
    let two = notices::returned(&["a".into(), "b".into()]).unwrap();
    assert_eq!(two.title, "2 todos are back from the tickler");
    assert_eq!(two.body, "a\nb");
}

// --- ordering -----------------------------------------------------------------------

#[test]
fn a_dragged_row_takes_the_place_of_the_row_it_is_dropped_on() {
    let all = [1, 2, 3, 4];
    assert_eq!(dropped(&all, &all, 1, 3), [2, 3, 1, 4]);
    assert_eq!(dropped(&all, &all, 4, 2), [1, 4, 2, 3]);
    assert_eq!(dropped(&all, &all, 2, 2), all);
    assert_eq!(dropped(&all, &all, 9, 2), all);
    // Contexts share one order across sections; a drag stays in its section.
    let peers = [1, 3];
    assert_eq!(dropped(&all, &peers, 3, 1), [3, 1, 2, 4]);
    assert_eq!(dropped(&all, &peers, 1, 2), all);
    assert_eq!(dropped(&all, &peers, 2, 1), all);
}

// --- the user's own editor ----------------------------------------------------------

#[test]
fn editor_commands_split_into_words() {
    use tracks_app::external::split;
    assert_eq!(split("gvim -f").unwrap(), ["gvim", "-f"]);
    assert_eq!(
        split("  kitty  -e 'my editor' --flag=\"a b\" ''").unwrap(),
        ["kitty", "-e", "my editor", "--flag=a b", ""]
    );
    assert!(split("   ").unwrap().is_empty());
    assert!(split("gvim 'oops").is_err());
}

#[cfg(unix)]
#[test]
fn the_editor_command_edits_the_text() {
    use tracks_app::external::edit;
    // The file name goes at the end, where the script sees it as $0.
    let appended = edit(r#"sh -c 'printf "%s\n" " and more" >> "$0"'"#, "first line").unwrap();
    assert_eq!(appended, "first line and more");
    // Or where {} is written.
    let replaced = edit(r#"sh -c 'printf "new\ntext\n" > {}'"#, "old\n").unwrap();
    assert_eq!(replaced, "new\ntext\n");
    // An editor that changes nothing changes nothing.
    assert_eq!(edit("true", "kept\n\nas is").unwrap(), "kept\n\nas is");
    assert_eq!(edit("true", "").unwrap(), "");
}

#[cfg(unix)]
#[test]
fn a_failed_editor_command_says_so_and_leaves_no_file() {
    use tracks_app::external::edit;
    let no_command = edit("  ", "text").unwrap_err().to_string();
    assert!(no_command.contains("No editor command"), "{no_command}");
    let missing = format!("{:#}", edit("tracks-no-such-editor", "text").unwrap_err());
    assert!(missing.contains("tracks-no-such-editor"), "{missing}");
    assert!(edit("false", "text").is_err());
    // The script records the file it was given, then fails.
    let record = std::env::temp_dir().join(format!("tracks-test-{}.path", std::process::id()));
    let command = format!(r#"sh -c 'printf %s "$0" > {}; exit 3'"#, record.display());
    assert!(edit(&command, "text").is_err());
    let used = std::fs::read_to_string(&record).unwrap();
    std::fs::remove_file(&record).unwrap();
    assert!(used.ends_with(".md"), "{used}");
    assert!(
        !std::path::Path::new(&used).exists(),
        "{used} was left behind"
    );
}
