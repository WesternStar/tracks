//! Staleness: how long an undated todo has been sitting. Port of
//! `lib/staleness.rb`.

use jiff::Timestamp;

use crate::model::Todo;

const SECONDS_PER_DAY: i64 = 86_400;

/// Whole days since the todo was created, or 0 if it cannot be stale: it has a
/// due date, is completed, or is dated in the future.
pub fn days_stale(todo: &Todo, now: Timestamp) -> i64 {
    if todo.due.is_some() || todo.is_completed() || todo.created_at > now {
        return 0;
    }
    (now.as_second() - todo.created_at.as_second()) / SECONDS_PER_DAY
}

/// How stale a todo looks, for colouring. The thresholds are the Rails ones:
/// one, two and three times the user's `staleness_starts` preference.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum StaleLevel {
    Fresh,
    Stale1,
    Stale2,
    Stale3,
}

pub fn stale_level(days_stale: i64, staleness_starts: i64) -> StaleLevel {
    if days_stale < staleness_starts {
        StaleLevel::Fresh
    } else if days_stale < staleness_starts * 2 {
        StaleLevel::Stale1
    } else if days_stale < staleness_starts * 3 {
        StaleLevel::Stale2
    } else {
        StaleLevel::Stale3
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::TodoState;

    fn ts(text: &str) -> Timestamp {
        text.parse().unwrap()
    }

    fn now() -> Timestamp {
        ts("2013-02-28T00:00:00Z")
    }

    fn task(due: Option<Timestamp>, completed: bool, created_at: Timestamp) -> Todo {
        Todo {
            id: 1,
            context_id: 1,
            project_id: None,
            description: "task".into(),
            notes: None,
            state: if completed {
                TodoState::Completed
            } else {
                TodoState::Active
            },
            starred: false,
            due,
            show_from: None,
            completed_at: completed.then(now),
            recurring_todo_id: None,
            created_at,
            updated_at: created_at,
        }
    }

    // Ports of test/models/staleness_test.rb.

    #[test]
    fn item_with_due_date_is_not_stale_ever() {
        let todo = task(Some(now()), false, ts("2013-02-20T00:00:00Z"));
        assert_eq!(days_stale(&todo, now()), 0);
    }

    #[test]
    fn complete_item_is_not_stale() {
        let todo = task(None, true, ts("2013-02-12T00:00:00Z"));
        assert_eq!(days_stale(&todo, now()), 0);
    }

    #[test]
    fn created_at_after_current_time_is_not_stale() {
        let todo = task(None, false, ts("2013-03-01T00:00:00Z"));
        assert_eq!(days_stale(&todo, now()), 0);
    }

    #[test]
    fn young_item_is_not_stale() {
        let todo = task(None, false, now());
        assert_eq!(days_stale(&todo, now()), 0);
    }

    #[test]
    fn todo_staleness_calculation() {
        let todo = task(None, false, ts("2013-02-20T00:00:00Z"));
        assert_eq!(days_stale(&todo, now()), 8);
    }

    #[test]
    fn levels_step_at_multiples_of_the_preference() {
        assert_eq!(stale_level(6, 7), StaleLevel::Fresh);
        assert_eq!(stale_level(7, 7), StaleLevel::Stale1);
        assert_eq!(stale_level(14, 7), StaleLevel::Stale2);
        assert_eq!(stale_level(21, 7), StaleLevel::Stale3);
        // Rails quirk: a preference of 0 makes every todo look as stale as possible.
        assert_eq!(stale_level(0, 0), StaleLevel::Stale3);
    }
}
