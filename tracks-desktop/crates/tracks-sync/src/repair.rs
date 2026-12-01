//! Make a merged snapshot obey the rules the SQLite schema enforces.
//!
//! Each device's changes are valid on their own, but merging two sets of valid
//! changes field by field can produce data neither device would: a todo in a
//! context deleted elsewhere, two contexts both named "home", a todo whose
//! state came from one device and completion time from the other. These rules
//! fix that the way the store itself would, and they are deterministic, so
//! devices that repair the same merged data make the same changes.

use std::collections::{BTreeMap, BTreeSet};

use jiff::Timestamp;
use tracks_core::time;
use tracks_store::sync::{
    CONTEXTS, DEPENDENCIES, ENTITY_TABLES, Fields, NOTES, PROJECTS, RECURRING_TODO_TAGS,
    RECURRING_TODOS, Snapshot, TAG_JOINS, TODO_TAGS, TODOS, Value,
};

fn text<'a>(fields: &'a Fields, field: &str) -> Option<&'a str> {
    fields.get(field).and_then(Value::as_str)
}

fn int(fields: &Fields, field: &str) -> Option<i64> {
    fields.get(field).and_then(Value::as_int)
}

fn is_null(fields: &Fields, field: &str) -> bool {
    matches!(fields.get(field), None | Some(Value::Null))
}

fn set(fields: &mut Fields, field: &str, value: impl Into<Value>) {
    fields.insert(field.to_owned(), value.into());
}

/// Repair a merged snapshot. See the module documentation.
pub(crate) fn repair(input: &Snapshot, now: Timestamp) -> Snapshot {
    let mut s = input.clone();
    let now_text = time::to_db(now);
    complete_rows(&mut s, &now_text);
    // Context names are unique ignoring case; project names exactly.
    merge_same_names(
        &mut s,
        CONTEXTS,
        |name| name.to_ascii_lowercase(),
        &[
            (PROJECTS, "default_context"),
            (RECURRING_TODOS, "context"),
            (TODOS, "context"),
        ],
    );
    merge_same_names(
        &mut s,
        PROJECTS,
        str::to_owned,
        &[
            (RECURRING_TODOS, "project"),
            (TODOS, "project"),
            (NOTES, "project"),
        ],
    );
    fix_references(&mut s);
    fix_todo_rules(&mut s);
    fix_recurring_rules(&mut s);
    drop_duplicate_recurring_instances(&mut s);
    fix_links(&mut s);
    break_dependency_cycles(&mut s);
    release_unblocked(&mut s, &now_text);
    s
}

/// A required field and how to fill it in: from the current time, or `None`
/// if the row is useless without it.
type Required = (&'static str, Option<fn(&str) -> Value>);

/// Fields every row must have.
fn required(table: &str) -> &'static [Required] {
    fn zero(_: &str) -> Value {
        Value::Int(0)
    }
    fn active(_: &str) -> Value {
        "active".into()
    }
    fn now(now: &str) -> Value {
        now.into()
    }
    fn no_end(_: &str) -> Value {
        "no_end_date".into()
    }
    match table {
        CONTEXTS => &[
            ("name", None),
            ("position", Some(zero)),
            ("state", Some(active)),
            ("created_at", Some(now)),
            ("updated_at", Some(now)),
        ],
        PROJECTS => &[
            ("name", None),
            ("position", Some(zero)),
            ("state", Some(active)),
            ("created_at", Some(now)),
            ("updated_at", Some(now)),
        ],
        RECURRING_TODOS => &[
            ("context", None),
            ("description", None),
            ("target", None),
            ("period", None),
            ("state", Some(active)),
            ("ends_on", Some(no_end)),
            ("occurrences_count", Some(zero)),
            ("show_always", Some(zero)),
            ("only_work_days", Some(zero)),
            ("by_weekday", Some(zero)),
            ("created_at", Some(now)),
            ("updated_at", Some(now)),
        ],
        TODOS => &[
            ("context", None),
            ("description", None),
            ("state", Some(active)),
            ("starred", Some(zero)),
            ("created_at", Some(now)),
            ("updated_at", Some(now)),
        ],
        NOTES => &[
            ("project", None),
            ("body", None),
            ("created_at", Some(now)),
            ("updated_at", Some(now)),
        ],
        _ => &[],
    }
}

