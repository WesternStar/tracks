//! The frame around every screen: navigation, sidebar and messages.

use std::time::Duration;

use dioxus::prelude::*;

use super::{more, screens};
use tracks_store::Theme;

use super::Integration;
use crate::external;
use crate::i18n::{self, t};
use crate::state::{Ctx, Flash, Route};
use crate::view;

const STYLE: &str = include_str!("../style.css");
const KEYS: &str = include_str!("../keys.js");
const EDITOR: &str = include_str!("../editor.js");

const LIGHT: &str = "--bg: #f6f5f1; --panel: #ffffff; --ink: #23262b; --muted: #6c727c; \
    --line: #dcdad3; --accent: #2f6f9f; --accent-ink: #ffffff; --danger: #b3261e; \
    --notice-bg: #e5f2e6; --error-bg: #fbe4e2; --stale1: #fdf8dc; --stale2: #faecbd; \
    --stale3: #f5dda0; --series-0: #2a78d6; --series-1: #eb6834;";
const DARK: &str = "--bg: #1b1d21; --panel: #25282d; --ink: #e6e4df; --muted: #9aa0aa; \
    --line: #3a3e45; --accent: #6aa9d6; --accent-ink: #10202c; --danger: #f2877f; \
    --notice-bg: #213526; --error-bg: #46231f; --stale1: #3c3a22; --stale2: #4d4320; \
    --stale3: #5e471c; --series-0: #3987e5; --series-1: #d95926;";

/// The colour definitions for a theme preference.
pub(crate) fn theme_css(theme: Theme) -> String {
    match theme {
        Theme::Light => format!(":root {{ {LIGHT} color-scheme: light; }}"),
        Theme::Dark => format!(":root {{ {DARK} color-scheme: dark; }}"),
        Theme::System => format!(
            ":root {{ {LIGHT} color-scheme: light dark; }} \
             @media (prefers-color-scheme: dark) {{ :root {{ {DARK} }} }}"
        ),
    }
}

/// Development hook: when `TRACKS_UI_SCRIPT` names a JavaScript file, it is
/// run in the window once the app is up. Each string the script sends is
/// printed; `exit` closes the app. Used to drive the real UI in a smoke test.
///
/// An Android app cannot be given environment variables, so there the script
/// is `ui-script.js` beside the database (put there with `adb shell run-as`),
/// run once and then renamed; what it sends goes to logcat.
#[cfg(debug_assertions)]
fn use_ui_script(ctx: Ctx) {
    use_future(move || async move {
        let path = match std::env::var("TRACKS_UI_SCRIPT") {
            Ok(path) => std::path::PathBuf::from(path),
            Err(_) if super::ON_PHONE => {
                let Some(db_path) = ctx.db_path.peek().clone() else {
                    return;
                };
                let path = db_path.with_file_name("ui-script.js");
                if !path.is_file() {
                    return;
                }
                path
            }
            Err(_) => return,
        };
        let script = match std::fs::read_to_string(&path) {
            Ok(script) => script,
            Err(error) => {
                eprintln!("TRACKS_UI_SCRIPT: {}: {error}", path.display());
                std::process::exit(2);
            }
        };
        if super::ON_PHONE {
            let _ = std::fs::rename(&path, path.with_extension("js.done"));
        }
        let mut eval = document::eval(&script);
        while let Ok(message) = eval.recv::<String>().await {
            if message == "exit" {
                std::process::exit(0);
            }
            println!("{message}");
        }
    });
}

#[cfg(not(debug_assertions))]
fn use_ui_script(_ctx: Ctx) {}

