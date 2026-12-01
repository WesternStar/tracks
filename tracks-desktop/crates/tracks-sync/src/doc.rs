//! The Automerge document and its mapping to [`Snapshot`]s.
//!
//! ```text
//! root
//! ├─ <table>            map, one per synced table, made by the genesis change
//! │   └─ <row key>      map, made by the device that created the row
//! │       └─ <field>    scalar: null, int or string
//! └─ preferences
//!     └─ main           map, made by the genesis change
//! ```

use automerge::transaction::{CommitOptions, Transactable};
use automerge::{ActorId, Automerge, ChangeHash, ObjId, ObjType, ROOT, ReadDoc, ScalarValue};
use jiff::Timestamp;
use tracks_store::sync::{Fields, PREFERENCES, PREFERENCES_KEY, Snapshot, TABLES, Value};

use crate::Result;

/// The tables the genesis change creates. Frozen: changing this list or its
/// order changes the genesis change, and documents made by different versions
/// would no longer share it. A table added later needs a second fixed change,
/// built the same way on top of this one.
const GENESIS_TABLES: [&str; 9] = [
    "contexts",
    "projects",
    "recurring_todos",
    "todos",
    "notes",
    "todo_tags",
    "recurring_todo_tags",
    "dependencies",
    "preferences",
];

/// The first change of every Tracks document: the empty tables and the
/// preferences object. Built with a fixed actor and time so that it is
/// byte-for-byte the same on every device. If each device made its own,
/// merging would see two concurrent `todos` maps and keep only one.
pub(crate) fn genesis() -> Automerge {
    let mut doc = Automerge::new().with_actor(ActorId::from([0u8; 16]));
    let mut tx = doc.transaction();
    for table in GENESIS_TABLES {
        let obj = tx
            .put_object(ROOT, table, ObjType::Map)
            .expect("a new document accepts any key");
        if table == PREFERENCES {
            tx.put_object(&obj, PREFERENCES_KEY, ObjType::Map)
                .expect("a new map accepts any key");
        }
    }
    tx.commit_with(CommitOptions::default().with_time(0).with_message("Tracks"));
    doc
}

/// A fresh document for this device: the genesis change, with a new actor id
/// for the changes this session makes.
pub(crate) fn new_document() -> Automerge {
    genesis().with_actor(ActorId::random())
}

/// Load a saved document, with a new actor id for this session's changes.
///
/// Each session uses a fresh actor, so even a device whose saved document was
/// lost can never reuse an (actor, sequence number) pair.
pub(crate) fn load(bytes: &[u8]) -> Result<Automerge> {
    let mut doc = Automerge::load(bytes)?;
    doc.set_actor(ActorId::random());
    Ok(doc)
}

pub(crate) fn encode_heads(heads: &[ChangeHash]) -> String {
    let mut hex: Vec<String> = heads.iter().map(ToString::to_string).collect();
    hex.sort();
    hex.join(",")
}

/// `None` if the text is not a list of change hashes.
pub(crate) fn decode_heads(text: &str) -> Option<Vec<ChangeHash>> {
    text.split(',')
        .filter(|h| !h.is_empty())
        .map(|h| h.parse().ok())
        .collect()
}

/// True if the document contains every change in `heads`.
pub(crate) fn has_heads(doc: &Automerge, heads: &[ChangeHash]) -> bool {
    doc.get_missing_deps(heads).is_empty()
}

fn from_scalar(value: &ScalarValue) -> Option<Value> {
    Some(match value {
        ScalarValue::Null => Value::Null,
        ScalarValue::Str(text) => Value::Text(text.to_string()),
        ScalarValue::Int(n) => Value::Int(*n),
        ScalarValue::Uint(n) => Value::Int(i64::try_from(*n).ok()?),
        ScalarValue::Boolean(b) => Value::Int(i64::from(*b)),
        // Nothing in Tracks writes these; a newer version might. Skip them.
        _ => return None,
    })
}

fn to_scalar(value: &Value) -> ScalarValue {
    match value {
        Value::Null => ScalarValue::Null,
        Value::Int(n) => ScalarValue::Int(*n),
        Value::Text(text) => ScalarValue::Str(text.as_str().into()),
    }
}

/// A map object under `obj` at `key`, as of `heads` if given.
fn child_map(
    doc: &impl ReadDoc,
    obj: &ObjId,
    key: &str,
    heads: Option<&[ChangeHash]>,
) -> Result<Option<ObjId>> {
    let found = match heads {
        Some(heads) => doc.get_at(obj, key, heads)?,
        None => doc.get(obj, key)?,
    };
    Ok(match found {
        Some((automerge::Value::Object(ObjType::Map), id)) => Some(id),
        _ => None,
    })
}

fn keys(doc: &impl ReadDoc, obj: &ObjId, heads: Option<&[ChangeHash]>) -> Vec<String> {
    match heads {
        Some(heads) => doc.keys_at(obj, heads).collect(),
        None => doc.keys(obj).collect(),
    }
}

