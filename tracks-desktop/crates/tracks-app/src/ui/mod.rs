//! Dioxus components. They read view models from [`crate::view`] and send
//! changes through [`crate::state::Ctx::act`]; the logic lives in those
//! modules and in `forms`, not here.

mod charts;
#[cfg(not(target_os = "android"))]
mod desktop;
#[cfg(target_os = "android")]
mod mobile;
mod more;
mod screens;
mod shell;
mod todo;

#[cfg(not(target_os = "android"))]
pub use desktop::{Integration, check_hotkey, pick_backup, pick_folder, send_notification};
#[cfg(target_os = "android")]
pub use mobile::{Integration, check_hotkey, pick_backup, pick_folder, send_notification};

/// The icon for the window and the tray.
pub const ICON_PNG: &[u8] = include_bytes!("../../icons/128x128.png");

/// True in the Android build: no tray, no system-wide keys, no file dialogs,
/// and no folders of the user's own to write to.
pub const ON_PHONE: bool = cfg!(target_os = "android");
pub use shell::App;
