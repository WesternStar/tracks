//! Context state machine and validation. Port of `app/models/context.rb`.
//!
//! ```text
//! close     active | hidden -> closed   (only with no active todos)
//! hide      active | closed -> hidden
//! activate  closed | hidden -> active
//! ```

use jiff::Timestamp;

use crate::model::Context;
use crate::state::ContextState;

pub const MAX_NAME_LENGTH: usize = 255;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ContextError {
    #[error("cannot move a context from {from} to {to}")]
    InvalidTransition {
        from: ContextState,
        to: ContextState,
    },
    #[error("a context with active todos cannot be closed")]
    HasActiveTodos,
    #[error("context must have a name")]
    NameBlank,
    #[error("context name must be less than 256 characters")]
    NameTooLong,
}

pub fn validate_name(name: &str) -> Result<(), ContextError> {
    if name.trim().is_empty() {
        return Err(ContextError::NameBlank);
    }
    if name.chars().count() > MAX_NAME_LENGTH {
        return Err(ContextError::NameTooLong);
    }
    Ok(())
}

impl Context {
    pub fn close(&mut self, now: Timestamp, has_active_todos: bool) -> Result<(), ContextError> {
        match self.state {
            ContextState::Active | ContextState::Hidden if has_active_todos => {
                Err(ContextError::HasActiveTodos)
            }
            ContextState::Active | ContextState::Hidden => {
                self.enter(ContextState::Closed, now);
                Ok(())
            }
            ContextState::Closed => Err(self.invalid(ContextState::Closed)),
        }
    }

    pub fn hide(&mut self, now: Timestamp) -> Result<(), ContextError> {
        match self.state {
            ContextState::Active | ContextState::Closed => {
                self.enter(ContextState::Hidden, now);
                Ok(())
            }
            ContextState::Hidden => Err(self.invalid(ContextState::Hidden)),
        }
    }

    pub fn activate(&mut self, now: Timestamp) -> Result<(), ContextError> {
        match self.state {
            ContextState::Closed | ContextState::Hidden => {
                self.enter(ContextState::Active, now);
                Ok(())
            }
            ContextState::Active => Err(self.invalid(ContextState::Active)),
        }
    }

    fn enter(&mut self, target: ContextState, now: Timestamp) {
        self.state = target;
        self.updated_at = now;
    }

    fn invalid(&self, to: ContextState) -> ContextError {
        ContextError::InvalidTransition {
            from: self.state,
            to,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn now() -> Timestamp {
        "2026-03-11T15:30:45Z".parse().unwrap()
    }

    fn agenda() -> Context {
        Context {
            id: 1,
            name: "agenda".into(),
            position: 1,
            state: ContextState::Active,
            created_at: now(),
            updated_at: now(),
        }
    }

    // Ports of test/models/context_test.rb.

    #[test]
    fn validate_presence_of_name() {
        assert_eq!(
            validate_name("").unwrap_err().to_string(),
            "context must have a name"
        );
    }

    #[test]
    fn validate_name_is_less_than_256() {
        assert!(validate_name(&"x".repeat(255)).is_ok());
        let err = validate_name(&"x".repeat(256)).unwrap_err();
        assert_eq!(
            err.to_string(),
            "context name must be less than 256 characters"
        );
    }

    #[test]
    fn hide_context() {
        let mut c = agenda();
        c.hide(now()).unwrap();
        assert_eq!(c.state, ContextState::Hidden);
    }

    #[test]
    fn closing_context_guarded_for_active_todos() {
        let mut c = agenda();
        assert_eq!(
            c.close(now(), true).unwrap_err(),
            ContextError::HasActiveTodos
        );
        assert_eq!(c.state, ContextState::Active);
        c.close(now(), false).unwrap();
        assert_eq!(c.state, ContextState::Closed);
    }

    #[test]
    fn activating_closed_context() {
        let mut c = agenda();
        c.close(now(), false).unwrap();
        c.activate(now()).unwrap();
        assert_eq!(c.state, ContextState::Active);
    }

    #[test]
    fn invalid_transitions() {
        let mut c = agenda();
        assert!(c.activate(now()).is_err());
        c.hide(now()).unwrap();
        assert!(c.hide(now()).is_err());
        c.close(now(), false).unwrap();
        assert!(c.close(now(), false).is_err());
    }
}
