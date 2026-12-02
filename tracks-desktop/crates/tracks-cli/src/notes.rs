//! Project notes from the command line: list, add, show, edit and delete.
//!
//! Text for a new or edited note comes from the command line, from standard
//! input when it is piped, or from the editor named by `$VISUAL` or `$EDITOR`.

use std::io::{IsTerminal, Read};
use std::path::PathBuf;
use std::process::Command;

use anyhow::{Context as _, Result, bail};
use clap::Subcommand;
use jiff::Timestamp;
use tracks_core::{Note, UserClock};
use tracks_store::Store;

#[derive(Subcommand)]
pub enum NoteCommand {
    /// List a project's notes, newest first, or every note.
    List {
        /// Project name. Every project's notes when left out.
        project: Option<String>,
        /// Print each note in full instead of its first line.
        #[arg(short, long)]
        full: bool,
    },
    /// Add a note to a project. Without TEXT, reads standard input or opens your editor.
    Add {
        project: String,
        text: Option<String>,
    },
    /// Print one note in full.
    Show { id: i64 },
    /// Change a note's text. Without TEXT, opens the note in your editor.
    Edit {
        id: i64,
        #[arg(allow_hyphen_values = true)]
        text: Option<String>,
        /// Add TEXT (or what the editor returns) to the end instead of replacing.
        #[arg(short, long)]
        append: bool,
    },
    /// Delete a note.
    Rm { id: i64 },
}

pub fn run(
    command: NoteCommand,
    store: &mut Store,
    clock: &UserClock,
    now: Timestamp,
) -> Result<()> {
    match command {
        NoteCommand::List { project, full } => {
            let notes = match &project {
                Some(name) => store.project_notes(super::project_id(store, name)?)?,
                None => store.notes()?,
            };
            if notes.is_empty() {
                println!("No notes.");
            }
            for note in &notes {
                let project = store.project(note.project_id)?.name;
                if full {
                    println!(
                        "{}\n{}\n",
                        heading(note, &project, clock),
                        note.body.trim_end()
                    );
                } else {
                    let first = note
                        .body
                        .lines()
                        .find(|l| !l.trim().is_empty())
                        .unwrap_or("");
                    println!("{} {first}", heading(note, &project, clock));
                }
            }
        }
        NoteCommand::Add { project, text } => {
            let project_id = super::project_id(store, &project)?;
            let body = match text {
                Some(text) => text,
                None => from_stdin_or_editor("")?,
            };
            if body.trim().is_empty() {
                bail!("the note is empty; nothing was added");
            }
            let note = store.add_note(project_id, &body, now)?;
            println!("Added note [{}] to {project}", note.id);
        }
        NoteCommand::Show { id } => {
            let note = store.note(id)?;
            let project = store.project(note.project_id)?.name;
            println!(
                "{}\n\n{}",
                heading(&note, &project, clock),
                note.body.trim_end()
            );
        }
        NoteCommand::Edit { id, text, append } => {
            let note = store.note(id)?;
            let body = match (text, append) {
                (Some(text), true) => join(&note.body, &text),
                (Some(text), false) => text,
                (None, true) => join(&note.body, &from_stdin_or_editor("")?),
                (None, false) => from_stdin_or_editor(&note.body)?,
            };
            if body == note.body {
                println!("Note [{id}] unchanged");
            } else {
                store.update_note(id, &body, now)?;
                println!("Updated note [{id}]");
            }
        }
        NoteCommand::Rm { id } => {
            store.delete_note(id)?;
            println!("Deleted note [{id}]");
        }
    }
    Ok(())
}

fn heading(note: &Note, project: &str, clock: &UserClock) -> String {
    let date = clock.date(note.updated_at);
    format!("[{:>3}] {project}, {date}:", note.id)
}

fn join(body: &str, more: &str) -> String {
    format!("{}\n\n{}", body.trim_end(), more.trim())
}

/// Piped input if there is any, otherwise the user's editor on `start`.
fn from_stdin_or_editor(start: &str) -> Result<String> {
    if !std::io::stdin().is_terminal() {
        let mut text = String::new();
        std::io::stdin()
            .read_to_string(&mut text)
            .context("reading the note from standard input")?;
        return Ok(text);
    }
    edit(start)
}

fn edit(start: &str) -> Result<String> {
    let editor = std::env::var("VISUAL")
        .or_else(|_| std::env::var("EDITOR"))
        .unwrap_or_else(|_| "vi".to_owned());
    let mut words = editor.split_whitespace();
    let program = words.next().context("$VISUAL or $EDITOR is blank")?;
    let file = temp_file()?;
    std::fs::write(&file, start).with_context(|| format!("writing {}", file.display()))?;
    let status = Command::new(program)
        .args(words)
        .arg(&file)
        .status()
        .with_context(|| format!("cannot run the editor {program:?}"));
    let text = std::fs::read_to_string(&file);
    let _ = std::fs::remove_file(&file);
    let status = status?;
    if !status.success() {
        bail!("the editor exited with {status}; the note was not saved");
    }
    text.context("reading the note back from the editor")
}

fn temp_file() -> Result<PathBuf> {
    let name = format!(
        "tracks-note-{}-{}.md",
        std::process::id(),
        Timestamp::now().as_nanosecond()
    );
    let path = std::env::temp_dir().join(name);
    // create_new so a file planted at the same name is never used.
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
        .with_context(|| format!("creating {}", path.display()))?;
    Ok(path)
}
