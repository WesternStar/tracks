//! The todo state machine and validation. Port of the `aasm` block and the
//! validations in `app/models/todo.rb`.
//!
//! ```text
//! defer     active                      -> deferred
//! complete  active | deferred | pending -> completed
//! block     active | deferred           -> pending
//! activate  deferred                    -> active
//!           completed                   -> active     (no uncompleted predecessors)
//!           completed                   -> pending    (uncompleted predecessors)
//!           pending                     -> active     (no uncompleted predecessors, not deferred)
//!           pending                     -> deferred   (no uncompleted predecessors, show_from ahead)
//! ```
//!
//! Entering `completed` stamps `completed_at`; leaving it clears the stamp.
//! Leaving `deferred` clears `show_from`.
//!
//! These functions change one todo in memory. The effects on other todos
//! (unblocking successors, generating the next recurring todo) are orchestrated
//! by the store, which is where the other rows are.

use jiff::Timestamp;

use crate::clock::UserClock;
use crate::model::Todo;
use crate::state::TodoState;

pub const MAX_DESCRIPTION_LENGTH: usize = 300;
pub const MAX_NOTES_LENGTH: usize = 60_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TodoEvent {
    Defer,
    Complete,
    Activate,
    Block,
}

impl TodoEvent {
    fn as_str(self) -> &'static str {
        match self {
            Self::Defer => "defer",
            Self::Complete => "complete",
            Self::Activate => "activate",
            Self::Block => "block",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum TodoError {
    #[error("cannot {} a todo that is {from}{}", event.as_str(), reason.map(|r| format!(": {r}")).unwrap_or_default())]
    InvalidTransition {
        event: TodoEvent,
        from: TodoState,
        reason: Option<&'static str>,
    },
    #[error("description can't be blank")]
    DescriptionBlank,
    #[error("description is too long (maximum is {MAX_DESCRIPTION_LENGTH} characters)")]
    DescriptionTooLong,
    #[error("notes is too long (maximum is {MAX_NOTES_LENGTH} characters)")]
    NotesTooLong,
    #[error("show from must be a date in the future")]
    ShowFromInPast,
    #[error("a deferred todo needs a show from date")]
    DeferredWithoutShowFrom,
}

/// Check the free-text fields. Lengths are counted in characters, as Rails does.
pub fn validate_text(description: &str, notes: Option<&str>) -> Result<(), TodoError> {
    if description.trim().is_empty() {
        return Err(TodoError::DescriptionBlank);
    }
    if description.chars().count() > MAX_DESCRIPTION_LENGTH {
        return Err(TodoError::DescriptionTooLong);
    }
    if notes.is_some_and(|notes| notes.chars().count() > MAX_NOTES_LENGTH) {
        return Err(TodoError::NotesTooLong);
    }
    Ok(())
}

/// The state a new todo starts in: deferred when it should first show on a
/// later day than today, otherwise active.
pub fn initial_state(show_from: Option<Timestamp>, now: Timestamp, clock: &UserClock) -> TodoState {
    match show_from {
        Some(show_from) if clock.date(show_from) > clock.date(now) => TodoState::Deferred,
        _ => TodoState::Active,
    }
}

impl Todo {
    pub fn is_completed(&self) -> bool {
        self.state == TodoState::Completed
    }

    /// Mark the todo done.
    pub fn complete(&mut self, now: Timestamp) -> Result<(), TodoError> {
        match self.state {
            TodoState::Active | TodoState::Deferred | TodoState::Pending => {
                self.enter(TodoState::Completed, now);
                Ok(())
            }
            TodoState::Completed => Err(self.invalid(TodoEvent::Complete, None)),
        }
    }

    /// Bring the todo back into play. Where it lands depends on what it is
    /// waiting for; see the table in the module documentation.
    pub fn activate(
        &mut self,
        now: Timestamp,
        has_uncompleted_predecessors: bool,
    ) -> Result<(), TodoError> {
        let target = match self.state {
            TodoState::Deferred => TodoState::Active,
            TodoState::Completed if has_uncompleted_predecessors => TodoState::Pending,
            TodoState::Completed => TodoState::Active,
            TodoState::Pending if has_uncompleted_predecessors => {
                return Err(self.invalid(
                    TodoEvent::Activate,
                    Some("it still has uncompleted predecessors"),
                ));
            }
            TodoState::Pending => match self.show_from {
                // Unblocked, but not due to show yet: back to the tickler.
                Some(show_from) if show_from >= now => TodoState::Deferred,
                _ => TodoState::Active,
            },
            TodoState::Active => return Err(self.invalid(TodoEvent::Activate, None)),
        };
        self.enter(target, now);
        Ok(())
    }

    /// Move an active todo to the tickler. `show_from` must already be set.
    pub fn defer(&mut self, now: Timestamp) -> Result<(), TodoError> {
        if self.state != TodoState::Active {
            return Err(self.invalid(TodoEvent::Defer, None));
        }
        if self.show_from.is_none() {
            return Err(TodoError::DeferredWithoutShowFrom);
        }
        self.enter(TodoState::Deferred, now);
        Ok(())
    }

    /// Mark the todo as waiting on a predecessor.
    pub fn block(&mut self, now: Timestamp) -> Result<(), TodoError> {
        match self.state {
            TodoState::Active | TodoState::Deferred => {
                self.enter(TodoState::Pending, now);
                Ok(())
            }
            TodoState::Pending | TodoState::Completed => Err(self.invalid(TodoEvent::Block, None)),
        }
    }

    /// Complete a todo that is not completed; reactivate one that is.
    pub fn toggle_completion(
        &mut self,
        now: Timestamp,
        has_uncompleted_predecessors: bool,
    ) -> Result<(), TodoError> {
        if self.is_completed() {
            self.activate(now, has_uncompleted_predecessors)
        } else {
            self.complete(now)
        }
    }

    /// Set or clear the show-from date. Port of `Todo#show_from=` plus the
    /// "must be a date in the future" validation.
    ///
    /// - Clearing it on a deferred todo activates the todo.
    /// - Setting a day after today on an active todo defers it.
    /// - A day before today is rejected.
    pub fn set_show_from(
        &mut self,
        show_from: Option<Timestamp>,
        now: Timestamp,
        clock: &UserClock,
    ) -> Result<(), TodoError> {
        let Some(show_from) = show_from else {
            if self.state == TodoState::Deferred {
                // Leaving `deferred` clears show_from.
                return self.activate(now, false);
            }
            self.show_from = None;
            return Ok(());
        };

        let today = clock.date(now);
        let day = clock.date(show_from);
        if day < today {
            return Err(TodoError::ShowFromInPast);
        }
        self.show_from = Some(show_from);
        if self.state == TodoState::Active && day > today {
            self.defer(now)?;
        }
        Ok(())
    }

    fn enter(&mut self, target: TodoState, now: Timestamp) {
        if self.state == TodoState::Completed && target != TodoState::Completed {
            self.completed_at = None;
        }
        if self.state == TodoState::Deferred && target != TodoState::Deferred {
            self.show_from = None;
        }
        if target == TodoState::Completed {
            self.completed_at = Some(now);
        }
        self.state = target;
        self.updated_at = now;
    }

    fn invalid(&self, event: TodoEvent, reason: Option<&'static str>) -> TodoError {
        TodoError::InvalidTransition {
            event,
            from: self.state,
            reason,
        }
    }
}

#[cfg(test)]
mod tests {
    use jiff::ToSpan;

    use super::*;

    fn now() -> Timestamp {
        "2026-03-11T15:30:45Z".parse().unwrap()
    }

    fn days_from_now(days: i64) -> Timestamp {
        now().checked_add((days * 24).hours()).unwrap()
    }

    fn todo(state: TodoState) -> Todo {
        Todo {
            id: 1,
            context_id: 1,
            project_id: None,
            description: "Call Bill Gates".into(),
            notes: None,
            state,
            starred: false,
            due: None,
            show_from: (state == TodoState::Deferred).then(|| days_from_now(7)),
            completed_at: (state == TodoState::Completed).then(|| days_from_now(-1)),
            recurring_todo_id: None,
            created_at: days_from_now(-7),
            updated_at: days_from_now(-7),
        }
    }

    // Ports of test/models/todo_test.rb, state-machine section.

    #[test]
    fn toggle_completion() {
        let mut t = todo(TodoState::Active);
        t.toggle_completion(now(), false).unwrap();
        assert_eq!(t.state, TodoState::Completed);
        assert_eq!(t.completed_at, Some(now()));
        t.toggle_completion(now(), false).unwrap();
        assert_eq!(t.state, TodoState::Active);
    }

    #[test]
    fn completed_at_cleared_after_toggle_to_active() {
        let mut t = todo(TodoState::Completed);
        assert!(t.completed_at.is_some());
        t.toggle_completion(now(), false).unwrap();
        assert_eq!(t.state, TodoState::Active);
        assert_eq!(t.completed_at, None);
    }

    #[test]
    fn defer_an_existing_todo() {
        let mut t = todo(TodoState::Active);
        t.set_show_from(Some(days_from_now(7)), now(), &UserClock::utc())
            .unwrap();
        assert_eq!(t.state, TodoState::Deferred);
    }

    #[test]
    fn show_from_must_be_a_date_in_the_future() {
        let mut t = todo(TodoState::Active);
        let err = t
            .set_show_from(Some(days_from_now(-7)), now(), &UserClock::utc())
            .unwrap_err();
        assert_eq!(err, TodoError::ShowFromInPast);
        assert_eq!(err.to_string(), "show from must be a date in the future");
        assert_eq!(t.show_from, None);
        assert_eq!(t.state, TodoState::Active);
    }

    #[test]
    fn show_from_today_does_not_defer() {
        let mut t = todo(TodoState::Active);
        let this_morning: Timestamp = "2026-03-11T00:00:00Z".parse().unwrap();
        t.set_show_from(Some(this_morning), now(), &UserClock::utc())
            .unwrap();
        assert_eq!(t.state, TodoState::Active);
        assert_eq!(t.show_from, Some(this_morning));
    }

    #[test]
    fn toggle_completion_with_show_from_in_future() {
        let mut t = todo(TodoState::Active);
        t.set_show_from(Some(days_from_now(7)), now(), &UserClock::utc())
            .unwrap();
        assert_eq!(t.state, TodoState::Deferred);
        t.toggle_completion(now(), false).unwrap();
        assert_eq!(t.state, TodoState::Completed);
        assert_eq!(t.show_from, None, "leaving deferred clears show_from");
    }

    #[test]
    fn toggle_completion_with_show_from_in_past() {
        // Rails writes the stale date with update_attribute, bypassing validation.
        let mut t = todo(TodoState::Active);
        t.show_from = Some(days_from_now(-7));
        t.toggle_completion(now(), false).unwrap();
        assert_eq!(t.state, TodoState::Completed);
    }

    #[test]
    fn activate_also_clears_show_from() {
        for show_from in [days_from_now(7), days_from_now(-7)] {
            let mut t = todo(TodoState::Deferred);
            t.show_from = Some(show_from);
            t.activate(now(), false).unwrap();
            assert_eq!(t.state, TodoState::Active);
            assert_eq!(t.show_from, None);
        }
    }

    #[test]
    fn clearing_show_from_activates_todo() {
        let mut t = todo(TodoState::Deferred);
        t.set_show_from(None, now(), &UserClock::utc()).unwrap();
        assert_eq!(t.state, TodoState::Active);
        assert_eq!(t.show_from, None);
    }

    #[test]
    fn initial_state_defaults_to_active() {
        assert_eq!(
            initial_state(None, now(), &UserClock::utc()),
            TodoState::Active
        );
    }

    #[test]
    fn initial_state_is_deferred_when_show_from_in_future() {
        let state = initial_state(Some(days_from_now(7)), now(), &UserClock::utc());
        assert_eq!(state, TodoState::Deferred);
    }

    #[test]
    fn initial_state_uses_the_users_calendar_day() {
        // 23:30 UTC on the 11th is already the 12th in Amsterdam, so a
        // show-from of the 12th (Amsterdam midnight) is "today" there.
        let late: Timestamp = "2026-03-11T23:30:00Z".parse().unwrap();
        let amsterdam = UserClock::from_zone_name("Europe/Amsterdam").unwrap();
        let show_from = amsterdam.start_of_day(jiff::civil::date(2026, 3, 12));
        assert_eq!(
            initial_state(Some(show_from), late, &amsterdam),
            TodoState::Active
        );
        let next_day = amsterdam.start_of_day(jiff::civil::date(2026, 3, 13));
        assert_eq!(
            initial_state(Some(next_day), late, &amsterdam),
            TodoState::Deferred
        );
    }

    // The rest of the transition table.

    #[test]
    fn block_from_active_and_deferred() {
        let mut t = todo(TodoState::Active);
        t.block(now()).unwrap();
        assert_eq!(t.state, TodoState::Pending);

        let mut t = todo(TodoState::Deferred);
        t.block(now()).unwrap();
        assert_eq!(t.state, TodoState::Pending);
        assert_eq!(t.show_from, None, "leaving deferred clears show_from");
    }

    #[test]
    fn pending_todo_cannot_activate_while_blocked() {
        let mut t = todo(TodoState::Pending);
        let err = t.activate(now(), true).unwrap_err();
        assert!(matches!(
            err,
            TodoError::InvalidTransition {
                event: TodoEvent::Activate,
                from: TodoState::Pending,
                ..
            }
        ));
        assert_eq!(t.state, TodoState::Pending);
    }

    #[test]
    fn pending_todo_activates_when_unblocked() {
        let mut t = todo(TodoState::Pending);
        t.activate(now(), false).unwrap();
        assert_eq!(t.state, TodoState::Active);
    }

    #[test]
    fn pending_todo_with_future_show_from_returns_to_the_tickler() {
        let mut t = todo(TodoState::Pending);
        t.show_from = Some(days_from_now(3));
        t.activate(now(), false).unwrap();
        assert_eq!(t.state, TodoState::Deferred);
        assert_eq!(t.show_from, Some(days_from_now(3)));
    }

    #[test]
    fn pending_todo_with_past_show_from_becomes_active() {
        let mut t = todo(TodoState::Pending);
        t.show_from = Some(days_from_now(-3));
        t.activate(now(), false).unwrap();
        assert_eq!(t.state, TodoState::Active);
    }

    #[test]
    fn reopening_a_completed_todo_with_open_predecessors_makes_it_pending() {
        let mut t = todo(TodoState::Completed);
        t.activate(now(), true).unwrap();
        assert_eq!(t.state, TodoState::Pending);
        assert_eq!(t.completed_at, None);
    }

    #[test]
    fn invalid_transitions_are_rejected_and_change_nothing() {
        let mut t = todo(TodoState::Active);
        assert!(t.activate(now(), false).is_err());
        let mut t = todo(TodoState::Completed);
        let before = t.clone();
        assert!(t.complete(now()).is_err());
        assert!(t.block(now()).is_err());
        assert!(t.defer(now()).is_err());
        assert_eq!(t, before);
        let mut t = todo(TodoState::Pending);
        assert!(t.block(now()).is_err());
        assert!(t.defer(now()).is_err());
    }

    #[test]
    fn defer_needs_a_show_from_date() {
        let mut t = todo(TodoState::Active);
        assert_eq!(
            t.defer(now()).unwrap_err(),
            TodoError::DeferredWithoutShowFrom
        );
    }

    // Validation ports.

    #[test]
    fn validate_presence_of_description() {
        assert_eq!(
            validate_text("", None).unwrap_err(),
            TodoError::DescriptionBlank
        );
        assert_eq!(
            validate_text("   ", None).unwrap_err(),
            TodoError::DescriptionBlank
        );
    }

    #[test]
    fn validate_length_of_description() {
        let ok = "x".repeat(MAX_DESCRIPTION_LENGTH);
        assert!(validate_text(&ok, None).is_ok());
        let too_long = "x".repeat(MAX_DESCRIPTION_LENGTH + 1);
        let err = validate_text(&too_long, None).unwrap_err();
        assert_eq!(
            err.to_string(),
            "description is too long (maximum is 300 characters)"
        );
    }

    #[test]
    fn validate_length_of_notes() {
        let too_long = "x".repeat(MAX_NOTES_LENGTH + 1);
        let err = validate_text("ok", Some(&too_long)).unwrap_err();
        assert_eq!(
            err.to_string(),
            "notes is too long (maximum is 60000 characters)"
        );
    }

    #[test]
    fn lengths_count_characters_not_bytes() {
        let description = "é".repeat(MAX_DESCRIPTION_LENGTH);
        assert!(validate_text(&description, None).is_ok());
    }
}
