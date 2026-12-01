//! One device's side of sync. See "One sync, step by step" in SYNC_PLAN.md.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use automerge::Automerge;
use jiff::Timestamp;
use tracks_store::Store;
use tracks_store::sync::{SyncPlan, SyncView};

use crate::doc::{self, Base};
use crate::files::{read_optional, write_atomic};
use crate::remote::{Remote, RemoteFile, document_name};
use crate::repair::repair;
use crate::{Result, SyncError};

const DEVICE_FILE: &str = "device";
const DOCUMENT_FILE: &str = "document.automerge";
const STATE_FILE: &str = "state";

/// What one sync did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Report {
    /// Other devices' documents that had changed and were merged.
    pub downloaded: usize,
    /// Whether the local data changed, so views should be refreshed.
    pub changed: bool,
    /// Whether this device's document was uploaded.
    pub uploaded: bool,
    /// Files that could not be read as Tracks documents, and why.
    pub skipped: Vec<(String, String)>,
}

/// A device's sync state, kept in its own folder beside the database: the
/// device id, the merged document, and what was last seen and sent.
///
/// None of this is in the database, so restoring a backup made on another
/// device does not make two devices share an id.
pub struct Syncer {
    dir: PathBuf,
    device: String,
    doc: Automerge,
    /// Remote file name → the version last merged.
    seen: BTreeMap<String, String>,
    /// The heads last uploaded.
    uploaded: Option<String>,
}

fn new_device_id() -> String {
    let mut bytes = [0u8; 8];
    getrandom::fill(&mut bytes).expect("the system random number generator works");
    bytes.iter().fold(String::new(), |mut out, b| {
        let _ = write!(out, "{b:02x}");
        out
    })
}

impl Syncer {
    /// Open the sync folder `dir`, creating it and a device id if needed.
    pub fn open(dir: impl Into<PathBuf>) -> Result<Self> {
        let dir = dir.into();
        std::fs::create_dir_all(&dir)
            .map_err(SyncError::io(format!("creating {}", dir.display())))?;

        let device = match read_optional(&dir.join(DEVICE_FILE))? {
            Some(bytes) => String::from_utf8_lossy(&bytes).trim().to_owned(),
            None => {
                let id = new_device_id();
                write_atomic(&dir.join(DEVICE_FILE), id.as_bytes())?;
                id
            }
        };

        // A damaged document is set aside, not fatal: everything in it is
        // also in the database and in the copies on other devices.
        let doc = match read_optional(&dir.join(DOCUMENT_FILE))? {
            Some(bytes) => doc::load(&bytes).unwrap_or_else(|_| {
                let _ = std::fs::rename(
                    dir.join(DOCUMENT_FILE),
                    dir.join(format!("{DOCUMENT_FILE}.damaged")),
                );
                doc::new_document()
            }),
            None => doc::new_document(),
        };

        let mut seen = BTreeMap::new();
        let mut uploaded = None;
        if let Some(bytes) = read_optional(&dir.join(STATE_FILE))? {
            for line in String::from_utf8_lossy(&bytes).lines() {
                let parts: Vec<&str> = line.split('\t').collect();
                match parts.as_slice() {
                    ["seen", name, version] => {
                        seen.insert((*name).to_owned(), (*version).to_owned());
                    }
                    ["uploaded", heads] => uploaded = Some((*heads).to_owned()),
                    _ => {}
                }
            }
        }
        Ok(Self {
            dir,
            device,
            doc,
            seen,
            uploaded,
        })
    }

    pub fn device(&self) -> &str {
        &self.device
    }

    /// The name of this device's file in the remote.
    pub fn document_name(&self) -> String {
        document_name(&self.device)
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    fn save_state(&self) -> Result<()> {
        let mut text = String::new();
        for (name, version) in &self.seen {
            let _ = writeln!(text, "seen\t{name}\t{version}");
        }
        if let Some(heads) = &self.uploaded {
            let _ = writeln!(text, "uploaded\t{heads}");
        }
        write_atomic(&self.dir.join(STATE_FILE), text.as_bytes())
    }

    /// Pull other devices' changes, merge them with this device's, update the
    /// store, and push the result.
    pub fn sync(
        &mut self,
        store: &mut Store,
        remote: &mut dyn Remote,
        now: Timestamp,
    ) -> Result<Report> {
        let files = remote.list()?;
        let own = self.document_name();
        let mut fetched = Vec::new();
        for file in &files {
            if file.name != own && self.seen.get(&file.name) != Some(&file.version) {
                let bytes = remote.download(&file.name)?;
                fetched.push((file.clone(), bytes));
            }
        }

        let mut report = self.merge_and_apply(store, fetched, now)?;

        let heads = doc::encode_heads(&self.doc.get_heads());
        let listed = files.iter().any(|f| f.name == own);
        if !listed || self.uploaded.as_deref() != Some(heads.as_str()) {
            remote.upload(&own, &self.doc.save())?;
            self.uploaded = Some(heads);
            self.save_state()?;
            report.uploaded = true;
        }
        Ok(report)
    }

    /// Everything between download and upload. Touches only local files and
    /// the store, and takes the store's write lock for the part that reads
    /// and changes it.
    fn merge_and_apply(
        &mut self,
        store: &mut Store,
        fetched: Vec<(RemoteFile, Vec<u8>)>,
        now: Timestamp,
    ) -> Result<Report> {
        let mut report = Report::default();
        let genesis = doc::genesis().get_heads();
        let mut merged_versions = Vec::new();
        for (file, bytes) in fetched {
            let result = doc::load(&bytes).and_then(|mut other| {
                if !doc::has_heads(&other, &genesis) {
                    return Err(SyncError::Remote("not a Tracks document".into()));
                }
                self.doc.merge(&mut other)?;
                Ok(())
            });
            match result {
                Ok(()) => report.downloaded += 1,
                Err(e) => report.skipped.push((file.name.clone(), e.to_string())),
            }
            // A bad file is not retried until it changes.
            merged_versions.push(file);
        }

        let doc = &mut self.doc;
        let doc_path = self.dir.join(DOCUMENT_FILE);
        report.changed = store.sync_with(now, |view: &SyncView| -> Result<SyncPlan> {
            let current;
            let historical;
            let base = if view.rebase {
                // A restore: the restored data replaces whatever is there now.
                current = doc::read(doc, None)?;
                Base::Diff(&current)
            } else {
                let applied = view
                    .applied_heads
                    .as_deref()
                    .and_then(doc::decode_heads)
                    .filter(|heads| !heads.is_empty() && doc::has_heads(doc, heads));
                match applied {
                    Some(heads) => {
                        historical = doc::read(doc, Some(&heads))?;
                        Base::Diff(&historical)
                    }
                    None => Base::FillGaps,
                }
            };
            doc::write(doc, base, &view.local, now, "local changes")?;

            let merged = doc::read(doc, None)?;
            let repaired = repair(&merged, now);
            doc::write(doc, Base::Diff(&merged), &repaired, now, "repair")?;

            // Saved before the store changes: if the app stops between the
            // two, the store's recorded heads are older than the document and
            // the next sync still diffs against the right base.
            write_atomic(&doc_path, &doc.save())?;
            Ok(SyncPlan {
                target: repaired,
                applied_heads: doc::encode_heads(&doc.get_heads()),
            })
        })?;

        for file in merged_versions {
            self.seen.insert(file.name, file.version);
        }
        self.save_state()?;
        Ok(report)
    }
}