fn read_row(doc: &impl ReadDoc, row: &ObjId, heads: Option<&[ChangeHash]>) -> Result<Fields> {
    let mut fields = Fields::new();
    for field in keys(doc, row, heads) {
        let value = match heads {
            Some(heads) => doc.get_at(row, field.as_str(), heads)?,
            None => doc.get(row, field.as_str())?,
        };
        if let Some((automerge::Value::Scalar(scalar), _)) = value
            && let Some(value) = from_scalar(&scalar)
        {
            fields.insert(field, value);
        }
    }
    Ok(fields)
}

/// The document's data, now or as it was at `heads`.
pub(crate) fn read(doc: &impl ReadDoc, heads: Option<&[ChangeHash]>) -> Result<Snapshot> {
    let mut snapshot = Snapshot::empty();
    for table in TABLES {
        let Some(table_obj) = child_map(doc, &ROOT, table, heads)? else {
            continue;
        };
        let out = snapshot.table_mut(table);
        for key in keys(doc, &table_obj, heads) {
            if let Some(row) = child_map(doc, &table_obj, &key, heads)? {
                out.insert(key, read_row(doc, &row, heads)?);
            }
        }
    }
    Ok(snapshot)
}

/// How [`write`] decides what to change.
pub(crate) enum Base<'a> {
    /// The data was `from` and is now the target: write the difference. A row
    /// the document no longer has was deleted elsewhere, and stays deleted.
    Diff(&'a Snapshot),
    /// Nothing is known about what the document already reflects: add rows and
    /// fields it lacks, and change nothing it has. Used on a device's first
    /// sync, so that a new, empty device does not push its default preferences
    /// over the real ones, and when the local document was lost.
    FillGaps,
}

/// Record the change from `base` to `target` as one change in the document.
/// Returns false if there was nothing to record.
pub(crate) fn write(
    doc: &mut Automerge,
    base: Base<'_>,
    target: &Snapshot,
    now: Timestamp,
    message: &str,
) -> Result<bool> {
    let mut tx = doc.transaction();
    for table in TABLES {
        let wanted = target.table(table);
        let table_obj = match child_map(&tx, &ROOT, table, None)? {
            Some(obj) => obj,
            // Only a document from before this table existed lacks it.
            None => tx.put_object(ROOT, table, ObjType::Map)?,
        };
        match base {
            Base::Diff(from) => {
                let before = from.table(table);
                for (key, fields) in wanted {
                    match before.get(key) {
                        Some(old) if old == fields => {}
                        Some(old) => {
                            // An edit. If the row is gone, a delete elsewhere wins.
                            let Some(row) = child_map(&tx, &table_obj, key, None)? else {
                                continue;
                            };
                            for (field, value) in fields {
                                if old.get(field) != Some(value) {
                                    tx.put(&row, field.as_str(), to_scalar(value))?;
                                }
                            }
                            for field in old.keys().filter(|f| !fields.contains_key(*f)) {
                                tx.delete(&row, field.as_str())?;
                            }
                        }
                        None => {
                            let row = match child_map(&tx, &table_obj, key, None)? {
                                Some(row) => row,
                                None => tx.put_object(&table_obj, key.as_str(), ObjType::Map)?,
                            };
                            for (field, value) in fields {
                                tx.put(&row, field.as_str(), to_scalar(value))?;
                            }
                        }
                    }
                }
                for key in before.keys().filter(|k| !wanted.contains_key(*k)) {
                    if child_map(&tx, &table_obj, key, None)?.is_some() {
                        tx.delete(&table_obj, key.as_str())?;
                    }
                }
            }
            Base::FillGaps => {
                for (key, fields) in wanted {
                    let row = match child_map(&tx, &table_obj, key, None)? {
                        Some(row) => row,
                        None => tx.put_object(&table_obj, key.as_str(), ObjType::Map)?,
                    };
                    let have = read_row(&tx, &row, None)?;
                    for (field, value) in fields {
                        if !have.contains_key(field) {
                            tx.put(&row, field.as_str(), to_scalar(value))?;
                        }
                    }
                }
            }
        }
    }
    if tx.pending_ops() == 0 {
        tx.rollback();
        return Ok(false);
    }
    tx.commit_with(
        CommitOptions::default()
            .with_time(now.as_second())
            .with_message(message),
    );
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_device_starts_from_the_same_genesis_change() {
        let (a, b) = (new_document(), new_document());
        assert_eq!(a.get_heads(), b.get_heads());
        assert_eq!(a.get_heads().len(), 1);
    }

    #[test]
    fn heads_round_trip_through_text() {
        let doc = genesis();
        let text = encode_heads(&doc.get_heads());
        assert_eq!(decode_heads(&text).unwrap(), doc.get_heads());
        assert_eq!(decode_heads("").unwrap(), vec![]);
        assert!(decode_heads("not a hash").is_none());
    }
}
