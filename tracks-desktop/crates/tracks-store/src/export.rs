//! Exports: todos and notes as CSV, open todos as an iCalendar file.
//!
//! The CSV columns follow the Rails exports (`DataController#csv_actions` and
//! `#csv_notes`) without the "User ID" column, which has no meaning in a
//! single-user app, and with a "Starred" column, since starring is no longer a
//! tag. Dates are written in the user's time zone as `YYYY-MM-DD HH:MM:SS`.

use std::io::Write;

use jiff::Timestamp;
use tracks_core::{Todo, UserClock};

use crate::prefs::load_clock;
use crate::queries::{TodoFilter, find_todos};
use crate::rows::{TODO_COLUMNS, query_todos};
use crate::tags::{Tagged, tag_names};
use crate::{Result, Store, StoreError};

fn export_error(err: impl ToString) -> StoreError {
    StoreError::Export(err.to_string())
}

fn local_text(at: Timestamp, clock: &UserClock) -> String {
    clock.local(at).strftime("%Y-%m-%d %H:%M:%S").to_string()
}

fn optional_local_text(at: Option<Timestamp>, clock: &UserClock) -> String {
    at.map(|at| local_text(at, clock)).unwrap_or_default()
}

impl Store {
    /// Write every todo as CSV, oldest first.
    pub fn export_todos_csv(&self, out: impl Write) -> Result<()> {
        let clock = load_clock(&self.conn)?;
        let mut csv = csv::Writer::from_writer(out);
        csv.write_record([
            "id",
            "Context",
            "Project",
            "Description",
            "Notes",
            "Tags",
            "Created at",
            "Due",
            "Completed at",
            "Show from",
            "state",
            "Starred",
        ])
        .map_err(export_error)?;

        let sql = format!("SELECT {TODO_COLUMNS} FROM todos ORDER BY todos.id");
        for todo in query_todos(&self.conn, &sql, [])? {
            let context = self.context(todo.context_id)?.name;
            let project = match todo.project_id {
                Some(id) => self.project(id)?.name,
                None => String::new(),
            };
            let tags = tag_names(&self.conn, Tagged::Todo, todo.id)?.join(", ");
            csv.write_record([
                todo.id.to_string(),
                context,
                project,
                todo.description.clone(),
                todo.notes.clone().unwrap_or_default(),
                tags,
                local_text(todo.created_at, &clock),
                optional_local_text(todo.due, &clock),
                optional_local_text(todo.completed_at, &clock),
                optional_local_text(todo.show_from, &clock),
                todo.state.to_string(),
                if todo.starred {
                    "yes".into()
                } else {
                    String::new()
                },
            ])
            .map_err(export_error)?;
        }
        csv.flush().map_err(export_error)
    }

    /// Write every project note as CSV, oldest first.
    pub fn export_notes_csv(&self, out: impl Write) -> Result<()> {
        let clock = load_clock(&self.conn)?;
        let mut csv = csv::Writer::from_writer(out);
        csv.write_record(["id", "Project", "Note", "Created at", "Updated at"])
            .map_err(export_error)?;
        let mut notes = self.notes()?;
        notes.reverse();
        for note in notes {
            csv.write_record([
                note.id.to_string(),
                self.project(note.project_id)?.name,
                note.body.clone(),
                local_text(note.created_at, &clock),
                local_text(note.updated_at, &clock),
            ])
            .map_err(export_error)?;
        }
        csv.flush().map_err(export_error)
    }

