//! The Android counterpart of `desktop.rs`. A phone has no tray, no system-wide
//! keys and no file dialogs; what is left is the daily backup and redrawing
//! when the sync worker changes the data.

use std::collections::HashMap;
use std::time::Duration;

use dioxus::prelude::*;
use jiff::Timestamp;

use crate::data;
use crate::notices::Notice;
use crate::state::{Ctx, Flash};

/// Notifications are not built for Android yet.
pub fn send_notification(_notice: Notice) {}

/// There is no quick-add key on a phone; the setting is hidden.
pub fn check_hotkey(_text: &str) -> anyhow::Result<()> {
    Ok(())
}

/// No file dialogs on a phone; the buttons are hidden.
pub async fn pick_folder(_title: &str, _start: String) -> Option<String> {
    None
}

pub async fn pick_backup(_start: String) -> Option<String> {
    None
}

/// Pass the sync worker's requests for Google tokens to Android's sign-in
/// (`TracksGoogle`, added to the page by `android/MainActivity.kt`), and its
/// answers, which come back as `tracks-google` events, to the worker.
fn use_google_bridge(ctx: Ctx) {
    use_future(move || async move {
        let Some(handle) = ctx.sync.peek().clone() else {
            return;
        };
        let mut answers = document::eval(
            "window.addEventListener('tracks-google', (e) => dioxus.send(e.detail));",
        );
        while let Ok(detail) = answers.recv::<HashMap<String, String>>().await {
            let reply = match (detail.get("token"), detail.get("error")) {
                (Some(token), _) => Ok(token.clone()),
                (None, Some(error)) => Err(error.clone()),
                (None, None) => Err("no answer from Google sign-in".to_owned()),
            };
            handle.bridge().answer(reply);
        }
    });
    use_future(move || async move {
        let Some(handle) = ctx.sync.peek().clone() else {
            return;
        };
        loop {
            if let Some(interactive) = handle.bridge().take_request() {
                document::eval(&format!(
                    "if (window.TracksGoogle) {{ TracksGoogle.authorize({interactive}); }} else {{
                         window.dispatchEvent(new CustomEvent('tracks-google',
                             {{ detail: {{ error: 'this build has no Google sign-in' }} }}));
                     }}"
                ));
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    });
}

#[component]
pub fn Integration() -> Element {
    let ctx = use_context::<Ctx>();
    use_google_bridge(ctx);
    use_future(move || async move {
        let mut store = ctx.store;
        let mut flash = ctx.flash;
        let mut seen = store.peek().data_version().unwrap_or_default();
        let mut seconds = 0u32;
        loop {
            if seconds.is_multiple_of(60)
                && let Some(db_path) = ctx.db_path.peek().clone()
                && let Ok(prefs) = store.peek().preferences()
                && prefs.backup_daily
                && let Err(error) =
                    data::daily_backup(&store.peek(), &db_path, prefs.backup_keep, Timestamp::now())
            {
                flash.set(Some(Flash::Error(format!(
                    "The daily backup failed: {error:#}"
                ))));
            }
            tokio::time::sleep(Duration::from_secs(1)).await;
            seconds = seconds.wrapping_add(1);
            let version = store.peek().data_version().unwrap_or(seen);
            if version != seen {
                seen = version;
                drop(store.write());
            }
        }
    });
    rsx! {}
}
