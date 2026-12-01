-- Sync between devices. See SYNC_PLAN.md.
--
-- Rows that sync get a uid that is the same on every device. The integer id stays
-- the local key. A trigger fills in the uid, so inserts need not know about it.

ALTER TABLE contexts ADD COLUMN uid TEXT;
ALTER TABLE projects ADD COLUMN uid TEXT;
ALTER TABLE recurring_todos ADD COLUMN uid TEXT;
ALTER TABLE todos ADD COLUMN uid TEXT;
ALTER TABLE notes ADD COLUMN uid TEXT;

UPDATE contexts SET uid = lower(hex(randomblob(16)));
UPDATE projects SET uid = lower(hex(randomblob(16)));
UPDATE recurring_todos SET uid = lower(hex(randomblob(16)));
UPDATE todos SET uid = lower(hex(randomblob(16)));
UPDATE notes SET uid = lower(hex(randomblob(16)));

CREATE UNIQUE INDEX index_contexts_on_uid ON contexts (uid);
CREATE UNIQUE INDEX index_projects_on_uid ON projects (uid);
CREATE UNIQUE INDEX index_recurring_todos_on_uid ON recurring_todos (uid);
CREATE UNIQUE INDEX index_todos_on_uid ON todos (uid);
CREATE UNIQUE INDEX index_notes_on_uid ON notes (uid);

CREATE TRIGGER contexts_uid AFTER INSERT ON contexts WHEN NEW.uid IS NULL
BEGIN
    UPDATE contexts SET uid = lower(hex(randomblob(16))) WHERE id = NEW.id;
END;
CREATE TRIGGER projects_uid AFTER INSERT ON projects WHEN NEW.uid IS NULL
BEGIN
    UPDATE projects SET uid = lower(hex(randomblob(16))) WHERE id = NEW.id;
END;
CREATE TRIGGER recurring_todos_uid AFTER INSERT ON recurring_todos WHEN NEW.uid IS NULL
BEGIN
    UPDATE recurring_todos SET uid = lower(hex(randomblob(16))) WHERE id = NEW.id;
END;
CREATE TRIGGER todos_uid AFTER INSERT ON todos WHEN NEW.uid IS NULL
BEGIN
    UPDATE todos SET uid = lower(hex(randomblob(16))) WHERE id = NEW.id;
END;
CREATE TRIGGER notes_uid AFTER INSERT ON notes WHEN NEW.uid IS NULL
BEGIN
    UPDATE notes SET uid = lower(hex(randomblob(16))) WHERE id = NEW.id;
END;

-- Sync bookkeeping: the document heads SQLite last matched, the device id, and
-- what was last uploaded and downloaded.
CREATE TABLE sync_state (
    key   TEXT NOT NULL PRIMARY KEY,
    value TEXT NOT NULL
) STRICT;
