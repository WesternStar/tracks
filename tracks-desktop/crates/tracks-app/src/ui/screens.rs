//! One component per screen.

use dioxus::prelude::*;
use jiff::Timestamp;
use tracks_core::{ContextState, ProjectState};

use super::todo::{AddTodo, ConfirmButton, TodoList};
use crate::forms::{self, ProjectForm};
use crate::i18n::t;
use crate::state::{Ctx, Route};
use crate::view;

#[component]
pub fn LoadError(message: String) -> Element {
    rsx! {
        p { class: "flash error", "Could not load this screen: {message}" }
    }
}

#[component]
pub fn Home() -> Element {
    let ctx = use_context::<Ctx>();
    let data = match view::home(&ctx.store.read(), Timestamp::now()) {
        Ok(data) => data,
        Err(error) => {
            return rsx! {
                LoadError { message: error.to_string() }
            };
        }
    };
    let nothing = data.groups.is_empty();
    rsx! {
        h2 { {t("nav.home")} }
        AddTodo { takes_draft: true }
        if nothing {
            p { class: "empty", "No next actions. Add one above." }
        }
        for group in data.groups {
            section { class: "context-group", key: "{group.id}",
                button { class: "link heading", onclick: move |_| ctx.go(Route::Context(group.id)),
                    "@{group.name}"
                }
                TodoList { title: t("list.next_actions"), rows: group.rows, show_context: false }
            }
        }
        if data.waiting > 0 || data.hidden > 0 {
            p { class: "footnote",
                if data.waiting > 0 {
                    button { class: "link", onclick: move |_| ctx.go(Route::Tickler),
                        "{data.waiting} deferred or waiting"
                    }
                }
                if data.hidden > 0 {
                    span { " {data.hidden} hidden by their context or project" }
                }
            }
        }
        TodoList { title: t("list.completed"), rows: data.completed }
    }
}

#[component]
pub fn Starred() -> Element {
    let ctx = use_context::<Ctx>();
    match view::starred(&ctx.store.read(), Timestamp::now()) {
        Ok(rows) => rsx! {
            h2 { {t("nav.starred")} }
            TodoList { title: "Starred todos", rows, empty: "Nothing is starred." }
        },
        Err(error) => rsx! {
            LoadError { message: error.to_string() }
        },
    }
}

#[component]
pub fn Tickler() -> Element {
    let ctx = use_context::<Ctx>();
    match view::tickler(&ctx.store.read(), Timestamp::now()) {
        Ok(data) => rsx! {
            h2 { {t("nav.tickler")} }
            AddTodo {}
            TodoList {
                title: "Deferred",
                rows: data.deferred,
                empty: "Nothing is deferred. Give a todo a show-from date to park it here.",
            }
            TodoList { title: "Waiting on other todos", rows: data.pending }
        },
        Err(error) => rsx! {
            LoadError { message: error.to_string() }
        },
    }
}

#[component]
pub fn Tag(name: String) -> Element {
    let ctx = use_context::<Ctx>();
    match view::tag_screen(&ctx.store.read(), &name, Timestamp::now()) {
        Ok(data) => rsx! {
            h2 { "Tagged \u{201c}{name}\u{201d}" }
            TodoList { title: t("list.next_actions"), rows: data.active, empty: "No next actions carry this tag." }
            TodoList { title: t("list.deferred_pending"), rows: data.waiting }
            TodoList { title: t("list.completed"), rows: data.completed }
        },
        Err(error) => rsx! {
            LoadError { message: error.to_string() }
        },
    }
}

