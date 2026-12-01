//! The Tracks desktop UI.
//!
//! - `view` loads what each screen shows into plain values.
//! - `forms` holds what the forms do when submitted.
//! - `state` is the shared state: the store, the current screen, messages.
//! - `ui` is the Dioxus components, kept thin over the three above.

pub mod data;
pub mod external;
pub mod forms;
pub mod i18n;
pub mod links;
pub mod markdown;
pub mod notices;
pub mod recurring_form;
pub mod state;
pub mod sync;
mod ui;
pub mod view;

pub use state::{Desktop, Route, enable_desktop, install, set_db_path};
pub use ui::{App, ICON_PNG};
