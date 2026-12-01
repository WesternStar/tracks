//! Plain data types for rows. Behaviour lives in the sibling modules:
//! [`crate::todo`], [`crate::project`], [`crate::context`].

use jiff::Timestamp;

use crate::recurrence::Recurrence;
use crate::state::{ContextState, ProjectState, RecurringState, TodoState};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Context {
    pub id: i64,
    pub name: String,
    pub position: i64,
    pub state: ContextState,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Project {
    pub id: i64,
    pub name: String,
    pub description: Option<String>,
    pub position: i64,
    pub state: ProjectState,
    pub default_context_id: Option<i64>,
    /// Comma-separated tag list applied to new todos in this project.
    pub default_tags: Option<String>,
    pub completed_at: Option<Timestamp>,
    pub last_reviewed: Option<Timestamp>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Todo {
    pub id: i64,
    pub context_id: i64,
    pub project_id: Option<i64>,
    pub description: String,
    pub notes: Option<String>,
    pub state: TodoState,
    pub starred: bool,
    pub due: Option<Timestamp>,
    pub show_from: Option<Timestamp>,
    pub completed_at: Option<Timestamp>,
    pub recurring_todo_id: Option<i64>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

/// A free-text note attached to a project. The body is Markdown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Note {
    pub id: i64,
    pub project_id: i64,
    pub body: String,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecurringTodo {
    pub id: i64,
    pub context_id: i64,
    pub project_id: Option<i64>,
    pub description: String,
    pub notes: Option<String>,
    pub state: RecurringState,
    /// Dates inside are wall-clock values in the user's time zone.
    pub recurrence: Recurrence,
    /// How many todos this series has generated since it was last activated.
    pub occurrences_count: u32,
    pub completed_at: Option<Timestamp>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}
