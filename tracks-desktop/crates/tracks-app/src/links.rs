//! `tracks:` links, and handing them to a copy of the app that is already
//! running.
//!
//! A link names a screen or carries a todo to add:
//!
//! - `tracks:home`, `tracks:starred`, `tracks:tickler`, `tracks:projects`,
//!   `tracks:contexts`, `tracks:calendar`, `tracks:review`, `tracks:done`,
//!   `tracks:notes`, `tracks:recurring`, `tracks:stats`
//! - `tracks:project/NAME`, `tracks:context/NAME`, `tracks:tag/NAME`
//! - `tracks:search?q=WORDS`
//! - `tracks:add?description=...&context=...&project=...&tags=...&due=YYYY-MM-DD&show_from=YYYY-MM-DD&notes=...`
//! - `tracks:quick-add`
//!
//! `tracks://...` is read the same way. An `add` link fills in the add form
//! and leaves saving to the user: a link can come from anywhere, so it never
//! changes data by itself.

use std::fs::File;
use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result, bail};
use tracks_store::Store;

use crate::forms::TodoForm;
use crate::state::Route;

/// What a link asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Link {
    /// Bring the window forward, nothing else.
    Activate,
    Show(Route),
    Project(String),
    Context(String),
    /// Open the add form with these fields filled in.
    Add(TodoForm),
    /// Open the empty add form.
    QuickAdd,
}

fn decode(text: &str, plus_is_space: bool) -> Result<String> {
    let mut bytes = Vec::with_capacity(text.len());
    let mut rest = text.bytes();
    while let Some(byte) = rest.next() {
        match byte {
            b'%' => {
                let hex = [rest.next(), rest.next()];
                let value = match hex {
                    [Some(high), Some(low)] => std::str::from_utf8(&[high, low])
                        .ok()
                        .and_then(|pair| u8::from_str_radix(pair, 16).ok()),
                    _ => None,
                };
                bytes.push(value.with_context(|| format!("bad % escape in {text:?}"))?);
            }
            b'+' if plus_is_space => bytes.push(b' '),
            other => bytes.push(other),
        }
    }
    String::from_utf8(bytes).with_context(|| format!("{text:?} is not UTF-8 text"))
}

/// Read a link. Fails on anything that is not a `tracks:` link this version
/// understands.
pub fn parse(link: &str) -> Result<Link> {
    let link = link.trim();
    let Some(rest) = link
        .strip_prefix("tracks://")
        .or_else(|| link.strip_prefix("tracks:"))
    else {
        bail!("{link:?} is not a tracks: link");
    };
    let (path, query) = rest.split_once('?').unwrap_or((rest, ""));
    let path = path.trim_matches('/');
    let (head, tail) = path.split_once('/').unwrap_or((path, ""));
    let tail = decode(tail, false)?;
    let mut fields = Vec::new();
    for pair in query.split('&').filter(|pair| !pair.is_empty()) {
        let (name, value) = pair.split_once('=').unwrap_or((pair, ""));
        fields.push((decode(name, true)?, decode(value, true)?));
    }
    let field = |name: &str| {
        fields
            .iter()
            .find(|(known, _)| known == name)
            .map(|(_, value)| value.clone())
            .unwrap_or_default()
    };
    let named = |what: &str| {
        if tail.trim().is_empty() {
            bail!("the link names no {what}");
        }
        Ok(tail.trim().to_owned())
    };
    let screen = |route| {
        if !tail.is_empty() {
            bail!("{link:?} has more after the screen name than expected");
        }
        Ok(Link::Show(route))
    };
    match head {
        "" => Ok(Link::Activate),
        "home" => screen(Route::Home),
        "starred" => screen(Route::Starred),
        "tickler" => screen(Route::Tickler),
        "projects" => screen(Route::Projects),
        "contexts" => screen(Route::Contexts),
        "calendar" => screen(Route::Calendar),
        "review" => screen(Route::Review),
        "done" => screen(Route::Done),
        "notes" => screen(Route::Notes),
        "recurring" => screen(Route::Recurring),
        "stats" => screen(Route::Stats),
        "search" => screen(Route::Search(field("q").trim().to_owned())),
        "tag" => Ok(Link::Show(Route::Tag(named("tag")?))),
        "project" => Ok(Link::Project(named("project")?)),
        "context" => Ok(Link::Context(named("context")?)),
        "quick-add" => Ok(Link::QuickAdd),
        "add" => Ok(Link::Add(TodoForm {
            description: field("description"),
            notes: field("notes"),
            context: field("context"),
            project: field("project"),
            tags: field("tags"),
            due: field("due"),
            show_from: field("show_from"),
        })),
        other => bail!("this version does not know the link {other:?}"),
    }
}