/// Fill in missing fields that have a default; drop rows missing one that
/// has none. Only a damaged document can need this.
fn complete_rows(s: &mut Snapshot, now: &str) {
    for table in &ENTITY_TABLES {
        let rules = required(table.name);
        s.table_mut(table.name).retain(|_, fields| {
            for (field, default) in rules {
                if is_null(fields, field) {
                    match default {
                        Some(make) => set(fields, field, make(now)),
                        None => return false,
                    }
                }
            }
            // Text fields that must not be blank.
            ["name", "description", "body"]
                .iter()
                .all(|f| text(fields, f).is_none_or(|t| !t.trim().is_empty()))
        });
    }
}

/// Rows with the same name become one: the oldest keeps its fields, the
/// others' references move to it, and the others go.
fn merge_same_names(
    s: &mut Snapshot,
    table: &str,
    fold: impl Fn(&str) -> String,
    referrers: &[(&str, &str)],
) {
    let mut groups: BTreeMap<String, Vec<(String, String)>> = BTreeMap::new();
    for (uid, fields) in s.table(table) {
        if let Some(name) = text(fields, "name") {
            let created = text(fields, "created_at").unwrap_or_default().to_owned();
            groups
                .entry(fold(name))
                .or_default()
                .push((created, uid.clone()));
        }
    }
    let mut replaced: BTreeMap<String, String> = BTreeMap::new();
    for mut group in groups.into_values().filter(|g| g.len() > 1) {
        group.sort();
        let keep = group[0].1.clone();
        for (_, uid) in &group[1..] {
            replaced.insert(uid.clone(), keep.clone());
        }
    }
    if replaced.is_empty() {
        return;
    }
    s.table_mut(table)
        .retain(|uid, _| !replaced.contains_key(uid));
    for (referrer, field) in referrers {
        for fields in s.table_mut(referrer).values_mut() {
            if let Some(new) = text(fields, field).and_then(|old| replaced.get(old)) {
                let new = new.clone();
                set(fields, field, new.as_str());
            }
        }
    }
}

/// A row whose required parent is gone goes too, as the local cascade would
/// have done; an optional reference to a missing row is cleared.
fn fix_references(s: &mut Snapshot) {
    for table in &ENTITY_TABLES {
        for column in table.columns {
            let Some(target) = column.refers_to else {
                continue;
            };
            let present: BTreeSet<String> = s.table(target).keys().cloned().collect();
            let required = required(table.name).iter().any(|(f, _)| *f == column.field)
                // The schema cascades a todo with its project.
                || (table.name == TODOS && column.field == "project");
            s.table_mut(table.name).retain(|_, fields| {
                match text(fields, column.field) {
                    Some(uid) if !present.contains(uid) => {
                        if required {
                            return false;
                        }
                        set(fields, column.field, Value::Null);
                    }
                    _ => {}
                }
                true
            });
        }
    }
}

/// The schema's rules within one todo, which fields merged from two devices
/// can break.
fn fix_todo_rules(s: &mut Snapshot) {
    for fields in s.table_mut(TODOS).values_mut() {
        let state = text(fields, "state").unwrap_or_default().to_owned();
        if !["active", "deferred", "pending", "completed"].contains(&state.as_str()) {
            set(fields, "state", "active");
        }
        fix_completion(fields);
        if text(fields, "state") == Some("deferred") && is_null(fields, "show_from") {
            set(fields, "state", "active");
        }
    }
}

/// `completed` exactly when there is a completion time.
fn fix_completion(fields: &mut Fields) {
    let completed = text(fields, "state") == Some("completed");
    match (completed, is_null(fields, "completed_at")) {
        (true, true) => {
            let at = fields.get("updated_at").cloned().unwrap_or(Value::Null);
            fields.insert("completed_at".into(), at);
        }
        (false, false) => set(fields, "completed_at", Value::Null),
        _ => {}
    }
}

