//! Joining in with the desktop: the tray icon, the quick-add key,
//! notifications, daily backups, links from other programs, and noticing
//! changes another program made to the database.
//!
//! Rendered only when [`crate::enable_desktop`] was called, which the tests
//! that render to HTML do not do.

use std::rc::Rc;
use std::str::FromStr;
use std::time::Duration;

use dioxus::desktop::trayicon::menu::{Menu, MenuId, MenuItem, PredefinedMenuItem};
use dioxus::desktop::trayicon::{TrayIcon, TrayIconBuilder};
use dioxus::desktop::{
    HotKeyState, ShortcutHandle, WindowCloseBehaviour, icon_from_memory,
    use_tray_menu_event_handler, window,
};
use dioxus::prelude::*;
use global_hotkey::hotkey::HotKey;
use jiff::Timestamp;

use crate::data;
use crate::forms::TodoForm;
use crate::links::{self, Action};
use crate::notices::{self, Notice};
use crate::state::{Ctx, Flash};

use super::ICON_PNG;

/// Ask for a folder, starting at `start`.
pub async fn pick_folder(title: &str, start: String) -> Option<String> {
    rfd::AsyncFileDialog::new()
        .set_title(title)
        .set_directory(start)
        .pick_folder()
        .await
        .map(|picked| picked.path().display().to_string())
}

/// Ask for a backup file to restore, starting in `start`.
pub async fn pick_backup(start: String) -> Option<String> {
    rfd::AsyncFileDialog::new()
        .set_title("Backup to restore")
        .add_filter("Tracks backup", &["db"])
        .set_directory(start)
        .pick_file()
        .await
        .map(|picked| picked.path().display().to_string())
}

/// Show a desktop notification. Sent from another thread: the notification
/// service can be slow to answer, and a failure only means no notification.
pub fn send_notification(notice: Notice) {
    std::thread::spawn(move || {
        let _ = notify_rust::Notification::new()
            .appname("Tracks")
            .summary(&notice.title)
            .body(&notice.body)
            .show();
    });
}

/// Check that text names a key combination, such as `Ctrl+Alt+A`.
pub fn check_hotkey(text: &str) -> anyhow::Result<()> {
    HotKey::from_str(text)
        .map(|_| ())
        .map_err(|error| anyhow::anyhow!("{text:?} is not a key combination: {error}"))
}

fn show_window() {
    let desktop = window();
    desktop.window.set_visible(true);
    desktop.window.set_minimized(false);
    desktop.window.set_focus();
}

fn quit() {
    let desktop = window();
    desktop.set_close_behavior(WindowCloseBehaviour::WindowCloses);
    desktop.close();
}

struct Tray {
    icon: TrayIcon,
    /// The first menu line, which says what is due.
    due: MenuItem,
    show: MenuId,
    add: MenuId,
    quit: MenuId,
}

fn build_tray() -> anyhow::Result<Tray> {
    let due = MenuItem::new("Tracks", false, None);
    let show = MenuItem::new("Show Tracks", true, None);
    let add = MenuItem::new("Quick add", true, None);
    let quit = MenuItem::new("Quit", true, None);
    let menu = Menu::new();
    menu.append_items(&[
        &due,
        &PredefinedMenuItem::separator(),
        &show,
        &add,
        &PredefinedMenuItem::separator(),
        &quit,
    ])?;
    let icon = TrayIconBuilder::new()
        .with_menu(Box::new(menu))
        .with_menu_on_left_click(false)
        .with_icon(icon_from_memory(ICON_PNG)?)
        .with_tooltip("Tracks")
        .build()?;
    Ok(Tray {
        icon,
        due,
        show: show.id().clone(),
        add: add.id().clone(),
        quit: quit.id().clone(),
    })
}

/// The tray icon, or `None` on a desktop that has no tray. Where the system
/// library for trays is missing, creating one panics rather than failing, so
/// that is caught too.
fn try_tray() -> Option<Rc<Tray>> {
    match std::panic::catch_unwind(build_tray) {
        Ok(Ok(tray)) => Some(Rc::new(tray)),
        Ok(Err(error)) => {
            eprintln!("tracks: no tray icon: {error:#}");
            None
        }
        Err(_) => {
            eprintln!("tracks: no tray icon: the desktop's tray library is not available");
            None
        }
    }
}

fn follow_link(ctx: Ctx, link: &str) {
    let mut flash = ctx.flash;
    let action = links::parse(link).and_then(|link| links::resolve(&ctx.store.peek(), link));
    match action {
        Ok(action) => ctx.open(action),
        Err(error) => flash.set(Some(Flash::Error(format!("{error:#}")))),
    }
}

