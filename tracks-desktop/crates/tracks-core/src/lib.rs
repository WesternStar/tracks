//! Tracks domain model.
//!
//! This crate is pure: no SQLite, no UI, no clock access. Everything that needs
//! "now" takes it as an argument so behaviour is reproducible in tests.

pub mod calendar;
pub mod clock;
pub mod context;
pub mod done;
pub mod model;
pub mod project;
pub mod recurrence;
pub mod staleness;
pub mod state;
pub mod stats;
pub mod tags;
pub mod time;
pub mod todo;

pub use clock::UserClock;
pub use model::{Context, Note, Project, RecurringTodo, Todo};
pub use state::{ContextState, ParseStateError, ProjectState, RecurringState, TodoState};