    /// Write the next actions (active, not hidden) as an iCalendar file of
    /// VTODO entries, for a calendar application to import or subscribe to.
    pub fn export_ical(&self, mut out: impl Write) -> Result<()> {
        let clock = load_clock(&self.conn)?;
        let mut lines: Vec<String> = vec![
            "BEGIN:VCALENDAR".into(),
            "VERSION:2.0".into(),
            "PRODID:-//Tracks Desktop//EN".into(),
            "CALSCALE:GREGORIAN".into(),
            "METHOD:PUBLISH".into(),
        ];
        for todo in find_todos(&self.conn, &TodoFilter::next_actions())? {
            let tags = tag_names(&self.conn, Tagged::Todo, todo.id)?;
            lines.extend(vtodo(&todo, &tags, &clock));
        }
        lines.push("END:VCALENDAR".into());

        for line in lines {
            out.write_all(fold(&line).as_bytes())
                .map_err(export_error)?;
            out.write_all(b"\r\n").map_err(export_error)?;
        }
        out.flush().map_err(export_error)
    }
}

fn vtodo(todo: &Todo, tags: &[String], clock: &UserClock) -> Vec<String> {
    let utc_stamp = |at: Timestamp| {
        UserClock::utc()
            .local(at)
            .strftime("%Y%m%dT%H%M%SZ")
            .to_string()
    };
    let local_date = |at: Timestamp| clock.date(at).strftime("%Y%m%d").to_string();
    let mut lines = vec![
        "BEGIN:VTODO".to_owned(),
        format!("UID:todo-{}@tracks-desktop", todo.id),
        format!("DTSTAMP:{}", utc_stamp(todo.created_at)),
        format!("DTSTART;VALUE=DATE:{}", local_date(todo.created_at)),
        format!("SUMMARY:{}", escape(&todo.description)),
    ];
    if let Some(notes) = todo.notes.as_deref().filter(|notes| !notes.is_empty()) {
        lines.push(format!("DESCRIPTION:{}", escape(notes)));
    }
    if let Some(due) = todo.due {
        lines.push(format!("DUE;VALUE=DATE:{}", local_date(due)));
    }
    if !tags.is_empty() {
        let escaped: Vec<String> = tags.iter().map(|tag| escape(tag)).collect();
        lines.push(format!("CATEGORIES:{}", escaped.join(",")));
    }
    lines.push("STATUS:NEEDS-ACTION".to_owned());
    lines.push("END:VTODO".to_owned());
    lines
}

/// Escape text for an iCalendar TEXT value (RFC 5545, section 3.3.11).
fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            ';' => out.push_str("\\;"),
            ',' => out.push_str("\\,"),
            '\n' => out.push_str("\\n"),
            '\r' => {}
            other => out.push(other),
        }
    }
    out
}

/// Fold a content line so no physical line exceeds 75 octets (RFC 5545,
/// section 3.1). Continuation lines start with a space. Never splits a
/// character.
fn fold(line: &str) -> String {
    const LIMIT: usize = 75;
    let mut out = String::with_capacity(line.len() + line.len() / LIMIT * 3);
    let mut width = 0;
    for c in line.chars() {
        if width + c.len_utf8() > LIMIT {
            out.push_str("\r\n ");
            width = 1;
        }
        out.push(c);
        width += c.len_utf8();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escapes_ical_text() {
        assert_eq!(escape("a, b; c\\d\r\ne"), "a\\, b\\; c\\\\d\\ne");
    }

    #[test]
    fn folds_long_lines_at_75_octets() {
        let line = format!("SUMMARY:{}", "x".repeat(200));
        let folded = fold(&line);
        let parts: Vec<&str> = folded.split("\r\n").collect();
        assert!(parts.iter().all(|part| part.len() <= 75));
        assert!(parts[1..].iter().all(|part| part.starts_with(' ')));
        let unfolded: String = folded.replace("\r\n ", "");
        assert_eq!(unfolded, line);
        assert_eq!(fold("SHORT"), "SHORT");
    }

    #[test]
    fn folding_never_splits_a_character() {
        let line = "é".repeat(100); // two octets each
        let folded = fold(&line);
        assert!(folded.split("\r\n").all(|part| part.len() <= 75));
        assert_eq!(folded.replace("\r\n ", ""), line);
    }
}
