//! Project state machine, validation and status. Port of
//! `app/models/project.rb`.
//!
//! ```text
//! activate  active | hidden | completed -> active
//! hide      active | completed          -> hidden
//! complete  active | hidden             -> completed
//! ```
//!
//! Entering `completed` stamps `completed_at`; leaving it clears the stamp.

use jiff::{Timestamp, ToSpan};

use crate::clock::UserClock;
use crate::model::Project;
use crate::state::ProjectState;

pub const MAX_NAME_LENGTH: usize = 255;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ProjectError {
    #[error("cannot move a project from {from} to {to}")]
    InvalidTransition {
        from: ProjectState,
        to: ProjectState,
    },
    #[error("project must have a name")]
    NameBlank,
    #[error("project name must be less than 256 characters")]
    NameTooLong,
}

/// Collapse runs of whitespace to one space and trim the ends, as Rails does
/// when a project name is assigned.
pub fn normalize_name(name: &str) -> String {
    name.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Validate an already normalised name.
pub fn validate_name(name: &str) -> Result<(), ProjectError> {
    if name.is_empty() {
        return Err(ProjectError::NameBlank);
    }
    if name.chars().count() > MAX_NAME_LENGTH {
        return Err(ProjectError::NameTooLong);
    }
    Ok(())
}

impl Project {
    pub fn activate(&mut self, now: Timestamp) -> Result<(), ProjectError> {
        self.enter(ProjectState::Active, now);
        Ok(())
    }

    pub fn hide(&mut self, now: Timestamp) -> Result<(), ProjectError> {
        match self.state {
            ProjectState::Active | ProjectState::Completed => {
                self.enter(ProjectState::Hidden, now);
                Ok(())
            }
            ProjectState::Hidden => Err(self.invalid(ProjectState::Hidden)),
        }
    }

    pub fn complete(&mut self, now: Timestamp) -> Result<(), ProjectError> {
        match self.state {
            ProjectState::Active | ProjectState::Hidden => {
                self.enter(ProjectState::Completed, now);
                Ok(())
            }
            ProjectState::Completed => Err(self.invalid(ProjectState::Completed)),
        }
    }

    /// Move to `target`, doing nothing if the project is already there.
    pub fn transition_to(
        &mut self,
        target: ProjectState,
        now: Timestamp,
    ) -> Result<(), ProjectError> {
        if self.state == target {
            return Ok(());
        }
        match target {
            ProjectState::Active => self.activate(now),
            ProjectState::Hidden => self.hide(now),
            ProjectState::Completed => self.complete(now),
        }
    }

    /// An active project is due for review when it has never been reviewed or
    /// was last reviewed more than `review_period_days` ago.
    pub fn needs_review(&self, now: Timestamp, review_period_days: u32, clock: &UserClock) -> bool {
        if self.state != ProjectState::Active {
            return false;
        }
        let Some(last_reviewed) = self.last_reviewed else {
            return true;
        };
        let cutoff = clock
            .local(now)
            .checked_sub(i64::from(review_period_days).days())
            .map(|local| clock.instant(local))
            .expect("a review period is a small number of days");
        last_reviewed < cutoff
    }

    /// Whole calendar days the project has existed, counting today as day 1.
    pub fn age_in_days(&self, now: Timestamp, clock: &UserClock) -> i64 {
        days_between(self.created_at, now, clock) + 1
    }

    /// Days from creation to completion, or the age if still open.
    pub fn running_time(&self, now: Timestamp, clock: &UserClock) -> i64 {
        match self.completed_at {
            Some(completed_at) => days_between(self.created_at, completed_at, clock) + 1,
            None => self.age_in_days(now, clock),
        }
    }

    fn enter(&mut self, target: ProjectState, now: Timestamp) {
        if self.state == ProjectState::Completed && target != ProjectState::Completed {
            self.completed_at = None;
        }
        if target == ProjectState::Completed && self.state != ProjectState::Completed {
            self.completed_at = Some(now);
        }
        self.state = target;
        self.updated_at = now;
    }

    fn invalid(&self, to: ProjectState) -> ProjectError {
        ProjectError::InvalidTransition {
            from: self.state,
            to,
        }
    }
}

fn days_between(from: Timestamp, to: Timestamp, clock: &UserClock) -> i64 {
    let span = clock
        .date(from)
        .until(clock.date(to))
        .expect("dates are in range");
    i64::from(span.get_days())
}

/// How many of a project's todos are in each of the states that decide whether
/// it is blocked or stalled.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct TodoCounts {
    /// Active todos. Rails counts only those not hidden by their context or
    /// project for "blocked", and all of them for "stalled"; both are kept.
    pub active_visible: u32,
    pub active: u32,
    pub deferred_or_pending: u32,
}

/// Blocked: an uncompleted project with deferred or pending todos but no next
/// action.
pub fn is_blocked(state: ProjectState, counts: TodoCounts) -> bool {
    state != ProjectState::Completed && counts.deferred_or_pending > 0 && counts.active_visible == 0
}

