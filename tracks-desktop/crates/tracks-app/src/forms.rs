//! What the forms do when submitted. Plain functions over the store, so they
//! are tested without a window.
//!
//! Context and project fields are free text, as in the Rails app: a name that
//! does not exist yet is created.

use anyhow::{Context as _, Result, bail};
use jiff::Timestamp;
use jiff::civil::Date;
use tracks_core::todo::{TodoError, validate_text};
use tracks_core::{Project, Todo, context, project};
use tracks_store::{NewProject, NewTodo, ProjectEdit, Store, TodoEdit};

use crate::view::TodoRow;

/// The todo form's fields as typed. Dates are `YYYY-MM-DD` or empty, which is
/// what a date input produces.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TodoForm {
    pub description: String,
    pub notes: String,
    pub context: String,
    pub project: String,
    pub tags: String,
    pub due: String,
    pub show_from: String,
}

impl TodoForm {
    pub fn for_new(context: Option<String>, project: Option<String>) -> Self {
        Self {
            context: context.unwrap_or_default(),
            project: project.unwrap_or_default(),
            ..Self::default()
        }
    }

    pub fn from_row(row: &TodoRow) -> Self {
        let date = |date: Option<Date>| date.map(|d| d.to_string()).unwrap_or_default();
        Self {
            description: row.description.clone(),
            notes: row.notes.clone().unwrap_or_default(),
            context: row.context_name.clone(),
            project: row.project_name.clone().unwrap_or_default(),
            tags: row.tags.join(", "),
            due: date(row.due),
            show_from: date(row.show_from),
        }
    }

    /// Whether anything is filled in beyond the first line of the form.
    pub fn has_details(&self) -> bool {
        [&self.notes, &self.tags, &self.due, &self.show_from]
            .iter()
            .any(|field| !field.trim().is_empty())
    }