/// The schema's rules for a recurrence pattern. Fields of the pattern edited on
/// two devices at once can combine into a pattern neither made; fill the
/// gaps with the simplest valid values.
fn fix_recurring_rules(s: &mut Snapshot) {
    for fields in s.table_mut(RECURRING_TODOS).values_mut() {
        if !["active", "completed"].contains(&text(fields, "state").unwrap_or_default()) {
            set(fields, "state", "active");
        }
        fix_completion(fields);
        match text(fields, "ends_on") {
            Some("ends_on_number_of_times") if is_null(fields, "number_of_occurrences") => {
                set(fields, "ends_on", "no_end_date");
            }
            Some("ends_on_end_date") if is_null(fields, "end_date") => {
                set(fields, "ends_on", "no_end_date");
            }
            Some("no_end_date" | "ends_on_number_of_times" | "ends_on_end_date") => {}
            _ => set(fields, "ends_on", "no_end_date"),
        }
        let period = text(fields, "period").unwrap_or_default().to_owned();
        let needs_interval = match period.as_str() {
            "daily" => int(fields, "only_work_days") != Some(1),
            "weekly" | "monthly" => true,
            _ => false,
        };
        if needs_interval && is_null(fields, "interval") {
            set(fields, "interval", 1);
        }
        if period == "weekly"
            && text(fields, "weekdays")
                .is_none_or(|w| w.chars().count() != 7 || w.trim().is_empty())
        {
            // Mondays.
            set(fields, "weekdays", " m     ");
        }
        if period == "yearly" && is_null(fields, "month") {
            set(fields, "month", 1);
        }
        if period == "monthly" || period == "yearly" {
            if int(fields, "by_weekday") == Some(1) {
                if is_null(fields, "ordinal") || is_null(fields, "weekday") {
                    set(fields, "ordinal", 1);
                    set(fields, "weekday", 1);
                }
            } else if is_null(fields, "day_of_month") {
                set(fields, "day_of_month", 1);
            }
        }
    }
}

/// If two devices both completed the same recurring todo before syncing, each
/// made the next one. Keep the older of identical open instances.
fn drop_duplicate_recurring_instances(s: &mut Snapshot) {
    let mut seen: BTreeMap<(String, Value, Value), (String, String)> = BTreeMap::new();
    let mut drop = BTreeSet::new();
    for (uid, fields) in s.table(TODOS) {
        let Some(series) = text(fields, "recurring_todo") else {
            continue;
        };
        if text(fields, "state") == Some("completed") {
            continue;
        }
        let key = (
            series.to_owned(),
            fields.get("due").cloned().unwrap_or(Value::Null),
            fields.get("show_from").cloned().unwrap_or(Value::Null),
        );
        let this = (
            text(fields, "created_at").unwrap_or_default().to_owned(),
            uid.clone(),
        );
        match seen.get(&key) {
            Some(kept) if *kept <= this => {
                drop.insert(this.1);
            }
            Some(kept) => {
                drop.insert(kept.1.clone());
                seen.insert(key, this);
            }
            None => {
                seen.insert(key, this);
            }
        }
    }
    s.table_mut(TODOS).retain(|uid, _| !drop.contains(uid));
}

/// Tag links and dependencies whose rows are gone go too.
fn fix_links(s: &mut Snapshot) {
    for join in &TAG_JOINS {
        let owners: BTreeSet<String> = s.table(join.owner_table).keys().cloned().collect();
        s.table_mut(join.name).retain(|_, link| {
            text(link, join.owner_field).is_some_and(|o| owners.contains(o))
                && text(link, "tag").is_some_and(|t| !t.trim().is_empty())
        });
    }
    debug_assert_eq!(
        [TAG_JOINS[0].name, TAG_JOINS[1].name],
        [TODO_TAGS, RECURRING_TODO_TAGS]
    );
    let todos: BTreeSet<String> = s.table(TODOS).keys().cloned().collect();
    s.table_mut(DEPENDENCIES).retain(|_, dep| {
        match (text(dep, "predecessor"), text(dep, "successor")) {
            (Some(p), Some(n)) => p != n && todos.contains(p) && todos.contains(n),
            _ => false,
        }
    });
}

/// Two devices can each add half of a loop (A waits on B, B waits on A). Drop
/// one link of every loop: the one with the greatest key.
fn break_dependency_cycles(s: &mut Snapshot) {
    loop {
        let mut edges: BTreeMap<String, Vec<(String, String)>> = BTreeMap::new();
        for (key, dep) in s.table(DEPENDENCIES) {
            if let (Some(p), Some(n)) = (text(dep, "predecessor"), text(dep, "successor")) {
                edges
                    .entry(p.to_owned())
                    .or_default()
                    .push((n.to_owned(), key.clone()));
            }
        }
        let Some(cycle) = find_cycle(&edges) else {
            return;
        };
        let worst = cycle.into_iter().max().expect("a cycle has an edge");
        s.table_mut(DEPENDENCIES).remove(&worst);
    }
}

