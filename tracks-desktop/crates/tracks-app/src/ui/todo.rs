//! A todo row, its edit form, and the add form.

use dioxus::prelude::*;
use tracks_core::TodoState;

use crate::forms::{self, TodoForm};
use crate::i18n::t;
use crate::state::{Ctx, Route};
use crate::view::{self, TodoRow};

/// A button that asks "sure?" in place before acting.
#[component]
pub fn ConfirmButton(
    label: String,
    prompt: String,
    onconfirm: EventHandler<()>,
    #[props(default)] class: String,
) -> Element {
    let mut asking = use_signal(|| false);
    if asking() {
        rsx! {
            span { class: "confirm",
                "{prompt} "
                button {
                    r#type: "button",
                    class: "danger",
                    onclick: move |_| {
                        asking.set(false);
                        onconfirm.call(());
                    },
                    "Yes"
                }
                button { r#type: "button", onclick: move |_| asking.set(false), "No" }
            }
        }
    } else {
        rsx! {
            button { r#type: "button", class: "{class}", onclick: move |_| asking.set(true), "{label}" }
        }
    }
}

/// The inputs shared by the add and edit forms.
#[component]
fn TodoFields(form: Signal<TodoForm>, expanded: bool) -> Element {
    let mut form = form;
    let f = form.read().clone();
    rsx! {
        div { class: "form-row",
            input {
                class: "grow",
                name: "description",
                placeholder: "What needs doing?",
                value: "{f.description}",
                oninput: move |e| form.write().description = e.value(),
            }
            input {
                name: "context",
                list: "context-names",
                placeholder: t("form.context"),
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
        if expanded {
            div { class: "form-row",
                textarea {
                    class: "grow",
                    name: "notes",
                    rows: "3",
                    placeholder: t("form.notes"),
                    value: "{f.notes}",
                    oninput: move |e| form.write().notes = e.value(),
                }
            }
            div { class: "form-row",
                input {
                    class: "grow",
                    name: "tags",
                    placeholder: "Tags, separated by commas",
                    value: "{f.tags}",
                    oninput: move |e| form.write().tags = e.value(),
                }
                label {
                    {t("form.due")}
                    " "
                    input {
                        r#type: "date",
                        name: "due",
                        value: "{f.due}",
                        oninput: move |e| form.write().due = e.value(),
                    }
                }
                label {
                    {t("form.show_from")}
                    " "
                    input {
                        r#type: "date",
                        name: "show_from",
                        value: "{f.show_from}",
                        oninput: move |e| form.write().show_from = e.value(),
                    }
                }
            }
        }
    }
}

/// The add form. `context` and `project` prefill the fields on screens that
/// are about one context or project.
#[component]
pub fn AddTodo(
    context: Option<String>,
    project: Option<String>,
    /// Takes over fields handed in by a link or the quick-add key.
    #[props(default)]
    takes_draft: bool,
) -> Element {
    let ctx = use_context::<Ctx>();
    let mut form = use_signal(|| TodoForm::for_new(context, project));
    let mut expanded = use_signal(|| false);
    use_effect(move || {
        let mut waiting = ctx.draft;
        if !takes_draft {
            return;
        }
        let Some(draft) = waiting() else {
            return;
        };
        waiting.set(None);
        expanded.set(draft.has_details());
        form.set(draft);
        document::eval("document.querySelector('.add-todo input[name=description]')?.focus()");
    });
    let submit = move |event: FormEvent| {
        event.prevent_default();
        let data = form.read().clone();
        if let Some(todo) = ctx.act(|store, now| forms::add_todo(store, &data, now)) {
            form.set(data.cleared());
            let place = if todo.state == TodoState::Deferred {
                " to the tickler"
            } else {
                ""
            };
            ctx.notice(format!("Added \u{201c}{}\u{201d}{place}", todo.description));
        }
    };
    rsx! {
        form { class: "add-todo card", onsubmit: submit,
            TodoFields { form, expanded: expanded() }
            div { class: "form-actions",
                button { r#type: "submit", class: "primary", "Add todo" }
                button {
                    r#type: "button",
                    class: "link",
                    onclick: move |_| expanded.toggle(),
                    if expanded() { "Fewer fields" } else { "Notes, tags and dates" }
                }
            }
        }
    }
}

/// The edit form shown in place of a todo's row.
#[component]
fn TodoEditor(row: TodoRow) -> Element {
    let mut ctx = use_context::<Ctx>();
    let id = row.id;
    let form = use_signal(|| TodoForm::from_row(&row));
    let mut chosen = use_signal(String::new);
    let completed = row.is_completed();
    let candidates = if completed {
        Vec::new()
    } else {
        view::predecessor_candidates(&ctx.store.read(), id).unwrap_or_default()
    };
    let submit = move |event: FormEvent| {
        event.prevent_default();
        let data = form.read().clone();
        if ctx
            .act(|store, now| forms::save_todo(store, id, &data, now))
            .is_some()
        {
            ctx.editing.set(None);
        }
    };
    rsx! {
        li { class: "todo editing",
            form {
                class: "card",
                onsubmit: submit,
                onkeydown: move |event| {
                    if event.key() == Key::Escape {
                        ctx.editing.set(None);
                    }
                },
                TodoFields { form, expanded: true }
                if !completed {
                    div { class: "form-row depends",
                        span { "Waits on:" }
                        for (pid , label) in row.waiting_on.clone() {
                            span { class: "chip", key: "{pid}",
                                "{label} "
                                button {
                                    r#type: "button",
                                    class: "link",
                                    title: "Stop waiting on this",
                                    onclick: move |_| {
                                        ctx.act(|store, now| Ok(store.remove_predecessor(id, pid, now)?));
                                    },
                                    "✕"
                                }
                            }
                        }
                        select {
                            name: "predecessor",
                            value: "{chosen}",
                            onchange: move |e| chosen.set(e.value()),
                            option { value: "", "Choose a todo…" }
                            for (cid , label) in candidates {
                                option { key: "{cid}", value: "{cid}", "{label}" }
                            }
                        }
                        button {
                            r#type: "button",
                            onclick: move |_| {
                                if let Ok(pid) = chosen().parse::<i64>() {
                                    ctx.act(|store, now| Ok(store.add_predecessor(id, pid, now)?));
                                    chosen.set(String::new());
                                }
                            },
                            "Wait on it"
                        }
                    }
                }
                div { class: "form-actions",
                    button { r#type: "submit", class: "primary", "Save" }
                    button { r#type: "button", onclick: move |_| ctx.editing.set(None), {t("form.cancel")} }
                    if !completed {
                        ConfirmButton {
                            label: "Make it a project",
                            prompt: "Replace this todo with a project?",
                            onconfirm: move |_| {
                                if let Some(project) = ctx
                                    .act(|store, now| Ok(store.todo_to_project(id, now)?))
                                {
                                    ctx.go(Route::Project(project.id));
                                }
                            },
                        }
                    }
                }
            }
        }
    }
}

#[component]
pub fn TodoItem(row: TodoRow, show_context: bool, show_project: bool) -> Element {
    let mut ctx = use_context::<Ctx>();
    let mut notes_open = use_signal(|| false);
    if (ctx.editing)() == Some(row.id) {
        return rsx! {
            TodoEditor { row }
        };
    }

    let id = row.id;
    let completed = row.is_completed();
    let toggle = move |_| {
        if completed {
            ctx.act(|store, now| Ok(store.reopen_todo(id, now)?));
        } else if let Some(done) = ctx.act(|store, now| Ok(store.complete_todo(id, now)?)) {
            let mut news = Vec::new();
            if let Some(next) = done.next_recurring {
                news.push(format!(
                    "The next \u{201c}{}\u{201d} was created.",
                    next.description
                ));
            }
            if !done.unblocked.is_empty() {
                let names: Vec<_> = done
                    .unblocked
                    .iter()
                    .map(|t| t.description.as_str())
                    .collect();
                news.push(format!("No longer waiting: {}.", names.join(", ")));
            }
            if !news.is_empty() {
                ctx.notice(news.join(" "));
            }
        }
    };
    let can_defer = matches!(row.state, TodoState::Active | TodoState::Deferred);
    let state = row.state.as_str();
    let project = row
        .project_id
        .zip(row.project_name.clone())
        .filter(|_| show_project);

    rsx! {
        li { class: "todo {state} {row.stale}", "data-id": "{id}",
            button {
                class: "check",
                title: if completed { "Mark as not done" } else { "Mark as done" },
                "aria-pressed": "{completed}",
                onclick: toggle,
                if completed { "☑" } else { "☐" }
            }
            button {
                class: if row.starred { "star on" } else { "star" },
                title: if row.starred { "Remove star" } else { "Star" },
                onclick: move |_| {
                    ctx.act(|store, now| Ok(store.toggle_star(id, now)?));
                },
                if row.starred { "★" } else { "☆" }
            }
            div { class: "body",
                span { class: "description", "{row.description}" }
                if row.recurring {
                    span { class: "recurring", title: "Part of a recurring series", " ↻" }
                }
                for badge in row.badges.clone() {
                    span { class: "badge {badge.class}", "{badge.text}" }
                }
                for tag in row.tags.clone() {
                    button {
                        class: "tag",
                        key: "{tag}",
                        onclick: move |_| ctx.go(Route::Tag(tag.clone())),
                        "{tag}"
                    }
                }
                if show_context {
                    button {
                        class: "link place",
                        onclick: move |_| ctx.go(Route::Context(row.context_id)),
                        "@{row.context_name}"
                    }
                }
                if let Some((project_id, name)) = project {
                    button {
                        class: "link place",
                        onclick: move |_| ctx.go(Route::Project(project_id)),
                        "{name}"
                    }
                }
                if !row.waiting_on.is_empty() {
                    div { class: "waiting-on",
                        "Waiting on: "
                        for (pid , label) in row.waiting_on.clone() {
                            span { key: "{pid}", class: "chip", "{label}" }
                        }
                    }
                }
                if notes_open() {
                    if let Some(notes) = row.notes.clone() {
                        div { class: "notes markdown", dangerous_inner_html: crate::markdown::render(&notes) }
                    }
                }
            }
            div { class: "controls",
                if row.notes.is_some() {
                    button {
                        title: "Show or hide notes",
                        onclick: move |_| notes_open.toggle(),
                        {t("todo.notes")}
                    }
                }
                if can_defer {
                    button {
                        class: "defer1",
                        title: "Defer by one day",
                        onclick: move |_| {
                            ctx.act(|store, now| Ok(store.defer_todo(id, 1, now)?));
                        },
                        "+1d"
                    }
                    button {
                        class: "defer7",
                        title: "Defer by one week",
                        onclick: move |_| {
                            ctx.act(|store, now| Ok(store.defer_todo(id, 7, now)?));
                        },
                        "+7d"
                    }
                }
                button {
                    class: "edit",
                    title: t("todo.edit"),
                    onclick: move |_| ctx.editing.set(Some(id)),
                    {t("todo.edit")}
                }
                ConfirmButton {
                    class: "delete",
                    label: t("todo.delete"),
                    prompt: "{t(\"todo.delete\")}?",
                    onconfirm: move |_| {
                        ctx.act(|store, now| Ok(store.delete_todo(id, now)?));
                    },
                }
            }
        }
    }
}

/// A titled list of todos. Renders nothing when empty unless `empty` gives a
/// message to show instead.
#[component]
pub fn TodoList(
    title: String,
    rows: Vec<TodoRow>,
    #[props(default = true)] show_context: bool,
    #[props(default = true)] show_project: bool,
    empty: Option<String>,
) -> Element {
    if rows.is_empty() && empty.is_none() {
        return rsx! {};
    }
    let count = rows.len();
    rsx! {
        section { class: "todo-list",
            h3 {
                "{title} "
                span { class: "count", "{count}" }
            }
            if let Some(message) = empty.filter(|_| rows.is_empty()) {
                p { class: "empty", "{message}" }
            }
            ul {
                for row in rows {
                    TodoItem { key: "{row.id}", row, show_context, show_project }
                }
            }
        }
    }
}
