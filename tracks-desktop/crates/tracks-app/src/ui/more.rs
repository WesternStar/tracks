//! The screens beyond daily use: done, calendar, review, recurring todos,
//! notes, search, statistics, preferences and data.

use dioxus::prelude::*;
use jiff::Timestamp;
use tracks_store::{DueStyle, Preferences, Theme};

use super::charts::ChartView;
use super::screens::LoadError;
use super::todo::{ConfirmButton, TodoList};
use crate::data::{self, Export};
use crate::i18n::{self, t};
use crate::recurring_form::{self, ORDINALS, RecurringForm};
use crate::state::{Ctx, Route};
use crate::sync::Phase;
use crate::view;

macro_rules! load {
    ($loaded:expr) => {
        match $loaded {
            Ok(data) => data,
            Err(error) => {
                return rsx! {
                    LoadError { message: error.to_string() }
                };
            }
        }
    };
}

#[component]
pub fn Done() -> Element {
    let ctx = use_context::<Ctx>();
    let mut page = use_signal(|| 1u32);
    let data = load!(view::done(&ctx.store.read(), page(), Timestamp::now()));
    let nothing_recent =
        data.today.is_empty() && data.rest_of_week.is_empty() && data.rest_of_month.is_empty();
    rsx! {
        h2 { "Done" }
        if nothing_recent {
            p { class: "empty", "Nothing completed this month." }
        }
        TodoList { title: "Today", rows: data.today }
        TodoList { title: "Earlier this week", rows: data.rest_of_week }
        TodoList { title: "Earlier this month", rows: data.rest_of_month }
        TodoList { title: "Everything completed", rows: data.all, empty: "Nothing has been completed yet." }
        if data.pages > 1 {
            p { class: "pager",
                button { disabled: data.page <= 1, onclick: move |_| page.set(data.page - 1), "Newer" }
                span { "Page {data.page} of {data.pages} ({data.total} todos)" }
                button { disabled: data.page >= data.pages, onclick: move |_| page.set(data.page + 1), "Older" }
            }
        }
    }
}

#[component]
pub fn Calendar() -> Element {
    let ctx = use_context::<Ctx>();
    let sections = load!(view::calendar(&ctx.store.read(), Timestamp::now()));
    let nothing = sections.iter().all(|(_, rows)| rows.is_empty());
    rsx! {
        h2 { "Calendar" }
        if nothing {
            p { class: "empty", "No open todo has a due date." }
        }
        for (title , rows) in sections {
            TodoList { key: "{title}", title, rows }
        }
    }
}