#[component]
pub fn ContextScreen(id: i64) -> Element {
    let ctx = use_context::<Ctx>();
    let mut renaming = use_signal(|| None::<String>);
    let data = match view::context_screen(&ctx.store.read(), id, Timestamp::now()) {
        Ok(data) => data,
        Err(error) => {
            return rsx! {
                LoadError { message: error.to_string() }
            };
        }
    };
    let context = data.context;
    let name = context.name.clone();
    let state = context.state;
    let set_state = move |target: ContextState| {
        ctx.act(|store, now| {
            match target {
                ContextState::Active => store.activate_context(id, now)?,
                ContextState::Hidden => store.hide_context(id, now)?,
                ContextState::Closed => store.close_context(id, now)?,
            };
            Ok(())
        });
    };
    rsx! {
        header { class: "screen-head",
            if let Some(draft) = renaming() {
                form {
                    class: "inline",
                    onsubmit: move |event: FormEvent| {
                        event.prevent_default();
                        let draft = renaming().unwrap_or_default();
                        if ctx.act(|store, now| Ok(store.rename_context(id, &draft, now)?)).is_some() {
                            renaming.set(None);
                        }
                    },
                    input {
                        name: "name",
                        value: "{draft}",
                        oninput: move |e| renaming.set(Some(e.value())),
                    }
                    button { r#type: "submit", class: "primary", "Save" }
                    button { r#type: "button", onclick: move |_| renaming.set(None), "Cancel" }
                }
            } else {
                h2 { "@{context.name}" }
                span { class: "badge state-{state.as_str()}", "{state.as_str()}" }
                div { class: "controls",
                    button { onclick: move |_| renaming.set(Some(name.clone())), "Rename" }
                    if state != ContextState::Active {
                        button { onclick: move |_| set_state(ContextState::Active), "Activate" }
                    }
                    if state == ContextState::Active {
                        button { onclick: move |_| set_state(ContextState::Hidden), "Hide" }
                    }
                    if state != ContextState::Closed {
                        button { onclick: move |_| set_state(ContextState::Closed), "Close" }
                    }
                    ConfirmButton {
                        label: "Delete",
                        prompt: "Delete this context and its {data.total} todos?",
                        onconfirm: move |_| {
                            if ctx.act(|store, now| Ok(store.delete_context(id, now)?)).is_some() {
                                ctx.go(Route::Contexts);
                            }
                        },
                    }
                }
            }
        }
        if state != ContextState::Closed {
            AddTodo { context: context.name.clone() }
        }
        TodoList {
            title: t("list.next_actions"),
            rows: data.sections.active,
            show_context: false,
            empty: "No next actions in this context.",
        }
        TodoList { title: t("list.deferred_pending"), rows: data.sections.waiting, show_context: false }
        TodoList { title: t("list.completed"), rows: data.sections.completed, show_context: false }
    }
}

/// The inputs of the add-project and edit-project forms.
#[component]
fn ProjectFields(form: Signal<ProjectForm>) -> Element {
    let mut form = form;
    let f = form.read().clone();
    rsx! {
        div { class: "form-row",
            input {
                class: "grow",
                name: "name",
                placeholder: "Project name",
                value: "{f.name}",
                oninput: move |e| form.write().name = e.value(),
            }
            input {
                name: "default_context",
                list: "context-names",
                placeholder: "Default context",
                value: "{f.default_context}",
                oninput: move |e| form.write().default_context = e.value(),
            }
            input {
                name: "default_tags",
                placeholder: "Default tags",
                value: "{f.default_tags}",
                oninput: move |e| form.write().default_tags = e.value(),
            }
        }
        div { class: "form-row",
            textarea {
                class: "grow",
                name: "description",
                rows: "2",
                placeholder: "Description",
                value: "{f.description}",
                oninput: move |e| form.write().description = e.value(),
            }
        }
    }
}

fn project_state_verb(state: ProjectState) -> &'static str {
    match state {
        ProjectState::Active => "Activate",
        ProjectState::Hidden => "Hide",
        ProjectState::Completed => "Complete",
    }
}

const PROJECT_STATES: [ProjectState; 3] = [
    ProjectState::Active,
    ProjectState::Hidden,
    ProjectState::Completed,
];

#[component]
pub fn ProjectScreen(id: i64) -> Element {
    let ctx = use_context::<Ctx>();
    let mut editing = use_signal(|| false);
    let mut form = use_signal(ProjectForm::default);
    let data = match view::project_screen(&ctx.store.read(), id, Timestamp::now()) {
        Ok(data) => data,
        Err(error) => {
            return rsx! {
                LoadError { message: error.to_string() }
            };
        }
    };
    let project = data.project;
    let state = project.state;
    let for_edit = project.clone();
    rsx! {
        header { class: "screen-head",
            h2 { "{project.name}" }
            span { class: "badge state-{state.as_str()}", "{state.as_str()}" }
            div { class: "controls",
                button {
                    onclick: move |_| {
                        form.set(ProjectForm::from_project(&ctx.store.read(), &for_edit));
                        editing.set(true);
                    },
                    "Edit"
                }
                for target in PROJECT_STATES.into_iter().filter(|target| *target != state) {
                    button {
                        key: "{target.as_str()}",
                        onclick: move |_| {
                            ctx.act(|store, now| Ok(store.set_project_state(id, target, now)?));
                        },
                        {project_state_verb(target)}
                    }
                }
                ConfirmButton {
                    label: "Delete",
                    prompt: "Delete this project and its {data.total} todos?",
                    onconfirm: move |_| {
                        if ctx.act(|store, now| Ok(store.delete_project(id, now)?)).is_some() {
                            ctx.go(Route::Projects);
                        }
                    },
                }
            }
        }
        if editing() {
            form {
                class: "card",
                onsubmit: move |event: FormEvent| {
                    event.prevent_default();
                    let data = form.read().clone();
                    if ctx.act(|store, now| forms::save_project(store, id, &data, now)).is_some() {
                        editing.set(false);
                    }
                },
                ProjectFields { form }
                div { class: "form-actions",
                    button { r#type: "submit", class: "primary", "Save" }
                    button { r#type: "button", onclick: move |_| editing.set(false), "Cancel" }
                }
            }
        } else {
            if let Some(description) = project.description.clone() {
                p { class: "project-description", "{description}" }
            }
            if data.default_context.is_some() || project.default_tags.is_some() {
                p { class: "footnote",
                    if let Some(context) = data.default_context.clone() {
                        span { "Default context: @{context}. " }
                    }
                    if let Some(tags) = project.default_tags.clone() {
                        span { "Default tags: {tags}." }
                    }
                }
            }
        }
        if state != ProjectState::Completed {
            AddTodo { context: data.default_context.clone(), project: project.name.clone() }
        }
        TodoList {
            title: t("list.next_actions"),
            rows: data.sections.active,
            show_project: false,
            empty: "No next actions in this project.",
        }
        TodoList { title: t("list.deferred_pending"), rows: data.sections.waiting, show_project: false }
        TodoList { title: t("list.completed"), rows: data.sections.completed, show_project: false }
        super::more::NotesBlock { project_id: id }
    }
}

#[component]
pub fn Projects() -> Element {
    let ctx = use_context::<Ctx>();
    let mut form = use_signal(ProjectForm::default);
    let dragging = use_signal(|| None::<i64>);
    let lines = match view::project_lines(&ctx.store.read()) {
        Ok(lines) => lines,
        Err(error) => {
            return rsx! {
                LoadError { message: error.to_string() }
            };
        }
    };
    let sections = PROJECT_STATES.map(|state| {
        let lines: Vec<_> = lines
            .iter()
            .filter(|line| line.project.state == state)
            .cloned()
            .collect();
        let ids: Vec<i64> = lines.iter().map(|line| line.project.id).collect();
        (state, lines, ids)
    });
    rsx! {
        h2 { {t("nav.projects")} }
        form {
            class: "card",
            onsubmit: move |event: FormEvent| {
                event.prevent_default();
                let data = form.read().clone();
                if ctx.act(|store, now| forms::add_project(store, &data, now)).is_some() {
                    form.set(ProjectForm::default());
                }
            },
            ProjectFields { form }
            div { class: "form-actions",
                button { r#type: "submit", class: "primary", {t("button.add_project")} }
            }
        }
        for (state , lines , ids) in sections {
            if !lines.is_empty() {
                section { class: "entity-list",
                    h3 {
                        "{state.as_str()} "
                        span { class: "count", "{lines.len()}" }
                        button {
                            class: "link",
                            onclick: move |_| {
                                ctx.act(|store, _| Ok(store.alphabetize_projects(state)?));
                            },
                            "Sort by name"
                        }
                    }
                    ul {
                        for line in lines {
                            ProjectLineItem {
                                key: "{line.project.id}",
                                line,
                                peers: ids.clone(),
                                dragging,
                            }
                        }
                    }
                }
            }
        }
    }
}

#[component]
fn ProjectLineItem(
    line: view::ProjectLine,
    peers: Vec<i64>,
    dragging: Signal<Option<i64>>,
) -> Element {
    let ctx = use_context::<Ctx>();
    let mut dragging = dragging;
    let id = line.project.id;
    let state = line.project.state;
    let (over, onto) = (peers.clone(), peers.clone());
    let (up, down) = (peers.clone(), peers);
    let shift = move |peers: &[i64], upwards: bool| {
        let order = forms::moved(peers, peers, id, upwards);
        ctx.act(|store, _| Ok(store.reorder_projects(state, &order)?));
    };
    rsx! {
        li {
            class: "entity",
            "data-id": "{id}",
            draggable: "true",
            title: "Drag to reorder",
            ondragstart: move |_| dragging.set(Some(id)),
            ondragend: move |_| dragging.set(None),
            ondragover: move |event| {
                if dragging().is_some_and(|from| from != id && over.contains(&from)) {
                    event.prevent_default();
                }
            },
            ondrop: move |event| {
                event.prevent_default();
                if let Some(from) = dragging.take() {
                    let order = forms::dropped(&onto, &onto, from, id);
                    ctx.act(|store, _| Ok(store.reorder_projects(state, &order)?));
                }
            },
            button { class: "link name", onclick: move |_| ctx.go(Route::Project(id)), "{line.project.name}" }
            span { class: "counts",
                "{line.active} next"
                if line.waiting > 0 {
                    ", {line.waiting} waiting"
                }
            }
            div { class: "controls",
                button { title: "Move up", onclick: move |_| shift(&up, true), "▲" }
                button { title: "Move down", onclick: move |_| shift(&down, false), "▼" }
                for target in PROJECT_STATES.into_iter().filter(|target| *target != state) {
                    button {
                        key: "{target.as_str()}",
                        onclick: move |_| {
                            ctx.act(|store, now| Ok(store.set_project_state(id, target, now)?));
                        },
                        {project_state_verb(target)}
                    }
                }
            }
        }
    }
}

#[component]
pub fn Contexts() -> Element {
    let ctx = use_context::<Ctx>();
    let mut name = use_signal(String::new);
    let dragging = use_signal(|| None::<i64>);
    let lines = match view::context_lines(&ctx.store.read()) {
        Ok(lines) => lines,
        Err(error) => {
            return rsx! {
                LoadError { message: error.to_string() }
            };
        }
    };
    let all: Vec<i64> = lines.iter().map(|line| line.context.id).collect();
    let sections = [
        ContextState::Active,
        ContextState::Hidden,
        ContextState::Closed,
    ]
    .map(|state| {
        let lines: Vec<_> = lines
            .iter()
            .filter(|line| line.context.state == state)
            .cloned()
            .collect();
        let ids: Vec<i64> = lines.iter().map(|line| line.context.id).collect();
        (state, lines, ids)
    });
    rsx! {
        h2 { {t("nav.contexts")} }
        form {
            class: "card",
            onsubmit: move |event: FormEvent| {
                event.prevent_default();
                let draft = name();
                if ctx.act(|store, now| Ok(store.create_context(&draft, now)?)).is_some() {
                    name.set(String::new());
                }
            },
            div { class: "form-row",
                input {
                    class: "grow",
                    name: "name",
                    placeholder: "Context name",
                    value: "{name}",
                    oninput: move |e| name.set(e.value()),
                }
                button { r#type: "submit", class: "primary", {t("button.add_context")} }
            }
        }
        for (state , lines , ids) in sections {
            if !lines.is_empty() {
                section { class: "entity-list",
                    h3 {
                        "{state.as_str()} "
                        span { class: "count", "{lines.len()}" }
                    }
                    ul {
                        for line in lines {
                            ContextLineItem {
                                key: "{line.context.id}",
                                line,
                                all: all.clone(),
                                peers: ids.clone(),
                                dragging,
                            }
                        }
                    }
                }
            }
        }
    }
}

#[component]
fn ContextLineItem(
    line: view::ContextLine,
    all: Vec<i64>,
    peers: Vec<i64>,
    dragging: Signal<Option<i64>>,
) -> Element {
    let ctx = use_context::<Ctx>();
    let mut dragging = dragging;
    let id = line.context.id;
    let state = line.context.state;
    let over = peers.clone();
    let onto = (all.clone(), peers.clone());
    let lists = (all, peers);
    let other = lists.clone();
    let shift = move |(all, peers): &(Vec<i64>, Vec<i64>), upwards: bool| {
        let order = forms::moved(all, peers, id, upwards);
        ctx.act(|store, _| Ok(store.reorder_contexts(&order)?));
    };
    rsx! {
        li {
            class: "entity",
            "data-id": "{id}",
            draggable: "true",
            title: "Drag to reorder",
            ondragstart: move |_| dragging.set(Some(id)),
            ondragend: move |_| dragging.set(None),
            ondragover: move |event| {
                if dragging().is_some_and(|from| from != id && over.contains(&from)) {
                    event.prevent_default();
                }
            },
            ondrop: move |event| {
                event.prevent_default();
                if let Some(from) = dragging.take() {
                    let order = forms::dropped(&onto.0, &onto.1, from, id);
                    ctx.act(|store, _| Ok(store.reorder_contexts(&order)?));
                }
            },
            button { class: "link name", onclick: move |_| ctx.go(Route::Context(id)), "@{line.context.name}" }
            span { class: "counts", "{line.active} next" }
            div { class: "controls",
                button { title: "Move up", onclick: move |_| shift(&lists, true), "▲" }
                button { title: "Move down", onclick: move |_| shift(&other, false), "▼" }
                if state == ContextState::Active {
                    button {
                        onclick: move |_| {
                            ctx.act(|store, now| Ok(store.hide_context(id, now)?));
                        },
                        "Hide"
                    }
                } else {
                    button {
                        onclick: move |_| {
                            ctx.act(|store, now| Ok(store.activate_context(id, now)?));
                        },
                        "Activate"
                    }
                }
            }
        }
    }
}
