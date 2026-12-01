//! Editing a field's text in the user's own editor.
//!
//! The text goes to a private temporary file, the editor command runs on it,
//! and whatever the file holds when the command ends comes back.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU32, Ordering};

use anyhow::{Context, bail};

/// Split a command line into words. Single or double quotes keep spaces
/// inside a word; there is no other shell syntax.
pub fn split(command: &str) -> anyhow::Result<Vec<String>> {
    let mut words = Vec::new();
    let mut word = String::new();
    let mut started = false;
    let mut quote = None;
    for c in command.chars() {
        match quote {
            Some(q) if c == q => quote = None,
            Some(_) => word.push(c),
            None if c == '\'' || c == '"' => {
                quote = Some(c);
                started = true;
            }
            None if c.is_whitespace() => {
                if started {
                    words.push(std::mem::take(&mut word));
                    started = false;
                }
            }
            None => {
                word.push(c);
                started = true;
            }
        }
    }
    if quote.is_some() {
        bail!("the editor command has a quote that is never closed");
    }
    if started {
        words.push(word);
    }
    Ok(words)
}

/// A new, empty file only this user can read.
fn private_file() -> anyhow::Result<(std::fs::File, PathBuf)> {
    static COUNTER: AtomicU32 = AtomicU32::new(0);
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|since| since.subsec_nanos())
        .unwrap_or_default();
    for _ in 0..16 {
        let name = format!(
            "tracks-{}-{nanos}-{}.md",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        );
        let path = std::env::temp_dir().join(name);
        match options.open(&path) {
            Ok(file) => return Ok((file, path)),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(error) => {
                return Err(error).with_context(|| format!("cannot create {}", path.display()));
            }
        }
    }
    bail!("cannot create a temporary file")
}

fn run(command: &str, path: &Path) -> anyhow::Result<()> {
    let mut words = split(command)?;
    if words.is_empty() {
        bail!("No editor command is set. Set one in Preferences, under Keyboard.");
    }
    let file = path.to_string_lossy();
    if words.iter().any(|word| word.contains("{}")) {
        for word in &mut words[1..] {
            *word = word.replace("{}", &file);
        }
    } else {
        words.push(file.into_owned());
    }
    let status = Command::new(&words[0])
        .args(&words[1..])
        .status()
        .with_context(|| format!("cannot run the editor command {:?}", words[0]))?;
    if !status.success() {
        bail!("the editor command ended with {status}; the text was left as it was");
    }
    Ok(())
}

/// Open `text` with the editor command and return what was saved. Blocks
/// until the command ends.
///
/// Editors end a file with a line break; one that was not there before is
/// taken off again.
pub fn edit(command: &str, text: &str) -> anyhow::Result<String> {
    if command.trim().is_empty() {
        bail!("No editor command is set. Set one in Preferences, under Keyboard.");
    }
    let (mut file, path) = private_file()?;
    let result = (|| {
        file.write_all(text.as_bytes())?;
        drop(file);
        run(command, &path)?;
        let mut edited = std::fs::read_to_string(&path)
            .with_context(|| format!("cannot read {} back", path.display()))?;
        if !text.ends_with('\n') && edited.ends_with('\n') {
            edited.pop();
            if edited.ends_with('\r') {
                edited.pop();
            }
        }
        Ok(edited)
    })();
    let _ = std::fs::remove_file(&path);
    result
}