/// The root component. [`crate::install`] must have been called first.
#[component]
pub fn App() -> Element {
    let ctx = use_context_provider(Ctx::from_installed);
    use_future(move || async move {
        loop {
            tokio::time::sleep(Duration::from_secs(60)).await;
            ctx.wake_deferred();
        }
    });
    use_future(move || async move {
        loop {
            ctx.poll_sync();
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
    });
    // Coming back to the app (switching to it on a phone, showing the window
    // on a desktop) is when other devices' changes are most wanted.
    use_future(move || async move {
        let mut eval = document::eval(
            "document.addEventListener('visibilitychange', () => {
                 if (document.visibilityState === 'visible') dioxus.send(true);
             });",
        );
        while eval.recv::<bool>().await.is_ok() {
            if let Some(handle) = ctx.sync.peek().as_ref() {
                handle.sync_now();
            }
        }
    });
    use_ui_script(ctx);
    // Keyboard navigation of the lists.
    use_effect(|| {
        document::eval(KEYS);
    });
    // Ctrl+e in a multi-line field: the page sends the text, the editor
    // command runs, and the page gets the result, or null to leave it alone.
    use_future(move || async move {
        let mut flash = ctx.flash;
        let mut eval = document::eval(EDITOR);
        while let Ok(text) = eval.recv::<String>().await {
            let command = ctx
                .store
                .peek()
                .preferences()
                .map(|prefs| prefs.external_editor)
                .unwrap_or_default();
            let edited = tokio::task::spawn_blocking(move || external::edit(&command, &text))
                .await
                .map_err(anyhow::Error::from)
                .and_then(|result| result);
            let reply = match edited {
                Ok(text) => Some(text),
                Err(error) => {
                    flash.set(Some(Flash::Error(format!("{error:#}"))));
                    None
                }
            };
            if eval.send(reply).is_err() {
                break;
            }
        }
    });

    let prefs = ctx.store.read().preferences().ok();
    // Set before anything below renders, so every phrase is in the language.
    i18n::set_locale(prefs.as_ref().and_then(|prefs| prefs.locale.as_deref()));
    let theme = theme_css(prefs.map(|prefs| prefs.theme).unwrap_or_default());
    let desktop = ctx.desktop.read().is_some();
    let route = (ctx.route)();
    let choices = view::choices(&ctx.store.read()).unwrap_or_default();
    rsx! {
        style { {theme} }
        style { {STYLE} }
        if desktop {
            Integration {}
        }
        datalist { id: "context-names",
            for name in choices.contexts {
                option { key: "{name}", value: "{name}" }
            }
        }
        datalist { id: "project-names",
            for name in choices.projects {
                option { key: "{name}", value: "{name}" }
            }
        }
        Nav {}
        div { class: "layout",
            Sidebar {}
            main {
                FlashLine {}
                // Keyed by route, so each screen starts with fresh form state.
                for route in [route] {
                    div { key: "{route:?}", class: "screen",
                        match route {
                            Route::Home => rsx! {
                                screens::Home {}
                            },
                            Route::Starred => rsx! {
                                screens::Starred {}
                            },
                            Route::Tickler => rsx! {
                                screens::Tickler {}
                            },
                            Route::Projects => rsx! {
                                screens::Projects {}
                            },
                            Route::Contexts => rsx! {
                                screens::Contexts {}
                            },
                            Route::Context(id) => rsx! {
                                screens::ContextScreen { id }
                            },
                            Route::Project(id) => rsx! {
                                screens::ProjectScreen { id }
                            },
                            Route::Tag(name) => rsx! {
                                screens::Tag { name }
                            },
                            Route::Recurring => rsx! {
                                more::Recurring {}
                            },
                            Route::Notes => rsx! {
                                more::Notes {}
                            },
                            Route::Review => rsx! {
                                more::Review {}
                            },
                            Route::Calendar => rsx! {
                                more::Calendar {}
                            },
                            Route::Done => rsx! {
                                more::Done {}
                            },
                            Route::Stats => rsx! {
                                more::Stats {}
                            },
                            Route::Search(terms) => rsx! {
                                more::Search { terms }
                            },
                            Route::Preferences => rsx! {
                                more::PreferencesScreen {}
                            },
                            Route::Data => rsx! {
                                more::DataScreen {}
                            },
                        }
                    }
                }
            }
        }
    }
}

