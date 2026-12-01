//! Editing existing rows and reordering lists. These are the operations the
//! UI's edit forms and ordering controls call.

use jiff::Timestamp;
use jiff::civil::Date;
use rusqlite::{Connection, params};
use tracks_core::tags::parse_tag_list;
use tracks_core::todo::validate_text;
use tracks_core::{Context, Project, ProjectState, Todo, context, project};

use crate::contexts::save_context;
use crate::prefs::load_clock;
use crate::projects::save_project;
use crate::rows::{load_context, load_project, load_todo};
use crate::tags::{Tagged, replace_tags};
use crate::todos::save_todo;
use crate::{Result, Store, StoreError};

/// The editable fields of a todo, as the edit form holds them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TodoEdit {
    pub description: String,
    pub notes: Option<String>,
    pub context_id: i64,
    pub project_id: Option<i64>,
    /// Calendar dates in the user's time zone.
    pub due: Option<Date>,
    pub show_from: Option<Date>,
    /// Comma-separated; replaces the todo's tags.
    pub tags: String,
}

/// The editable fields of a project.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProjectEdit {
    pub name: String,
    pub description: Option<String>,
    pub default_context_id: Option<i64>,
    pub default_tags: Option<String>,
}

/// Number the rows of `table` 1, 2, 3... with `ids` first in the order given
/// and every other matching row after them in its existing order.
fn reorder(
    conn: &Connection,
    table: &'static str,
    kind: &'static str,
    scope: &str,
    ids: &[i64],
) -> Result<()> {
    let mut stmt = conn.prepare(&format!(
        "SELECT id FROM {table} WHERE {scope} ORDER BY position, id"
    ))?;
    let existing: Vec<i64> = stmt
        .query_map([], |row| row.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    let mut order: Vec<i64> = Vec::with_capacity(existing.len());
    for &id in ids {
        if !existing.contains(&id) {
            return Err(StoreError::NotFound { kind, id });
        }
        if !order.contains(&id) {
            order.push(id);
        }
    }
    for id in existing {
        if !order.contains(&id) {
            order.push(id);
        }
    }
    let mut update = conn.prepare(&format!("UPDATE {table} SET position = ?2 WHERE id = ?1"))?;
    for (index, id) in order.iter().enumerate() {
        update.execute(params![id, index as i64 + 1])?;
    }
    Ok(())
}

impl Store {
    /// Apply an edit form to a todo.
    ///
    /// A changed show-from date moves the todo in or out of the tickler as
    /// [`Store::set_show_from`] does. A completed todo ignores `show_from`.
    pub fn update_todo(&mut self, id: i64, edit: TodoEdit, now: Timestamp) -> Result<Todo> {
        let tx = self.conn.transaction()?;
        let clock = load_clock(&tx)?;
        let mut todo = load_todo(&tx, id)?;
        validate_text(&edit.description, edit.notes.as_deref())?;
        load_context(&tx, edit.context_id)?;
        if let Some(project_id) = edit.project_id {
            load_project(&tx, project_id)?;
        }

        todo.description = edit.description.trim().to_owned();
        todo.notes = edit.notes.filter(|notes| !notes.trim().is_empty());
        todo.context_id = edit.context_id;
        todo.project_id = edit.project_id;
        todo.due = edit.due.map(|day| clock.start_of_day(day));
        let current = todo.show_from.map(|at| clock.date(at));
        if !todo.is_completed() && edit.show_from != current {
            let show_from = edit.show_from.map(|day| clock.start_of_day(day));
            todo.set_show_from(show_from, now, &clock)?;
        }
        todo.updated_at = now;
        save_todo(&tx, &todo)?;
        replace_tags(&tx, Tagged::Todo, id, &parse_tag_list(&edit.tags), now)?;
        crate::tags::delete_unused_tags(&tx)?;

        let todo = load_todo(&tx, id)?;
        tx.commit()?;
        Ok(todo)
    }

    /// Rename a context. Names are unique ignoring case.
    pub fn rename_context(&mut self, id: i64, name: &str, now: Timestamp) -> Result<Context> {
        let name = name.trim();
        context::validate_name(name)?;
        let mut context = load_context(&self.conn, id)?;
        if self
            .context_by_name(name)?
            .is_some_and(|other| other.id != id)
        {
            return Err(StoreError::NameTaken {
                kind: "context",
                name: name.to_owned(),
            });
        }
        context.name = name.to_owned();
        context.updated_at = now;
        save_context(&self.conn, &context)?;
        load_context(&self.conn, id)
    }

    /// Apply an edit form to a project. Names are unique.
    pub fn update_project(
        &mut self,
        id: i64,
        edit: ProjectEdit,
        now: Timestamp,
    ) -> Result<Project> {
        let name = project::normalize_name(&edit.name);
        project::validate_name(&name)?;
        let mut project = load_project(&self.conn, id)?;
        if self
            .project_by_name(&name)?
            .is_some_and(|other| other.id != id)
        {
            return Err(StoreError::NameTaken {
                kind: "project",
                name,
            });
        }
        if let Some(context_id) = edit.default_context_id {
            load_context(&self.conn, context_id)?;
        }
        let filled = |text: Option<String>| text.filter(|t| !t.trim().is_empty());
        project.name = name;
        project.description = filled(edit.description);
        project.default_context_id = edit.default_context_id;
        project.default_tags = filled(edit.default_tags);
        project.updated_at = now;
        save_project(&self.conn, &project)?;
        load_project(&self.conn, id)
    }

    /// Put contexts in the order given. Contexts left out keep their relative
    /// order after the listed ones.
    pub fn reorder_contexts(&mut self, ids: &[i64]) -> Result<()> {
        let tx = self.conn.transaction()?;
        reorder(&tx, "contexts", "context", "1", ids)?;
        tx.commit()?;
        Ok(())
    }

    /// Put the projects of one state in the order given. Projects of that
    /// state left out keep their relative order after the listed ones.
    pub fn reorder_projects(&mut self, state: ProjectState, ids: &[i64]) -> Result<()> {
        let tx = self.conn.transaction()?;
        let scope = format!("state = '{}'", state.as_str());
        reorder(&tx, "projects", "project", &scope, ids)?;
        tx.commit()?;
        Ok(())
    }

    /// Sort the projects of one state by name, ignoring case.
    pub fn alphabetize_projects(&mut self, state: ProjectState) -> Result<()> {
        let mut projects: Vec<Project> = self
            .projects()?
            .into_iter()
            .filter(|project| project.state == state)
            .collect();
        projects.sort_by_key(|project| project.name.to_lowercase());
        let ids: Vec<i64> = projects.iter().map(|project| project.id).collect();
        self.reorder_projects(state, &ids)
    }
}