/// The keys of the edges of some cycle, if there is one.
fn find_cycle(edges: &BTreeMap<String, Vec<(String, String)>>) -> Option<Vec<String>> {
    #[derive(Clone, Copy, PartialEq)]
    enum Mark {
        Open,
        Done,
    }
    fn visit(
        node: &str,
        edges: &BTreeMap<String, Vec<(String, String)>>,
        marks: &mut BTreeMap<String, Mark>,
        path: &mut Vec<(String, String)>,
    ) -> Option<Vec<String>> {
        marks.insert(node.to_owned(), Mark::Open);
        for (next, key) in edges.get(node).into_iter().flatten() {
            match marks.get(next.as_str()) {
                Some(Mark::Open) => {
                    // The cycle is the path from `next` on, plus this edge.
                    let start = path.iter().position(|(from, _)| from == next)?;
                    let mut keys: Vec<String> =
                        path[start..].iter().map(|(_, k)| k.clone()).collect();
                    keys.push(key.clone());
                    return Some(keys);
                }
                Some(Mark::Done) => {}
                None => {
                    path.push((node.to_owned(), key.clone()));
                    if let Some(found) = visit(next, edges, marks, path) {
                        return Some(found);
                    }
                    path.pop();
                }
            }
        }
        marks.insert(node.to_owned(), Mark::Done);
        None
    }
    let mut marks = BTreeMap::new();
    for node in edges.keys() {
        if !marks.contains_key(node.as_str())
            && let Some(found) = visit(node, edges, &mut marks, &mut Vec::new())
        {
            return Some(found);
        }
    }
    None
}