#[component]
fn Nav() -> Element {
    let ctx = use_context::<Ctx>();
    let current = (ctx.route)();
    // On a phone the tabs scroll sideways: keep the current one in view.
    use_effect(move || {
        let _ = (ctx.route)();
        document::eval(
            "requestAnimationFrame(() => document.querySelector('nav.top .tabs button.current')
                 ?.scrollIntoView({ block: 'nearest', inline: 'nearest' }));",
        );
    });
    let items = [
        ("home", t("nav.home"), Route::Home),
        ("starred", t("nav.starred"), Route::Starred),
        ("projects", t("nav.projects"), Route::Projects),
        ("contexts", t("nav.contexts"), Route::Contexts),
        ("tickler", t("nav.tickler"), Route::Tickler),
        ("recurring", t("nav.recurring"), Route::Recurring),
        ("calendar", t("nav.calendar"), Route::Calendar),
        ("review", t("nav.review"), Route::Review),
        ("done", t("nav.done"), Route::Done),
        ("notes", t("nav.notes"), Route::Notes),
        ("stats", t("nav.stats"), Route::Stats),
        ("preferences", t("nav.preferences"), Route::Preferences),
        ("data", t("nav.data"), Route::Data),
    ];
    let today = view::title_date(&ctx.store.read(), jiff::Timestamp::now()).unwrap_or_default();
    let mut terms = use_signal(|| match &current {
        Route::Search(terms) => terms.clone(),
        _ => String::new(),
    });
    rsx! {
        nav { class: "top",
            span { class: "brand", "Tracks" }
            span { class: "today", "{today}" }
            div { class: "tabs",
                for (name , label , route) in items {
                    button {
                        key: "{name}",
                        "data-nav": name,
                        class: if current == route { "nav current" } else { "nav" },
                        onclick: move |_| ctx.go(route.clone()),
                        "{label}"
                    }
                }
            }
            form {
                class: "search",
                role: "search",
                onsubmit: move |event: FormEvent| {
                    event.prevent_default();
                    ctx.go(Route::Search(terms().trim().to_owned()));
                },
                input {
                    r#type: "search",
                    name: "terms",
                    placeholder: t("nav.search"),
                    value: "{terms}",
                    oninput: move |e| terms.set(e.value()),
                }
            }
        }
    }
}

#[component]
fn FlashLine() -> Element {
    let mut ctx = use_context::<Ctx>();
    let Some(flash) = (ctx.flash)() else {
        return rsx! {};
    };
    let (class, text) = match flash {
        Flash::Notice(text) => ("flash notice", text),
        Flash::Error(text) => ("flash error", text),
    };
    rsx! {
        p { class: "{class}",
            "{text}"
            button { class: "link", title: "Dismiss", onclick: move |_| ctx.flash.set(None), "✕" }
        }
    }
}

#[component]
fn Sidebar() -> Element {
    let ctx = use_context::<Ctx>();
    let side = view::sidebar(&ctx.store.read()).unwrap_or_default();
    let current = (ctx.route)();
    let context_groups = [
        (t("side.contexts"), side.contexts),
        (t("side.hidden_contexts"), side.hidden_contexts),
    ];
    let project_groups = [
        (t("side.projects"), side.projects),
        (t("side.hidden_projects"), side.hidden_projects),
        (t("side.completed_projects"), side.completed_projects),
    ];
    rsx! {
        aside { class: "sidebar",
            for (title , contexts) in context_groups {
                if !contexts.is_empty() {
                    h4 { "{title}" }
                    ul {
                        for context in contexts {
                            li { key: "{context.id}",
                                button {
                                    class: if current == Route::Context(context.id) { "link current" } else { "link" },
                                    onclick: move |_| ctx.go(Route::Context(context.id)),
                                    "@{context.name}"
                                }
                            }
                        }
                    }
                }
            }
            for (title , projects) in project_groups {
                if !projects.is_empty() {
                    h4 { "{title}" }
                    ul {
                        for project in projects {
                            li { key: "{project.id}",
                                button {
                                    class: if current == Route::Project(project.id) { "link current" } else { "link" },
                                    onclick: move |_| ctx.go(Route::Project(project.id)),
                                    "{project.name}"
                                }
                            }
                        }
                    }
                }
            }
            if !side.tags.is_empty() {
                h4 { {t("side.tags")} }
                div { class: "tag-cloud",
                    for tag in side.tags {
                        button {
                            key: "{tag}",
                            class: "tag",
                            onclick: move |_| ctx.go(Route::Tag(tag.clone())),
                            "{tag}"
                        }
                    }
                }
            }
        }
    }
}