/// Stalled: an active project with nothing to do next and nothing waiting.
/// Mutually exclusive with blocked.
pub fn is_stalled(state: ProjectState, counts: TodoCounts) -> bool {
    state == ProjectState::Active && counts.deferred_or_pending == 0 && counts.active_visible == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn now() -> Timestamp {
        "2026-03-11T15:30:45Z".parse().unwrap()
    }

    fn days_ago(days: i64) -> Timestamp {
        now().checked_sub((days * 24).hours()).unwrap()
    }

    fn project() -> Project {
        Project {
            id: 1,
            name: "Build a working time machine".into(),
            description: None,
            position: 1,
            state: ProjectState::Active,
            default_context_id: Some(5),
            default_tags: None,
            completed_at: None,
            last_reviewed: None,
            created_at: days_ago(0),
            updated_at: days_ago(0),
        }
    }

    // Ports of test/models/project_test.rb.

    #[test]
    fn validate_presence_of_name() {
        let err = validate_name(&normalize_name("")).unwrap_err();
        assert_eq!(err.to_string(), "project must have a name");
    }

    #[test]
    fn validate_name_is_less_than_256() {
        assert!(validate_name(&"x".repeat(255)).is_ok());
        let err = validate_name(&"x".repeat(256)).unwrap_err();
        assert_eq!(
            err.to_string(),
            "project name must be less than 256 characters"
        );
    }

    #[test]
    fn name_removes_extra_spaces() {
        assert_eq!(
            normalize_name("These   Words    Have   Proximity        Issues   "),
            "These Words Have Proximity Issues"
        );
        assert_eq!(
            normalize_name("   a     time machine    needs lots   of      spaaaaaaace         "),
            "a time machine needs lots of spaaaaaaace"
        );
    }

    #[test]
    fn hide_project() {
        let mut p = project();
        p.hide(now()).unwrap();
        assert_eq!(p.state, ProjectState::Hidden);
    }

    #[test]
    fn activate_project() {
        let mut p = project();
        p.activate(now()).unwrap();
        assert_eq!(p.state, ProjectState::Active);
    }

    #[test]
    fn transition_to_another_state() {
        let mut p = project();
        p.transition_to(ProjectState::Hidden, now()).unwrap();
        assert_eq!(p.state, ProjectState::Hidden);
        p.transition_to(ProjectState::Completed, now()).unwrap();
        assert_eq!(p.state, ProjectState::Completed);
        p.transition_to(ProjectState::Active, now()).unwrap();
        assert_eq!(p.state, ProjectState::Active);
    }

    #[test]
    fn transition_to_same_state() {
        let mut p = project();
        p.transition_to(ProjectState::Active, now()).unwrap();
        assert_eq!(p.state, ProjectState::Active);
    }

    #[test]
    fn complete_project() {
        let mut p = project();
        assert_eq!(p.completed_at, None);
        p.complete(now()).unwrap();
        assert_eq!(p.state, ProjectState::Completed);
        assert_eq!(p.completed_at, Some(now()));
        p.activate(now()).unwrap();
        assert_eq!(
            p.completed_at, None,
            "leaving completed clears completed_at"
        );
    }

    #[test]
    fn invalid_transitions() {
        let mut p = project();
        p.hide(now()).unwrap();
        assert!(p.hide(now()).is_err());
        p.complete(now()).unwrap();
        assert!(p.complete(now()).is_err());
    }

    #[test]
    fn review_project() {
        let p = project();
        assert!(
            p.needs_review(now(), 14, &UserClock::utc()),
            "never reviewed"
        );
    }

    #[test]
    fn review_completed_projects() {
        let mut p = project();
        p.complete(now()).unwrap();
        assert!(!p.needs_review(now(), 14, &UserClock::utc()));
    }

    #[test]
    fn review_period() {
        let mut p = project();
        p.last_reviewed = Some(days_ago(13));
        assert!(!p.needs_review(now(), 14, &UserClock::utc()));
        p.last_reviewed = Some(days_ago(15));
        assert!(p.needs_review(now(), 14, &UserClock::utc()));
    }

    #[test]
    fn project_blocked() {
        let none = TodoCounts::default();
        let with_next_action = TodoCounts {
            active_visible: 2,
            active: 2,
            deferred_or_pending: 1,
        };
        let only_deferred = TodoCounts {
            active_visible: 0,
            active: 0,
            deferred_or_pending: 3,
        };
        assert!(!is_blocked(ProjectState::Active, with_next_action));
        assert!(
            !is_blocked(ProjectState::Completed, only_deferred),
            "completed is never blocked"
        );
        assert!(is_blocked(ProjectState::Active, only_deferred));
        assert!(is_blocked(ProjectState::Hidden, only_deferred));
        assert!(!is_blocked(ProjectState::Active, none));
    }

    #[test]
    fn project_stalled() {
        let none = TodoCounts::default();
        assert!(
            !is_stalled(ProjectState::Hidden, none),
            "hidden projects are not stalled"
        );
        assert!(
            !is_stalled(ProjectState::Completed, none),
            "completed projects are not stalled"
        );
        assert!(is_stalled(ProjectState::Active, none));
        let waiting = TodoCounts {
            active_visible: 0,
            active: 0,
            deferred_or_pending: 1,
        };
        assert!(
            !is_stalled(ProjectState::Active, waiting),
            "that is blocked, not stalled"
        );
    }

    #[test]
    fn age_in_days() {
        let mut p = project();
        assert_eq!(
            p.age_in_days(now(), &UserClock::utc()),
            1,
            "a new project is one day old"
        );
        p.created_at = days_ago(7);
        assert_eq!(p.age_in_days(now(), &UserClock::utc()), 8);
    }

    #[test]
    fn running_time() {
        let mut p = project();
        p.created_at = days_ago(7);
        assert_eq!(p.running_time(now(), &UserClock::utc()), 8);
        p.completed_at = Some(days_ago(4));
        assert_eq!(p.running_time(now(), &UserClock::utc()), 4);
    }
}