    /// The form after a successful add: context and project stay, ready for
    /// the next todo.
    pub fn cleared(&self) -> Self {
        Self::for_new(Some(self.context.clone()), Some(self.project.clone()))
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProjectForm {
    pub name: String,
    pub description: String,
    pub default_context: String,
    pub default_tags: String,
}

impl ProjectForm {
    pub fn from_project(store: &Store, project: &Project) -> Self {
        let default_context = project
            .default_context_id
            .and_then(|id| store.context(id).ok())
            .map(|context| context.name)
            .unwrap_or_default();
        Self {
            name: project.name.clone(),
            description: project.description.clone().unwrap_or_default(),
            default_context,
            default_tags: project.default_tags.clone().unwrap_or_default(),
        }
    }
}

pub(crate) fn filled(text: &str) -> Option<String> {
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_owned())
}

pub(crate) fn parse_date(label: &str, text: &str) -> Result<Option<Date>> {
    match filled(text) {
        None => Ok(None),
        Some(text) => text
            .parse()
            .map(Some)
            .with_context(|| format!("{label} is not a date: {text:?}")),
    }
}

/// The project named in the form: found, created, or none when left blank.
pub(crate) fn resolve_project(
    store: &mut Store,
    name: &str,
    now: Timestamp,
) -> Result<Option<Project>> {
    let Some(name) = filled(name) else {
        return Ok(None);
    };
    if let Some(found) = store.project_by_name(&name)? {
        return Ok(Some(found));
    }
    Ok(Some(store.create_project(NewProject::named(name), now)?))
}

/// The context named in the form: found or created. Left blank, it falls back
/// to the project's default context.
pub(crate) fn resolve_context(
    store: &mut Store,
    name: &str,
    project: Option<&Project>,
    now: Timestamp,
) -> Result<i64> {
    let Some(name) = filled(name) else {
        return project
            .and_then(|project| project.default_context_id)
            .context("a todo needs a context");
    };
    if let Some(found) = store.context_by_name(&name)? {
        return Ok(found.id);
    }
    Ok(store.create_context(&name, now)?.id)
}

/// Check everything that can be checked before a context or project is
/// created, so a rejected form leaves nothing behind.
fn check_todo_form(form: &TodoForm) -> Result<(Option<Date>, Option<Date>)> {
    validate_text(&form.description, filled(&form.notes).as_deref())?;
    if let Some(name) = filled(&form.context) {
        context::validate_name(&name)?;
    }
    if let Some(name) = filled(&form.project) {
        project::validate_name(&project::normalize_name(&name))?;
    }
    Ok((
        parse_date("due", &form.due)?,
        parse_date("show from", &form.show_from)?,
    ))
}

pub fn add_todo(store: &mut Store, form: &TodoForm, now: Timestamp) -> Result<Todo> {
    let (due, show_from) = check_todo_form(form)?;
    if show_from.is_some_and(|day| day < store.clock().map(|c| c.date(now)).unwrap_or(day)) {
        bail!(TodoError::ShowFromInPast);
    }
    let project = resolve_project(store, &form.project, now)?;
    let context_id = resolve_context(store, &form.context, project.as_ref(), now)?;
    let new = NewTodo {
        description: form.description.trim().to_owned(),
        notes: filled(&form.notes),
        context_id: Some(context_id),
        project_id: project.map(|project| project.id),
        due,
        show_from,
        // Left blank, the project's default tags apply.
        tags: filled(&form.tags),
        starred: false,
    };
    Ok(store.create_todo(new, now)?)
}

pub fn save_todo(store: &mut Store, id: i64, form: &TodoForm, now: Timestamp) -> Result<Todo> {
    let (due, show_from) = check_todo_form(form)?;
    let clock = store.clock()?;
    let current = store.todo(id)?;
    let unchanged = current.show_from.map(|at| clock.date(at)) == show_from;
    if !unchanged && !current.is_completed() && show_from.is_some_and(|d| d < clock.date(now)) {
        bail!(TodoError::ShowFromInPast);
    }
    let project = resolve_project(store, &form.project, now)?;
    let context_id = resolve_context(store, &form.context, project.as_ref(), now)?;
    let edit = TodoEdit {
        description: form.description.clone(),
        notes: filled(&form.notes),
        context_id,
        project_id: project.map(|project| project.id),
        due,
        show_from,
        tags: form.tags.clone(),
    };
    Ok(store.update_todo(id, edit, now)?)
}

fn resolve_default_context(store: &mut Store, name: &str, now: Timestamp) -> Result<Option<i64>> {
    match filled(name) {
        None => Ok(None),
        Some(name) => {
            context::validate_name(&name)?;
            resolve_context(store, &name, None, now).map(Some)
        }
    }
}

pub fn add_project(store: &mut Store, form: &ProjectForm, now: Timestamp) -> Result<Project> {
    let name = project::normalize_name(&form.name);
    project::validate_name(&name)?;
    if store.project_by_name(&name)?.is_some() {
        bail!("a project named {name:?} already exists");
    }
    let default_context_id = resolve_default_context(store, &form.default_context, now)?;
    let new = NewProject {
        name,
        description: filled(&form.description),
        default_context_id,
        default_tags: filled(&form.default_tags),
    };
    Ok(store.create_project(new, now)?)
}

pub fn save_project(
    store: &mut Store,
    id: i64,
    form: &ProjectForm,
    now: Timestamp,
) -> Result<Project> {
    let name = project::normalize_name(&form.name);
    project::validate_name(&name)?;
    if store
        .project_by_name(&name)?
        .is_some_and(|other| other.id != id)
    {
        bail!("a project named {name:?} already exists");
    }
    let default_context_id = resolve_default_context(store, &form.default_context, now)?;
    let edit = ProjectEdit {
        name,
        description: filled(&form.description),
        default_context_id,
        default_tags: filled(&form.default_tags),
    };
    Ok(store.update_project(id, edit, now)?)
}

/// The order of a list after moving `id` one place up or down among `peers`,
/// the rows shown in the same section. `all` is the whole list in its current
/// order. At the end of its section the row stays where it is.
pub fn moved(all: &[i64], peers: &[i64], id: i64, up: bool) -> Vec<i64> {
    let mut order = all.to_vec();
    let Some(at) = peers.iter().position(|peer| *peer == id) else {
        return order;
    };
    let neighbour = if up { at.checked_sub(1) } else { Some(at + 1) };
    let Some(other) = neighbour.and_then(|index| peers.get(index)) else {
        return order;
    };
    let from = order.iter().position(|x| *x == id);
    let to = order.iter().position(|x| x == other);
    if let (Some(from), Some(to)) = (from, to) {
        order.swap(from, to);
    }
    order
}

/// The order of a list after dragging `id` onto `target`: the dragged row
/// takes the target's place and the rows between shift along. Both must be in
/// `peers`, the rows of one section; otherwise nothing moves.
pub fn dropped(all: &[i64], peers: &[i64], id: i64, target: i64) -> Vec<i64> {
    let mut order = all.to_vec();
    if id == target || !peers.contains(&id) || !peers.contains(&target) {
        return order;
    }
    let from = order.iter().position(|x| *x == id);
    let to = order.iter().position(|x| *x == target);
    if let (Some(from), Some(to)) = (from, to) {
        let moved = order.remove(from);
        order.insert(to, moved);
    }
    order
}
