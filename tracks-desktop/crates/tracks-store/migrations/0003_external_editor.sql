-- The command that opens a multi-line field in the user's own editor.
-- Empty means none is set.
ALTER TABLE preferences ADD COLUMN external_editor TEXT NOT NULL DEFAULT '';
