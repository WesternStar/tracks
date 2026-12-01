//! What the tray and desktop notifications say.

use jiff::Timestamp;
use jiff::civil::Date;
use tracks_store::{Result, Store};

/// A desktop notification.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notice {
    pub title: String,
    pub body: String,
}

/// What is due, for the tray and the daily notification.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Due {
    /// The day this was worked out for, in the user's time zone.
    pub day: Date,
    /// Descriptions of open todos due today or overdue, soonest first.
    pub todos: Vec<String>,
}

pub fn due(store: &Store, now: Timestamp) -> Result<Due> {
    let day = store.clock()?.date(now);
    let todos = store
        .calendar(now)?
        .due_today
        .into_iter()
        .map(|todo| todo.description)
        .collect();
    Ok(Due { day, todos })
}

fn count(n: usize, one: &str, many: &str) -> String {
    if n == 1 {
        format!("1 {one}")
    } else {
        format!("{n} {many}")
    }
}

impl Due {
    /// The tray's tooltip.
    pub fn tooltip(&self) -> String {
        match self.todos.len() {
            0 => "Tracks: nothing due today".to_owned(),
            n => format!("Tracks: {} due today or overdue", count(n, "todo", "todos")),
        }
    }

    /// The notification for the day, or none when nothing is due.
    pub fn notice(&self) -> Option<Notice> {
        const LISTED: usize = 5;
        if self.todos.is_empty() {
            return None;
        }
        let mut lines: Vec<String> = self.todos.iter().take(LISTED).cloned().collect();
        if self.todos.len() > LISTED {
            lines.push(format!("and {} more", self.todos.len() - LISTED));
        }
        Some(Notice {
            title: format!(
                "{} due today or overdue",
                count(self.todos.len(), "todo", "todos")
            ),
            body: lines.join("\n"),
        })
    }
}

/// The notification for deferred todos that have just come back.
pub fn returned(descriptions: &[String]) -> Option<Notice> {
    if descriptions.is_empty() {
        return None;
    }
    Some(Notice {
        title: format!(
            "{} back from the tickler",
            count(descriptions.len(), "todo is", "todos are")
        ),
        body: descriptions.join("\n"),
    })
}
