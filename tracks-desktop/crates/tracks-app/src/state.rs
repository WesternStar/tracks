//! Application state shared by every component.

use std::cell::RefCell;
use std::path::PathBuf;

use dioxus::prelude::*;
use jiff::Timestamp;
use tracks_core::TodoState;
use tracks_store::Store;

use crate::forms::TodoForm;
use crate::links::Action;
use crate::notices::Notice;
use crate::sync::{SyncHandle, SyncStatus};

/// The screen being shown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Route {
    Home,
    Starred,
    Tickler,
    Projects,
    Contexts,
    Context(i64),
    Project(i64),
    Tag(String),
    Recurring,
    Notes,
    Review,
    Calendar,
    Done,
    Stats,
    Search(String),
    Preferences,
    Data,
}

/// A one-line message above the screen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Flash {
    Notice(String),
    Error(String),
}

thread_local! {
    static INSTALLED: RefCell<Option<(Store, Route)>> = const { RefCell::new(None) };
    static DB_PATH: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
    static DESKTOP: RefCell<Option<Desktop>> = const { RefCell::new(None) };
}

/// Tell the app which file the installed store was opened from. The Data
/// screen keeps safety copies beside it. Leave unset for an in-memory store.
pub fn set_db_path(path: PathBuf) {
    DB_PATH.with(|slot| *slot.borrow_mut() = Some(path));
}

/// How the app joins in with the desktop it runs on.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Desktop {
    /// Show desktop notifications. Off for scripted runs.
    pub notifications: bool,
    /// A link to act on once the window is up.
    pub link: Option<String>,
}

/// Turn on the tray icon, the quick-add key, notifications, daily backups and
/// link handling. Call only when the app runs in a real window.
pub fn enable_desktop(desktop: Desktop) {
    DESKTOP.with(|slot| *slot.borrow_mut() = Some(desktop));
}

/// Hand the app its store and first screen. Call on the thread that will run
/// the UI, before the root component first renders.
pub fn install(store: Store, route: Route) {
    INSTALLED.with(|slot| *slot.borrow_mut() = Some((store, route)));
}

fn take_installed() -> (Store, Route) {
    INSTALLED
        .with(|slot| slot.borrow_mut().take())
        .expect("tracks_app::install must be called before the app renders")
}

/// Handles to the shared state. Reading `store` in a component subscribes it,
/// so every write through [`Ctx::act`] re-renders whatever shows stored data.
#[derive(Clone, Copy)]
pub struct Ctx {
    pub store: Signal<Store>,
    pub route: Signal<Route>,
    pub flash: Signal<Option<Flash>>,
    /// The todo whose edit form is open.
    pub editing: Signal<Option<i64>>,
    /// The database file, when the store is one.
    pub db_path: Signal<Option<PathBuf>>,
    /// Fields waiting to be put into Home's add form, from a link or the
    /// quick-add key.
    pub draft: Signal<Option<TodoForm>>,
    /// Set when the app runs in a real window with desktop integration.
    pub desktop: Signal<Option<Desktop>>,
    /// The sync worker, when the store is a file.
    pub sync: Signal<Option<std::rc::Rc<SyncHandle>>>,
    /// The worker's latest status, copied in by the root component.
    pub sync_status: Signal<Option<SyncStatus>>,
}

impl Ctx {
    /// Build the state from what [`install`] was given.
    pub(crate) fn from_installed() -> Self {
        let (store, route) = take_installed();
        let db_path = DB_PATH.with(|slot| slot.borrow_mut().take());
        let sync = db_path
            .clone()
            .map(|path| std::rc::Rc::new(SyncHandle::start(path)));
        Self {
            store: Signal::new(store),
            route: Signal::new(route),
            flash: Signal::new(None),
            editing: Signal::new(None),
            db_path: Signal::new(db_path),
            draft: Signal::new(None),
            desktop: Signal::new(DESKTOP.with(|slot| slot.borrow_mut().take())),
            sync: Signal::new(sync),
            sync_status: Signal::new(None),
        }
    }

    /// Switch screens.
    pub fn go(mut self, route: Route) {
        self.editing.set(None);
        self.flash.set(None);
        self.route.set(route);
    }

    /// Run a change against the store. A failure becomes the flash message
    /// and `None`; success clears the message.
    pub fn act<T>(
        mut self,
        change: impl FnOnce(&mut Store, Timestamp) -> anyhow::Result<T>,
    ) -> Option<T> {
        let result = change(&mut self.store.write(), Timestamp::now());
        match result {
            Ok(value) => {
                self.flash.set(None);
                Some(value)
            }
            Err(error) => {
                self.flash.set(Some(Flash::Error(format!("{error:#}"))));
                None
            }
        }
    }

    pub fn notice(mut self, text: impl Into<String>) {
        self.flash.set(Some(Flash::Notice(text.into())));
    }

    /// Do what a link or the tray asked for.
    pub fn open(mut self, action: Action) {
        match action {
            Action::Activate => {}
            Action::Go(route) => self.go(route),
            Action::Draft(form) => {
                self.go(Route::Home);
                self.draft.set(Some(form));
            }
        }
    }

    /// Show a desktop notification, if they are on.
    pub fn notify(self, notice: Notice) {
        let allowed = self
            .desktop
            .peek()
            .as_ref()
            .is_some_and(|desktop| desktop.notifications)
            && self
                .store
                .peek()
                .preferences()
                .is_ok_and(|prefs| prefs.notify_due);
        if allowed {
            crate::ui::send_notification(notice);
        }
    }

    /// Copy the sync worker's status in, redrawing what shows stored data if
    /// a sync changed it.
    pub fn poll_sync(mut self) {
        let Some(status) = self.sync.peek().as_ref().map(|handle| handle.status()) else {
            return;
        };
        let previous = self.sync_status.peek().as_ref().map_or(0, |s| s.changes);
        if self.sync_status.peek().as_ref() == Some(&status) {
            return;
        }
        if previous != status.changes {
            drop(self.store.write());
        }
        self.sync_status.set(Some(status));
    }

    /// Bring back deferred todos whose day has come. Re-renders only when
    /// something changed.
    pub fn wake_deferred(mut self) {
        let now = Timestamp::now();
        let ready = self.store.peek().tickler().is_ok_and(|todos| {
            todos.iter().any(|todo| {
                todo.state == TodoState::Deferred && todo.show_from.is_some_and(|at| at <= now)
            })
        });
        if ready {
            let woken = self.store.write().activate_ready_todos(now);
            let names: Vec<String> = woken
                .unwrap_or_default()
                .into_iter()
                .map(|todo| todo.description)
                .collect();
            if let Some(notice) = crate::notices::returned(&names) {
                self.notify(notice);
            }
        }
    }
}