#[component]
pub fn Review() -> Element {
    let ctx = use_context::<Ctx>();
    let data = load!(view::review(&ctx.store.read(), Timestamp::now()));
    rsx! {
        h2 { "Review" }
        p { class: "footnote",
            "A project is due for review {data.review_period} days after it was last reviewed."
        }
        for (title , hint , lines) in data.sections {
            section { class: "entity-list", key: "{title}",
                h3 {
                    "{title} "
                    span { class: "count", "{lines.len()}" }
                    span { class: "hint", "{hint}" }
                }
                if lines.is_empty() {
                    p { class: "empty", "None." }
                }
                ul {
                    for line in lines {
                        li { class: "entity", key: "{line.project.id}", "data-id": "{line.project.id}",
                            button {
                                class: "link name",
                                onclick: move |_| ctx.go(Route::Project(line.project.id)),
                                "{line.project.name}"
                            }
                            span { class: "counts",
                                "{line.active} next, {line.waiting} waiting. {line.reviewed}."
                            }
                            div { class: "controls",
                                button {
                                    onclick: move |_| {
                                        let id = line.project.id;
                                        ctx.act(|store, now| Ok(store.mark_project_reviewed(id, now)?));
                                    },
                                    "Mark reviewed"
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

// ---- recurring todos ----------------------------------------------------------

fn numbered(names: &[&'static str], first: usize) -> Vec<(String, &'static str)> {
    names
        .iter()
        .enumerate()
        .map(|(i, name)| ((i + first).to_string(), *name))
        .collect()
}

#[component]
fn Choice(
    name: String,
    value: String,
    options: Vec<(String, &'static str)>,
    onpick: EventHandler<String>,
) -> Element {
    rsx! {
        select { name: "{name}", onchange: move |e| onpick.call(e.value()),
            for (key , label) in options {
                option { key: "{key}", value: "{key}", selected: key == value, "{label}" }
            }
        }
    }
}

#[component]
fn RecurringFields(form: Signal<RecurringForm>) -> Element {
    let mut form = form;
    let f = form.read().clone();
    let period = f.period.clone();
    let unit = match period.as_str() {
        "daily" => "days",
        "weekly" => "weeks",
        _ => "months",
    };
    let in_month = period == "monthly" || period == "yearly";
    rsx! {
        div { class: "form-row",
            input {
                class: "grow",
                name: "description",
                placeholder: "What recurs?",
                value: "{f.description}",
                oninput: move |e| form.write().description = e.value(),
            }
            input {
                name: "context",
                list: "context-names",
                placeholder: "Context",
                value: "{f.context}",
                oninput: move |e| form.write().context = e.value(),
            }
            input {
                name: "project",
                list: "project-names",
                placeholder: "Project (optional)",
                value: "{f.project}",
                oninput: move |e| form.write().project = e.value(),
            }
        }
        div { class: "form-row",
            textarea {
                class: "grow",
                name: "notes",
                rows: "2",
                placeholder: "Notes",
                value: "{f.notes}",
                oninput: move |e| form.write().notes = e.value(),
            }
            input {
                name: "tags",
                placeholder: "Tags, separated by commas",
                value: "{f.tags}",
                oninput: move |e| form.write().tags = e.value(),
            }
        }
        div { class: "form-row",
            span { "Repeats" }
            Choice {
                name: "period",
                value: period.clone(),
                options: vec![
                    ("daily".to_owned(), "daily"),
                    ("weekly".to_owned(), "weekly"),
                    ("monthly".to_owned(), "monthly"),
                    ("yearly".to_owned(), "yearly"),
                ],
                onpick: move |value| form.write().period = value,
            }
            if period == "daily" {
                label {
                    input {
                        r#type: "checkbox",
                        name: "work_days_only",
                        checked: f.work_days_only,
                        onchange: move |e| form.write().work_days_only = e.checked(),
                    }
                    " on work days only"
                }
            }
            if period != "yearly" && !(period == "daily" && f.work_days_only) {
                label {
                    "every "
                    input {
                        class: "short",
                        name: "every",
                        inputmode: "numeric",
                        value: "{f.every}",
                        oninput: move |e| form.write().every = e.value(),
                    }
                    " {unit}"
                }
            }
        }
        if period == "weekly" {
            div { class: "form-row weekdays",
                span { "On" }
                for (index , name) in i18n::weekday_names().into_iter().enumerate() {
                    label { key: "{name}",
                        input {
                            r#type: "checkbox",
                            name: "weekday-{index}",
                            checked: f.weekdays[index],
                            onchange: move |e| form.write().weekdays[index] = e.checked(),
                        }
                        " {&name[..3]}"
                    }
                }
            }
        }
        if in_month {
            div { class: "form-row",
                span { "On" }
                Choice {
                    name: "by_weekday",
                    value: f.by_weekday.to_string(),
                    options: vec![
                        ("false".to_owned(), "a day of the month"),
                        ("true".to_owned(), "a weekday in the month"),
                    ],
                    onpick: move |value: String| form.write().by_weekday = value == "true",
                }
                if f.by_weekday {
                    "the"
                    Choice {
                        name: "ordinal",
                        value: f.ordinal.clone(),
                        options: numbered(&ORDINALS, 1),
                        onpick: move |value| form.write().ordinal = value,
                    }
                    Choice {
                        name: "weekday",
                        value: f.weekday.clone(),
                        options: numbered(&i18n::weekday_names(), 0),
                        onpick: move |value| form.write().weekday = value,
                    }
                } else {
                    label {
                        "day "
                        input {
                            class: "short",
                            name: "day",
                            inputmode: "numeric",
                            value: "{f.day}",
                            oninput: move |e| form.write().day = e.value(),
                        }
                    }
                }
                if period == "yearly" {
                    "of"
                    Choice {
                        name: "month",
                        value: f.month.clone(),
                        options: numbered(&i18n::month_names(), 1),
                        onpick: move |value| form.write().month = value,
                    }
                }
            }
        }
        div { class: "form-row",
            label {
                "Starting "
                input {
                    r#type: "date",
                    name: "start_from",
                    value: "{f.start_from}",
                    oninput: move |e| form.write().start_from = e.value(),
                }
            }
            span { "Ends" }
            Choice {
                name: "ends",
                value: f.ends.clone(),
                options: vec![
                    ("never".to_owned(), "never"),
                    ("times".to_owned(), "after a number of times"),
                    ("date".to_owned(), "on a date"),
                ],
                onpick: move |value| form.write().ends = value,
            }
            if f.ends == "times" {
                label {
                    input {
                        class: "short",
                        name: "ends_times",
                        inputmode: "numeric",
                        value: "{f.ends_times}",
                        oninput: move |e| form.write().ends_times = e.value(),
                    }
                    " times"
                }
            }
            if f.ends == "date" {
                input {
                    r#type: "date",
                    name: "ends_date",
                    value: "{f.ends_date}",
                    oninput: move |e| form.write().ends_date = e.value(),
                }
            }
        }
        div { class: "form-row",
            span { "The date it lands on is the todo's" }
            Choice {
                name: "target",
                value: f.target.clone(),
                options: vec![
                    ("due".to_owned(), "due date"),
                    ("show_from".to_owned(), "show-from date"),
                ],
                onpick: move |value| form.write().target = value,
            }
            if f.target == "due" {
                label {
                    "shown "
                    input {
                        class: "short",
                        name: "show_days_before",
                        inputmode: "numeric",
                        placeholder: "always",
                        value: "{f.show_days_before}",
                        oninput: move |e| form.write().show_days_before = e.value(),
                    }
                    " days before it is due"
                }
            }
        }
    }
}

#[component]
pub fn Recurring() -> Element {
    let ctx = use_context::<Ctx>();
    let mut form = use_signal(RecurringForm::default);
    // `None`: no form open. `Some(None)`: adding. `Some(Some(id))`: editing.
    let mut open = use_signal(|| None::<Option<i64>>);
    let rows = load!(view::recurring(&ctx.store.read(), Timestamp::now()));
    let submit = move |event: FormEvent| {
        event.prevent_default();
        let data = form.read().clone();
        let saved = match open() {
            Some(Some(id)) => ctx
                .act(|store, now| recurring_form::save_recurring(store, id, &data, now))
                .map(|series| format!("Saved \u{201c}{}\u{201d}", series.description)),
            _ => ctx
                .act(|store, now| recurring_form::add_recurring(store, &data, now))
                .map(|(series, _)| {
                    format!(
                        "Added \u{201c}{}\u{201d} and its first todo",
                        series.description
                    )
                }),
        };
        if let Some(message) = saved {
            open.set(None);
            ctx.notice(message);
        }
    };
    let (active, stopped): (Vec<_>, Vec<_>) = rows.into_iter().partition(|row| row.active);
    rsx! {
        h2 { "Recurring todos" }
        if let Some(target) = open() {
            form { class: "card recurring-form", onsubmit: submit,
                RecurringFields { form }
                div { class: "form-actions",
                    button { r#type: "submit", class: "primary",
                        if target.is_some() { "Save" } else { "Add recurring todo" }
                    }
                    button { r#type: "button", onclick: move |_| open.set(None), "Cancel" }
                    if target.is_some() {
                        span { class: "footnote", "Changes apply from the next todo generated." }
                    }
                }
            }
        } else {
            p {
                button {
                    class: "primary",
                    onclick: move |_| {
                        form.set(RecurringForm::default());
                        open.set(Some(None));
                    },
                    "New recurring todo"
                }
            }
        }
        for (title , rows) in [("Active", active), ("Finished", stopped)] {
            section { class: "entity-list", key: "{title}",
                h3 {
                    "{title} "
                    span { class: "count", "{rows.len()}" }
                }
                if rows.is_empty() {
                    p { class: "empty", "None." }
                }
                ul {
                    for row in rows {
                        li { class: "entity series", key: "{row.id}", "data-id": "{row.id}",
                            div { class: "name",
                                span { class: "description", "{row.description}" }
                                for tag in row.tags.iter() {
                                    span { class: "tag", key: "{tag}", "{tag}" }
                                }
                                div { class: "counts",
                                    "{row.pattern}. @{row.context_name}"
                                    if let Some(project) = &row.project_name {
                                        ", {project}"
                                    }
                                    ". Generated {row.generated}."
                                }
                            }
                            div { class: "controls",
                                button {
                                    onclick: move |_| {
                                        let store = ctx.store.read();
                                        if let Ok(series) = store.recurring_todo(row.id) {
                                            form.set(RecurringForm::from_series(&store, &series));
                                            open.set(Some(Some(row.id)));
                                        }
                                    },
                                    "Edit"
                                }
                                button {
                                    onclick: move |_| {
                                        ctx.act(|store, now| Ok(store.toggle_recurring_completion(row.id, now)?));
                                    },
                                    if row.active { "Stop" } else { "Restart" }
                                }
                                ConfirmButton {
                                    label: "Delete",
                                    prompt: "Delete the series? Its todos stay.",
                                    onconfirm: move |_| {
                                        ctx.act(|store, _| Ok(store.delete_recurring_todo(row.id)?));
                                    },
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

// ---- notes --------------------------------------------------------------------

/// A list of notes with an add form. With `project_id`, that project's notes;
/// without, every note and a project chooser on the form.
#[component]
pub fn NotesBlock(project_id: Option<i64>) -> Element {
    let ctx = use_context::<Ctx>();
    let mut draft = use_signal(String::new);
    let mut chosen = use_signal(String::new);
    let mut editing = use_signal(|| None::<(i64, String)>);
    let notes = load!(view::notes(&ctx.store.read(), project_id, Timestamp::now()));
    let projects = if project_id.is_none() {
        ctx.store.read().projects().unwrap_or_default()
    } else {
        Vec::new()
    };
    let add = move |event: FormEvent| {
        event.prevent_default();
        let body = draft();
        let target = project_id.or_else(|| chosen().parse().ok());
        let added = ctx.act(|store, now| {
            let project = target.ok_or_else(|| anyhow::anyhow!("choose a project for the note"))?;
            Ok(store.add_note(project, &body, now)?)
        });
        if added.is_some() {
            draft.set(String::new());
        }
    };
    rsx! {
        section { class: "notes-block",
            if project_id.is_some() {
                h3 {
                    "Notes "
                    span { class: "count", "{notes.len()}" }
                }
            }
            ul {
                for note in notes {
                    li { class: "note card", key: "{note.id}", "data-id": "{note.id}",
                        if let Some((_ , text)) = editing().filter(|(id, _)| *id == note.id) {
                            form {
                                onsubmit: move |event: FormEvent| {
                                    event.prevent_default();
                                    let Some((id, body)) = editing() else {
                                        return;
                                    };
                                    if ctx.act(|store, now| Ok(store.update_note(id, &body, now)?)).is_some() {
                                        editing.set(None);
                                    }
                                },
                                textarea {
                                    name: "body",
                                    rows: "6",
                                    value: "{text}",
                                    oninput: move |e| editing.set(Some((note.id, e.value()))),
                                }
                                div { class: "form-actions",
                                    button { r#type: "submit", class: "primary", "Save" }
                                    button { r#type: "button", onclick: move |_| editing.set(None), "Cancel" }
                                }
                            }
                        } else {
                            div { class: "note-head",
                                if project_id.is_none() {
                                    button {
                                        class: "link",
                                        onclick: move |_| ctx.go(Route::Project(note.project_id)),
                                        "{note.project_name}"
                                    }
                                }
                                span { class: "footnote", "Updated {note.updated}" }
                                div { class: "controls",
                                    button {
                                        onclick: {
                                            let body = note.body.clone();
                                            move |_| editing.set(Some((note.id, body.clone())))
                                        },
                                        "Edit"
                                    }
                                    ConfirmButton {
                                        label: "Delete",
                                        prompt: "Delete this note?",
                                        onconfirm: move |_| {
                                            ctx.act(|store, _| Ok(store.delete_note(note.id)?));
                                        },
                                    }
                                }
                            }
                            div { class: "markdown", dangerous_inner_html: "{note.html}" }
                        }
                    }
                }
            }
            form { class: "card add-note", onsubmit: add,
                if project_id.is_none() {
                    div { class: "form-row",
                        select { name: "project", onchange: move |e| chosen.set(e.value()),
                            option { value: "", selected: chosen().is_empty(), "Choose a project…" }
                            for project in projects {
                                option {
                                    key: "{project.id}",
                                    value: "{project.id}",
                                    selected: chosen() == project.id.to_string(),
                                    "{project.name}"
                                }
                            }
                        }
                    }
                }
                textarea {
                    name: "body",
                    rows: "3",
                    placeholder: "A note, in Markdown",
                    value: "{draft}",
                    oninput: move |e| draft.set(e.value()),
                }
                div { class: "form-actions",
                    button { r#type: "submit", class: "primary", "Add note" }
                }
            }
        }
    }
}

#[component]
pub fn Notes() -> Element {
    rsx! {
        h2 { "Notes" }
        NotesBlock {}
    }
}

// ---- search -------------------------------------------------------------------

#[component]
pub fn Search(terms: String) -> Element {
    let ctx = use_context::<Ctx>();
    if terms.trim().is_empty() {
        return rsx! {
            h2 { "Search" }
            p { class: "empty", "Type something in the search box above." }
        };
    }
    let found = load!(view::search(&ctx.store.read(), &terms, Timestamp::now()));
    rsx! {
        h2 { "Search: \u{201c}{terms}\u{201d}" }
        p { class: "footnote", "{found.total} found." }
        TodoList { title: "Open todos", rows: found.open }
        TodoList { title: "Completed todos", rows: found.completed }
        if !found.projects.is_empty() {
            section { class: "entity-list",
                h3 { "Projects" }
                ul {
                    for project in found.projects {
                        li { class: "entity", key: "{project.id}",
                            button { class: "link name", onclick: move |_| ctx.go(Route::Project(project.id)),
                                "{project.name}"
                            }
                        }
                    }
                }
            }
        }
        if !found.contexts.is_empty() {
            section { class: "entity-list",
                h3 { "Contexts" }
                ul {
                    for context in found.contexts {
                        li { class: "entity", key: "{context.id}",
                            button { class: "link name", onclick: move |_| ctx.go(Route::Context(context.id)),
                                "@{context.name}"
                            }
                        }
                    }
                }
            }
        }
        if !found.tags.is_empty() {
            section {
                h3 { "Tags" }
                div { class: "tag-cloud",
                    for tag in found.tags {
                        button { class: "tag", key: "{tag}", onclick: move |_| ctx.go(Route::Tag(tag.clone())),
                            "{tag}"
                        }
                    }
                }
            }
        }
        if !found.notes.is_empty() {
            section {
                h3 { "Notes" }
                ul {
                    for note in found.notes {
                        li { class: "note card", key: "{note.id}",
                            div { class: "note-head",
                                button { class: "link", onclick: move |_| ctx.go(Route::Project(note.project_id)),
                                    "{note.project_name}"
                                }
                            }
                            div { class: "markdown", dangerous_inner_html: "{note.html}" }
                        }
                    }
                }
            }
        }
    }
}

// ---- statistics ---------------------------------------------------------------

#[component]
pub fn Stats() -> Element {
    let ctx = use_context::<Ctx>();
    // The running-time bar whose todos are listed: (next actions only, week, last bar).
    let mut picked = use_signal(|| None::<(bool, usize, bool)>);
    let now = Timestamp::now();
    let stats = load!(view::stats(&ctx.store.read(), now));
    let drill = match picked() {
        Some((visible, week, last)) => Some((
            visible,
            week,
            load!(view::running_todos(
                &ctx.store.read(),
                visible,
                week as i64,
                last,
                now
            )),
        )),
        None => None,
    };
    rsx! {
        h2 { "Statistics" }
        dl { class: "facts card",
            for (label , value) in stats.facts {
                div { key: "{label}",
                    dt { "{label}" }
                    dd { "{value}" }
                }
            }
        }
        for chart in stats.charts {
            {
                let id = chart.id;
                let bars = chart.labels.len();
                let visible = id == "running-visible";
                let selectable = id == "running-all" || visible;
                let chosen = picked().filter(|(v, _, _)| *v == visible && selectable).map(|(_, week, _)| week);
                rsx! {
                    ChartView {
                        key: "{id}",
                        chart,
                        picked: chosen,
                        onpick: selectable
                            .then(|| EventHandler::new(move |index: usize| {
                                picked.set(Some((visible, index, index + 1 == bars)));
                            })),
                    }
                    if let Some((_ , week , rows)) = drill.clone().filter(|(v, _, _)| *v == visible && selectable) {
                        div { class: "drill",
                            TodoList { title: "Open for {week} weeks", rows, empty: "No todos in this bar." }
                            button { class: "link", onclick: move |_| picked.set(None), "Hide this list" }
                        }
                    }
                }
            }
        }
        div { class: "rankings",
            for ranking in stats.rankings {
                {
                    let most = ranking.items.iter().map(|(_, n)| *n).max().unwrap_or(1).max(1);
                    rsx! {
                        section { class: "ranking card", key: "{ranking.title}",
                            h3 { "{ranking.title}" }
                            if ranking.items.is_empty() {
                                p { class: "empty", "Nothing yet." }
                            }
                            ol {
                                for (name , amount) in ranking.items {
                                    li { key: "{name}",
                                        span { class: "rank-name", "{name}" }
                                        span { class: "rank-bar",
                                            span { style: "width: {amount * 100 / most}%" }
                                        }
                                        span { class: "rank-value", "{amount} {ranking.unit}" }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        for (title , tags) in stats.tag_clouds {
            section { class: "card", key: "{title}",
                h3 { "{title}" }
                if tags.is_empty() {
                    p { class: "empty", "No tags." }
                }
                div { class: "cloud",
                    for (name , count , size) in tags {
                        button {
                            key: "{name}",
                            class: "link cloud-{size}",
                            title: "{count} todos",
                            onclick: move |_| ctx.go(Route::Tag(name.clone())),
                            "{name}"
                        }
                    }
                }
            }
        }
    }
}

// ---- preferences --------------------------------------------------------------

const KEY_HELP: [(&str, &str); 14] = [
    ("j  ↓", "Next todo"),
    ("k  ↑", "Previous todo"),
    ("gg  G", "First or last todo"),
    ("Ctrl+d  Ctrl+u", "Ten down or up"),
    ("x  Space", "Done or not done"),
    ("s", "Star"),
    ("e  Enter", "Edit"),
    ("d", "Delete, after asking"),
    ("1  7", "Defer by a day or a week"),
    ("n", "New todo"),
    ("/", "Search"),
    (
        "g then h s p c t r d n",
        "Go to Home, Starred, Projects, Contexts, Tickler, Recurring, Done, Notes",
    ),
    ("Ctrl+e", "In a notes field: open it in your editor"),
    ("Esc", "Leave a field or clear the selection"),
];

/// Save one changed preference. Nothing is saved if the result is not valid.
fn save_pref(ctx: Ctx, change: impl FnOnce(&mut Preferences) -> anyhow::Result<()>) {
    let saved = ctx.act(|store, _| {
        let mut prefs = store.preferences()?;
        change(&mut prefs)?;
        store.update_preferences(&prefs)?;
        Ok(())
    });
    if saved.is_some() {
        ctx.notice("Saved.");
    }
}

fn whole(text: &str) -> anyhow::Result<u32> {
    text.trim()
        .parse()
        .map_err(|_| anyhow::anyhow!("{text:?} is not a whole number"))
}

#[component]
pub fn PreferencesScreen() -> Element {
    let ctx = use_context::<Ctx>();
    let prefs = load!(ctx.store.read().preferences());
    let today = load!(ctx.store.read().clock()).date(Timestamp::now());
    let sample = i18n::format_date(&prefs.date_format, today).unwrap_or_default();
    let title_sample = i18n::format_date(&prefs.title_date_format, today).unwrap_or_default();
    let locale = prefs.locale.clone().unwrap_or_else(|| "en".to_owned());
    let weekdays = i18n::weekday_names();
    let zones: Vec<String> = tracks_core::clock::time_zones()
        .available()
        .map(|name| name.to_string())
        .collect();
    let week_start = prefs.week_starts.to_sunday_zero_offset().to_string();
    rsx! {
        h2 { {t("prefs.title")} }
        p { class: "footnote", "Changes are saved as you make them." }
        datalist { id: "time-zones",
            for zone in zones {
                option { key: "{zone}", value: "{zone}" }
            }
        }
        div { class: "card prefs",
            label {
                span { {t("prefs.time_zone")} }
                input {
                    name: "time_zone",
                    list: "time-zones",
                    value: "{prefs.time_zone}",
                    onchange: move |e| save_pref(ctx, |p| {
                        p.time_zone = e.value().trim().to_owned();
                        Ok(())
                    }),
                }
            }
            label {
                span { {t("prefs.week_starts")} }
                select {
                    name: "week_starts",
                    onchange: move |e| save_pref(ctx, |p| {
                        let index: i8 = e.value().parse()?;
                        p.week_starts = jiff::civil::Weekday::from_sunday_zero_offset(index)?;
                        Ok(())
                    }),
                    for (index , name) in weekdays.into_iter().enumerate() {
                        option { key: "{index}", value: "{index}", selected: week_start == index.to_string(), "{name}" }
                    }
                }
            }
            label {
                span { {t("prefs.date_format")} }
                input {
                    name: "date_format",
                    value: "{prefs.date_format}",
                    onchange: move |e| save_pref(ctx, |p| {
                        p.date_format = e.value().trim().to_owned();
                        Ok(())
                    }),
                }
                span { class: "footnote", "Today is {sample}. Uses strftime codes such as %d, %m, %Y, %b." }
            }
            label {
                span { "Date format for the heading" }
                input {
                    name: "title_date_format",
                    value: "{prefs.title_date_format}",
                    onchange: move |e| save_pref(ctx, |p| {
                        p.title_date_format = e.value().trim().to_owned();
                        Ok(())
                    }),
                }
                span { class: "footnote", "Today is {title_sample}." }
            }
            label {
                span { "Due dates in the coming week" }
                select {
                    name: "due_style",
                    onchange: move |e| save_pref(ctx, |p| {
                        p.due_style = if e.value() == "weekday" {
                            DueStyle::OnWeekday
                        } else {
                            DueStyle::InDays
                        };
                        Ok(())
                    }),
                    option { value: "days", selected: prefs.due_style == DueStyle::InDays, "Due in 3 days" }
                    option { value: "weekday", selected: prefs.due_style == DueStyle::OnWeekday, "Due on Thursday" }
                }
            }
            label {
                span { {t("prefs.locale")} }
                select {
                    name: "locale",
                    onchange: move |e| save_pref(ctx, |p| {
                        let code = e.value();
                        p.locale = (code != "en").then_some(code);
                        Ok(())
                    }),
                    for (code , name) in i18n::LOCALES {
                        option { key: "{code}", value: "{code}", selected: locale == code, "{name}" }
                    }
                }
                span { class: "footnote",
                    "Navigation, due labels, common form words and day and month names are translated. The rest stays in English."
                }
            }
            label {
                span { {t("prefs.theme")} }
                select {
                    name: "theme",
                    onchange: move |e| save_pref(ctx, |p| {
                        p.theme = Theme::parse(&e.value());
                        Ok(())
                    }),
                    for theme in Theme::ALL {
                        option {
                            key: "{theme.as_str()}",
                            value: "{theme.as_str()}",
                            selected: prefs.theme == theme,
                            match theme {
                                Theme::System => "Follow the desktop",
                                Theme::Light => "Light",
                                Theme::Dark => "Dark",
                            }
                        }
                    }
                }
            }
            label {
                span { "Recently completed todos shown per list" }
                input {
                    class: "short",
                    name: "show_number_completed",
                    inputmode: "numeric",
                    value: "{prefs.show_number_completed}",
                    onchange: move |e| save_pref(ctx, |p| {
                        p.show_number_completed = whole(&e.value())?;
                        Ok(())
                    }),
                }
            }
            label {
                span { "Days before an undated todo looks stale" }
                input {
                    class: "short",
                    name: "staleness_starts",
                    inputmode: "numeric",
                    value: "{prefs.staleness_starts}",
                    onchange: move |e| save_pref(ctx, |p| {
                        p.staleness_starts = i64::from(whole(&e.value())?);
                        Ok(())
                    }),
                }
            }
            label {
                span { "Days between project reviews" }
                input {
                    class: "short",
                    name: "review_period",
                    inputmode: "numeric",
                    value: "{prefs.review_period}",
                    onchange: move |e| save_pref(ctx, |p| {
                        p.review_period = whole(&e.value())?;
                        Ok(())
                    }),
                }
            }
            label { class: "check-line",
                input {
                    r#type: "checkbox",
                    name: "show_hidden_contexts_in_sidebar",
                    checked: prefs.show_hidden_contexts_in_sidebar,
                    onchange: move |e| save_pref(ctx, |p| {
                        p.show_hidden_contexts_in_sidebar = e.checked();
                        Ok(())
                    }),
                }
                span { {t("prefs.side_hidden_contexts")} }
            }
            label { class: "check-line",
                input {
                    r#type: "checkbox",
                    name: "show_hidden_projects_in_sidebar",
                    checked: prefs.show_hidden_projects_in_sidebar,
                    onchange: move |e| save_pref(ctx, |p| {
                        p.show_hidden_projects_in_sidebar = e.checked();
                        Ok(())
                    }),
                }
                span { {t("prefs.side_hidden_projects")} }
            }
            label { class: "check-line",
                input {
                    r#type: "checkbox",
                    name: "show_completed_projects_in_sidebar",
                    checked: prefs.show_completed_projects_in_sidebar,
                    onchange: move |e| save_pref(ctx, |p| {
                        p.show_completed_projects_in_sidebar = e.checked();
                        Ok(())
                    }),
                }
                span { {t("prefs.side_completed_projects")} }
            }
        }
        h3 { if super::ON_PHONE { "Backups" } else { "Desktop" } }
        div { class: "card prefs",
            label { class: "check-line",
                input {
                    r#type: "checkbox",
                    name: "backup_daily",
                    checked: prefs.backup_daily,
                    onchange: move |e| save_pref(ctx, |p| {
                        p.backup_daily = e.checked();
                        Ok(())
                    }),
                }
                span { "Back up once a day while Tracks is open" }
            }
            label {
                span { "Daily backups to keep" }
                input {
                    class: "short",
                    name: "backup_keep",
                    inputmode: "numeric",
                    value: "{prefs.backup_keep}",
                    onchange: move |e| save_pref(ctx, |p| {
                        p.backup_keep = whole(&e.value())?;
                        Ok(())
                    }),
                }
                span { class: "footnote", "They go in the backups folder beside your data. See the Data screen." }
            }
            if !super::ON_PHONE {
            label { class: "check-line",
                input {
                    r#type: "checkbox",
                    name: "notify_due",
                    checked: prefs.notify_due,
                    onchange: move |e| save_pref(ctx, |p| {
                        p.notify_due = e.checked();
                        Ok(())
                    }),
                }
                span { "Notify me of todos due today and todos back from the tickler" }
            }
            label {
                span { "Quick-add key" }
                input {
                    name: "quick_add_hotkey",
                    placeholder: "None. For example Ctrl+Alt+A",
                    value: "{prefs.quick_add_hotkey}",
                    onchange: move |e| save_pref(ctx, |p| {
                        let keys = e.value().trim().to_owned();
                        if !keys.is_empty() {
                            super::check_hotkey(&keys)?;
                        }
                        p.quick_add_hotkey = keys;
                        Ok(())
                    }),
                }
                span { class: "footnote",
                    "Works from any program: brings Tracks forward with the add form ready. Not available under Wayland."
                }
            }
            label { class: "check-line",
                input {
                    r#type: "checkbox",
                    name: "keep_in_tray",
                    checked: prefs.keep_in_tray,
                    onchange: move |e| save_pref(ctx, |p| {
                        p.keep_in_tray = e.checked();
                        Ok(())
                    }),
                }
                span { "Keep running in the tray when the window is closed" }
            }
            }
        }
        if !super::ON_PHONE {
        h3 { "Keyboard" }
        div { class: "card",
            label {
                "Editor command"
                input {
                    name: "external_editor",
                    value: "{prefs.external_editor}",
                    placeholder: "gvim -f",
                    onchange: move |e| save_pref(ctx, |p| {
                        p.external_editor = e.value().trim().to_owned();
                        Ok(())
                    }),
                }
            }
            span { class: "footnote",
                "Ctrl+e in a notes field opens its text with this command and takes the text back when the command ends. The command must wait until the file is closed: gvim -f, kitty -e nvim, code --wait. The file name goes at the end, or where {{}} is written."
            }
        }
        div { class: "card keys",
            for (keys , what) in KEY_HELP {
                span { key: "{keys}",
                    kbd { "{keys}" }
                }
                span { "{what}" }
            }
        }
        }
    }
}

// ---- data ---------------------------------------------------------------------

#[component]
pub fn DataScreen() -> Element {
    let ctx = use_context::<Ctx>();
    let mut folder = use_signal(|| data::default_folder().display().to_string());
    let mut restore_path = use_signal(String::new);
    let db_path = (ctx.db_path)();
    // Reading the store here refreshes the list after a backup or restore.
    let _ = ctx.store.read();
    let mut places: Vec<std::path::PathBuf> =
        db_path.iter().map(|p| data::backups_folder(p)).collect();
    places.push(folder().into());
    let backups = data::list_backups(&places, db_path.as_deref());

    let export = move |what: Export, label: &'static str| {
        let target = folder();
        if let Some(path) = ctx.act(|store, now| data::export(store, what, &target, now)) {
            ctx.notice(format!("{label} written to {}", path.display()));
        }
    };
    let restore = move |file: String| {
        let db_path = (ctx.db_path)();
        if let Some(done) =
            ctx.act(|store, now| data::restore(store, db_path.as_deref(), &file, now))
        {
            let kept = match done.previous {
                Some(path) => format!(" What was here before is saved in {}.", path.display()),
                None => String::new(),
            };
            ctx.notice(format!(
                "Restored {} todos, {} projects and {} contexts.{kept}",
                done.info.todos, done.info.projects, done.info.contexts
            ));
        }
    };
    rsx! {
        h2 { "Data" }
        if let Some(path) = &db_path {
            p { class: "footnote", "Your data is in {path.display()}" }
        }
        SyncCard {}
        // A phone app's folder is private: files written there cannot be
        // reached, so exports and backups to a chosen folder are desktop only.
        if !super::ON_PHONE {
        section { class: "card",
            h3 { "Export and back up" }
            label { class: "form-row",
                span { "Folder" }
                input {
                    class: "grow",
                    name: "folder",
                    value: "{folder}",
                    oninput: move |e| folder.set(e.value()),
                }
                button {
                    r#type: "button",
                    onclick: move |_| {
                        spawn(async move {
                            if let Some(picked) =
                                super::pick_folder("Folder for exports and backups", folder()).await
                            {
                                folder.set(picked);
                            }
                        });
                    },
                    "Choose…"
                }
            }
            div { class: "form-actions",
                button { onclick: move |_| export(Export::TodosCsv, "Todos"), "Export todos as CSV" }
                button { onclick: move |_| export(Export::NotesCsv, "Notes"), "Export notes as CSV" }
                button { onclick: move |_| export(Export::Ical, "Calendar"), "Export next actions as iCalendar" }
                button {
                    class: "primary",
                    onclick: move |_| {
                        let target = folder();
                        if let Some(path) = ctx.act(|store, now| data::backup(store, &target, now)) {
                            ctx.notice(format!("Backup written to {}", path.display()));
                        }
                    },
                    "Back up now"
                }
            }
            p { class: "footnote", "Files get a time-stamped name. Nothing is overwritten." }
        }
        }
        section { class: "card",
            h3 { "Restore" }
            p { class: "footnote",
                "Restoring replaces everything with the backup's contents. The current contents are saved first."
            }
            if backups.is_empty() {
                p { class: "empty", "No backups found in the folder above or beside the database." }
            }
            ul {
                for backup in backups {
                    li { class: "entity", key: "{backup.path.display()}",
                        span { class: "name", "{backup.path.display()}" }
                        span { class: "counts",
                            "{backup.info.todos} todos, {backup.info.projects} projects, {backup.info.contexts} contexts"
                        }
                        div { class: "controls",
                            ConfirmButton {
                                label: "Restore",
                                prompt: "Replace everything with this backup?",
                                onconfirm: {
                                    let file = backup.path.display().to_string();
                                    move |_| restore(file.clone())
                                },
                            }
                        }
                    }
                }
            }
            if !super::ON_PHONE {
            div { class: "form-row",
                input {
                    class: "grow",
                    name: "restore_path",
                    placeholder: "Or the full path of a backup file",
                    value: "{restore_path}",
                    oninput: move |e| restore_path.set(e.value()),
                }
                button {
                    r#type: "button",
                    onclick: move |_| {
                        spawn(async move {
                            if let Some(picked) = super::pick_backup(folder()).await {
                                restore_path.set(picked);
                            }
                        });
                    },
                    "Choose…"
                }
                ConfirmButton {
                    label: "Restore from this file",
                    prompt: "Replace everything with this file?",
                    onconfirm: move |_| restore(restore_path()),
                }
            }
            }
        }
    }
}

/// Sync with other devices: connect, see how it is going, sync now.
#[component]
fn SyncCard() -> Element {
    let ctx = use_context::<Ctx>();
    let handle = ctx.sync.read().clone();
    let (Some(handle), Some(status)) = (handle, (ctx.sync_status)()) else {
        return rsx! {};
    };
    let clock = ctx.store.peek().clock().ok();
    let when = |at: Timestamp| match &clock {
        Some(clock) => clock.local(at).strftime("%H:%M").to_string(),
        None => at.strftime("%H:%M UTC").to_string(),
    };
    let account = match (&status.folder, status.email.as_str()) {
        (Some(folder), _) => format!("Syncing through the folder {}.", folder.display()),
        (None, "") => "Connected to Google Drive.".to_owned(),
        (None, email) => format!("Connected to Google Drive as {email}."),
    };
    let state = match &status.phase {
        Phase::Syncing => Some("Syncing…".to_owned()),
        Phase::Failed(error) => Some(format!(
            "The last sync failed: {error}. Tracks will try again."
        )),
        _ => status
            .last_sync
            .map(|at| format!("Last synced at {}.", when(at))),
    };
    let (sync_now, sign_in, cancel, sign_out, dismiss) = (
        handle.clone(),
        handle.clone(),
        handle.clone(),
        handle.clone(),
        handle,
    );
    rsx! {
        section { class: "card sync",
            h3 { "Sync" }
            if let Some(message) = status.message.clone() {
                p { class: "flash error",
                    "{message} "
                    button { r#type: "button", onclick: move |_| dismiss.dismiss_message(), "OK" }
                }
            }
            match status.phase.clone() {
                Phase::Unavailable(reason) => rsx! {
                    p { class: "footnote", "{reason}" }
                },
                Phase::SignedOut => rsx! {
                    p {
                        "Keep the same todos on this computer and your phone. Tracks keeps a copy in "
                        "a hidden folder in your Google Drive that only Tracks can see, and can see "
                        "nothing else in your Drive."
                    }
                    div { class: "form-actions",
                        button {
                            class: "primary",
                            onclick: move |_| sign_in.sign_in(),
                            "Connect Google Drive"
                        }
                    }
                },
                // A phone signs in with its own screens; a desktop in the browser.
                Phase::SigningIn { url } if url.is_empty() => rsx! {
                    p { "Choose your Google account and allow Tracks to use its folder in your Drive." }
                    div { class: "form-actions",
                        button { r#type: "button", onclick: move |_| cancel.cancel_sign_in(), "Cancel" }
                    }
                },
                Phase::SigningIn { url } => rsx! {
                    p { "Finish signing in to Google in your browser." }
                    div { class: "form-actions",
                        button {
                            r#type: "button",
                            onclick: move |_| {
                                let _ = webbrowser::open(&url);
                            },
                            "Open the sign-in page again"
                        }
                        button { r#type: "button", onclick: move |_| cancel.cancel_sign_in(), "Cancel" }
                    }
                },
                Phase::Idle | Phase::Syncing | Phase::Failed(_) => rsx! {
                    p { "{account}" }
                    if let Some(state) = state {
                        p { class: "footnote", "{state}" }
                    }
                    div { class: "form-actions",
                        button {
                            disabled: status.phase == Phase::Syncing,
                            onclick: move |_| sync_now.sync_now(),
                            "Sync now"
                        }
                        if status.folder.is_none() {
                            ConfirmButton {
                                label: "Disconnect",
                                prompt: "Stop syncing this device? Your todos stay here and in Drive.",
                                onconfirm: move |_| sign_out.sign_out(),
                            }
                        }
                    }
                },
            }
        }
    }
}
