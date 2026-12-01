use tracks_core::ParseStateError;
use tracks_core::context::ContextError;
use tracks_core::project::ProjectError;
use tracks_core::recurrence::RecurrenceError;
use tracks_core::todo::TodoError;

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("database error: {0}")]
    Sqlite(#[from] rusqlite::Error),

    #[error("schema migration failed: {0}")]
    Migration(#[from] rusqlite_migration::Error),

    #[error("invalid data in {table}.{column} (row {id}): {reason}")]
    InvalidData {
        table: &'static str,
        column: &'static str,
        id: i64,
        reason: String,
    },

    #[error("the database already contains data")]
    NotEmpty,

    #[error("no {kind} with id {id}")]
    NotFound { kind: &'static str, id: i64 },

    #[error("a {kind} named {name:?} already exists")]
    NameTaken { kind: &'static str, name: String },

    #[error(transparent)]
    Todo(#[from] TodoError),

    #[error(transparent)]
    Project(#[from] ProjectError),

    #[error(transparent)]
    Context(#[from] ContextError),

    #[error(transparent)]
    Recurrence(#[from] RecurrenceError),

    #[error("a todo needs a context: give one, or use a project that has a default context")]
    ContextRequired,

    #[error("description is too long (maximum is {max} characters)")]
    DescriptionTooLong { max: usize },

    #[error("a note cannot be empty")]
    BlankNote,

    #[error("backup failed: {0}")]
    Backup(String),

    #[error("cannot restore from {path}: {reason}")]
    BadBackup { path: String, reason: String },

    #[error("export failed: {0}")]
    Export(String),

    #[error("todo {predecessor} is already completed, so nothing can wait on it")]
    PredecessorCompleted { predecessor: i64 },

    #[error(
        "making todo {successor} wait on todo {predecessor} would create a circular dependency"
    )]
    CircularDependency { successor: i64, predecessor: i64 },
}

impl StoreError {
    pub(crate) fn bad_state(table: &'static str, id: i64, err: ParseStateError) -> Self {
        Self::InvalidData {
            table,
            column: "state",
            id,
            reason: err.to_string(),
        }
    }

    pub(crate) fn bad_timestamp(
        table: &'static str,
        column: &'static str,
        id: i64,
        err: jiff::Error,
    ) -> Self {
        Self::InvalidData {
            table,
            column,
            id,
            reason: err.to_string(),
        }
    }

    pub(crate) fn invalid(
        table: &'static str,
        column: &'static str,
        id: i64,
        reason: impl ToString,
    ) -> Self {
        Self::InvalidData {
            table,
            column,
            id,
            reason: reason.to_string(),
        }
    }
}