/// What the app should do for a link.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    Activate,
    Go(Route),
    /// Show Home with the add form open, holding these fields.
    Draft(TodoForm),
}

/// Turn a link into an action, looking up any project or context it names.
pub fn resolve(store: &Store, link: Link) -> Result<Action> {
    Ok(match link {
        Link::Activate => Action::Activate,
        Link::Show(route) => Action::Go(route),
        Link::Project(name) => {
            let project = store
                .project_by_name(&name)?
                .with_context(|| format!("there is no project named {name:?}"))?;
            Action::Go(Route::Project(project.id))
        }
        Link::Context(name) => {
            let context = store
                .context_by_name(&name)?
                .with_context(|| format!("there is no context named {name:?}"))?;
            Action::Go(Route::Context(context.id))
        }
        Link::Add(form) => Action::Draft(form),
        Link::QuickAdd => Action::Draft(TodoForm::default()),
    })
}

// ---- one running copy per database ---------------------------------------------

fn beside(db_path: &Path, suffix: &str) -> PathBuf {
    let mut name = db_path
        .file_name()
        .map(|name| name.to_os_string())
        .unwrap_or_default();
    name.push(suffix);
    db_path.with_file_name(name)
}

/// Held by the running app for as long as it runs.
#[derive(Debug)]
pub struct InstanceLock(#[allow(dead_code)] File);

/// Claim the database for this process. `None` means another copy of the app
/// already has it open.
pub fn claim(db_path: &Path) -> Result<Option<InstanceLock>> {
    let path = beside(db_path, ".lock");
    let file = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(&path)
        .with_context(|| format!("could not open {}", path.display()))?;
    match file.try_lock() {
        Ok(()) => Ok(Some(InstanceLock(file))),
        Err(std::fs::TryLockError::WouldBlock) => Ok(None),
        Err(std::fs::TryLockError::Error(error)) => {
            Err(error).with_context(|| format!("could not lock {}", path.display()))
        }
    }
}

fn inbox(db_path: &Path) -> PathBuf {
    beside(db_path, ".inbox")
}

/// Leave a link for the running copy of the app, which picks it up within a
/// second or so.
pub fn send(db_path: &Path, link: &str) -> Result<()> {
    let dir = inbox(db_path);
    std::fs::create_dir_all(&dir).with_context(|| format!("could not create {}", dir.display()))?;
    let stamp = jiff::Timestamp::now().as_nanosecond();
    let name = format!("{stamp}-{}", std::process::id());
    // Written under another name first, so a half-written link is never read.
    let draft = dir.join(format!("{name}.part"));
    std::fs::write(&draft, link).with_context(|| format!("could not write {}", draft.display()))?;
    std::fs::rename(&draft, dir.join(format!("{name}.link")))?;
    Ok(())
}

/// Collect the links other copies of the app have left, oldest first.
pub fn receive(db_path: &Path) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(inbox(db_path)) else {
        return Vec::new();
    };
    let mut files: Vec<PathBuf> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "link"))
        .collect();
    files.sort();
    let mut links = Vec::new();
    for file in files {
        if let Ok(link) = std::fs::read_to_string(&file) {
            links.push(link);
        }
        let _ = std::fs::remove_file(&file);
    }
    links
}