/// Once a day: the backup, and the notification of what is due.
fn daily(ctx: Ctx, notified: &mut Option<jiff::civil::Date>) {
    let mut flash = ctx.flash;
    let now = Timestamp::now();
    let Ok(prefs) = ctx.store.peek().preferences() else {
        return;
    };
    if let Some(db_path) = ctx.db_path.peek().as_deref().filter(|_| prefs.backup_daily)
        && let Err(error) = data::daily_backup(&ctx.store.peek(), db_path, prefs.backup_keep, now)
    {
        flash.set(Some(Flash::Error(format!(
            "The daily backup failed: {error:#}"
        ))));
    }
    if let Ok(due) = notices::due(&ctx.store.peek(), now)
        && *notified != Some(due.day)
    {
        *notified = Some(due.day);
        if let Some(notice) = due.notice() {
            ctx.notify(notice);
        }
    }
}

#[component]
pub fn Integration() -> Element {
    let ctx = use_context::<Ctx>();
    let tray = use_hook(try_tray);
    let has_tray = tray.is_some();

    // Reading the store here keeps the tray's first line current.
    if let Some(tray) = &tray
        && let Ok(due) = notices::due(&ctx.store.read(), Timestamp::now())
    {
        let text = due.tooltip();
        if tray.due.text() != text {
            tray.due.set_text(&text);
            let _ = tray.icon.set_tooltip(Some(&text));
        }
    }

    let quick_add = use_callback(move |_: ()| {
        show_window();
        ctx.open(Action::Draft(TodoForm::default()));
    });

    use_tray_menu_event_handler(move |event| {
        let Some(tray) = &tray else {
            return;
        };
        if event.id == tray.show {
            show_window();
        } else if event.id == tray.add {
            quick_add(());
        } else if event.id == tray.quit {
            quit();
        }
    });

    // The quick-add key follows the preference.
    let wanted_key = use_memo(move || {
        ctx.store
            .read()
            .preferences()
            .map(|prefs| prefs.quick_add_hotkey)
            .unwrap_or_default()
    });
    let mut registered = use_signal(|| None::<ShortcutHandle>);
    use_effect(move || {
        let wanted = wanted_key();
        let mut flash = ctx.flash;
        if let Some(old) = registered.write().take() {
            window().remove_shortcut(old);
        }
        if wanted.is_empty() {
            return;
        }
        let made = HotKey::from_str(&wanted)
            .map_err(|error| error.to_string())
            .and_then(|key| {
                window()
                    .create_shortcut(key, move |state| {
                        if state == HotKeyState::Pressed {
                            quick_add(());
                        }
                    })
                    .map_err(|error| format!("{error:?}"))
            });
        match made {
            Ok(handle) => registered.set(Some(handle)),
            Err(error) => flash.set(Some(Flash::Error(format!(
                "The quick-add key {wanted} could not be set up: {error}"
            )))),
        }
    });

    // Closing the window hides it only when there is a tray to bring it back.
    let keep = use_memo(move || {
        has_tray
            && ctx
                .store
                .read()
                .preferences()
                .is_ok_and(|prefs| prefs.keep_in_tray)
    });
    use_effect(move || {
        window().set_close_behavior(if keep() {
            WindowCloseBehaviour::WindowHides
        } else {
            WindowCloseBehaviour::WindowCloses
        });
    });

    use_future(move || async move {
        let mut store = ctx.store;
        let first_link = ctx.desktop.peek().as_ref().and_then(|d| d.link.clone());
        if let Some(link) = first_link {
            follow_link(ctx, &link);
        }
        let mut seen = store.peek().data_version().unwrap_or_default();
        let mut notified = None;
        let mut seconds = 0u32;
        loop {
            if seconds.is_multiple_of(60) {
                daily(ctx, &mut notified);
            }
            tokio::time::sleep(Duration::from_secs(1)).await;
            seconds = seconds.wrapping_add(1);

            let db_path = ctx.db_path.peek().clone();
            for link in db_path.iter().flat_map(|path| links::receive(path)) {
                show_window();
                follow_link(ctx, &link);
            }
            // Another program, such as the command-line tool, changed the
            // data: redraw.
            let version = store.peek().data_version().unwrap_or(seen);
            if version != seen {
                seen = version;
                drop(store.write());
            }
        }
    });

    rsx! {}
}