/// A pending todo waits on an open predecessor. One left waiting on nothing
/// (its predecessor was completed or deleted elsewhere) is released the way the
/// store releases it: to the tickler if it has a future show-from date,
/// otherwise active.
fn release_unblocked(s: &mut Snapshot, now: &str) {
    let open: BTreeSet<String> = s
        .table(TODOS)
        .iter()
        .filter(|(_, t)| text(t, "state") != Some("completed"))
        .map(|(uid, _)| uid.clone())
        .collect();
    let waiting: BTreeSet<String> = s
        .table(DEPENDENCIES)
        .values()
        .filter(|d| text(d, "predecessor").is_some_and(|p| open.contains(p)))
        .filter_map(|d| text(d, "successor").map(str::to_owned))
        .collect();
    for (uid, fields) in s.table_mut(TODOS).iter_mut() {
        if text(fields, "state") == Some("pending") && !waiting.contains(uid) {
            let later = text(fields, "show_from").is_some_and(|from| from >= now);
            set(fields, "state", if later { "deferred" } else { "active" });
            set(fields, "updated_at", now);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tracks_store::sync::dependency_key;

    fn now() -> Timestamp {
        "2026-03-11T15:30:45Z".parse().unwrap()
    }

    fn row(pairs: &[(&str, Value)]) -> Fields {
        pairs
            .iter()
            .map(|(k, v)| ((*k).to_owned(), v.clone()))
            .collect()
    }

    fn context(name: &str, created: &str) -> Fields {
        row(&[
            ("name", name.into()),
            ("position", 0.into()),
            ("state", "active".into()),
            ("created_at", created.into()),
            ("updated_at", created.into()),
        ])
    }

    fn todo(context: &str, state: &str) -> Fields {
        row(&[
            ("context", context.into()),
            ("project", Value::Null),
            ("recurring_todo", Value::Null),
            ("description", "do it".into()),
            ("state", state.into()),
            ("starred", 0.into()),
            ("completed_at", Value::Null),
            ("created_at", "2026-01-01T00:00:00Z".into()),
            ("updated_at", "2026-01-01T00:00:00Z".into()),
        ])
    }

    fn dep(s: &mut Snapshot, p: &str, n: &str) {
        s.table_mut(DEPENDENCIES).insert(
            dependency_key(p, n),
            row(&[("predecessor", p.into()), ("successor", n.into())]),
        );
    }

    #[test]
    fn same_named_contexts_merge_into_the_oldest() {
        let mut s = Snapshot::empty();
        s.table_mut(CONTEXTS)
            .insert("a".into(), context("Home", "2026-02-01T00:00:00Z"));
        s.table_mut(CONTEXTS)
            .insert("b".into(), context("home", "2026-01-01T00:00:00Z"));
        s.table_mut(TODOS).insert("t".into(), todo("a", "active"));
        let r = repair(&s, now());
        assert_eq!(r.table(CONTEXTS).keys().collect::<Vec<_>>(), ["b"]);
        assert_eq!(text(&r.table(TODOS)["t"], "context"), Some("b"));
    }

    #[test]
    fn a_todo_in_a_deleted_context_goes() {
        let mut s = Snapshot::empty();
        s.table_mut(TODOS)
            .insert("t".into(), todo("gone", "active"));
        assert!(repair(&s, now()).table(TODOS).is_empty());
    }

    #[test]
    fn state_and_completion_time_agree() {
        let mut s = Snapshot::empty();
        s.table_mut(CONTEXTS)
            .insert("c".into(), context("c", "2026-01-01T00:00:00Z"));
        let mut done = todo("c", "completed");
        set(&mut done, "updated_at", "2026-03-01T00:00:00Z");
        s.table_mut(TODOS).insert("done".into(), done);
        let mut reopened = todo("c", "active");
        set(&mut reopened, "completed_at", "2026-03-01T00:00:00Z");
        s.table_mut(TODOS).insert("open".into(), reopened);
        s.table_mut(TODOS)
            .insert("deferred".into(), todo("c", "deferred"));

        let r = repair(&s, now());
        let todos = r.table(TODOS);
        assert_eq!(
            text(&todos["done"], "completed_at"),
            Some("2026-03-01T00:00:00Z")
        );
        assert!(is_null(&todos["open"], "completed_at"));
        assert_eq!(text(&todos["deferred"], "state"), Some("active"));
    }

    #[test]
    fn dependency_loops_are_broken_and_waiting_todos_released() {
        let mut s = Snapshot::empty();
        s.table_mut(CONTEXTS)
            .insert("c".into(), context("c", "2026-01-01T00:00:00Z"));
        for t in ["a", "b"] {
            s.table_mut(TODOS).insert(t.into(), todo("c", "pending"));
        }
        dep(&mut s, "a", "b");
        dep(&mut s, "b", "a");
        let r = repair(&s, now());
        assert_eq!(
            r.table(DEPENDENCIES).keys().collect::<Vec<_>>(),
            [&dependency_key("a", "b")]
        );
        assert_eq!(text(&r.table(TODOS)["a"], "state"), Some("active"));
        assert_eq!(text(&r.table(TODOS)["b"], "state"), Some("pending"));
    }

    #[test]
    fn duplicate_recurring_instances_become_one() {
        let mut s = Snapshot::empty();
        s.table_mut(CONTEXTS)
            .insert("c".into(), context("c", "2026-01-01T00:00:00Z"));
        s.table_mut(RECURRING_TODOS).insert(
            "r".into(),
            row(&[
                ("context", "c".into()),
                ("description", "water plants".into()),
                ("target", "due_date".into()),
                ("period", "daily".into()),
                ("interval", 1.into()),
            ]),
        );
        for (uid, created) in [("x", "2026-03-02T00:00:00Z"), ("y", "2026-03-01T00:00:00Z")] {
            let mut t = todo("c", "active");
            set(&mut t, "recurring_todo", "r");
            set(&mut t, "due", "2026-03-12T00:00:00Z");
            set(&mut t, "created_at", created);
            s.table_mut(TODOS).insert(uid.into(), t);
        }
        let r = repair(&s, now());
        assert_eq!(r.table(TODOS).keys().collect::<Vec<_>>(), ["y"]);
    }

    #[test]
    fn repairing_twice_changes_nothing_more() {
        let mut s = Snapshot::empty();
        s.table_mut(CONTEXTS)
            .insert("a".into(), context("x", "2026-02-01T00:00:00Z"));
        s.table_mut(CONTEXTS)
            .insert("b".into(), context("X", "2026-01-01T00:00:00Z"));
        s.table_mut(TODOS)
            .insert("t".into(), todo("a", "completed"));
        let once = repair(&s, now());
        assert_eq!(repair(&once, now()), once);
    }
}
