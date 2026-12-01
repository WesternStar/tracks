-- Tracks Desktop schema, version 1.
--
-- Single user: no users table and no user_id columns.
-- Timestamps are UTC text, 'YYYY-MM-DDTHH:MM:SSZ' (fixed width so text order is
-- time order). Booleans are 0/1.

-- Marks the file as a Tracks database ('TRKS'), so a restore can refuse
-- anything else.
PRAGMA application_id = 1414679379;

CREATE TABLE contexts (
    id         INTEGER PRIMARY KEY,
    name       TEXT    NOT NULL UNIQUE COLLATE NOCASE
                       CHECK (length(trim(name)) > 0 AND length(name) <= 255),
    position   INTEGER NOT NULL DEFAULT 0,
    state      TEXT    NOT NULL DEFAULT 'active'
                       CHECK (state IN ('active', 'hidden', 'closed')),
    created_at TEXT    NOT NULL,
    updated_at TEXT    NOT NULL
) STRICT;

CREATE INDEX index_contexts_on_state_and_position ON contexts (state, position);

CREATE TABLE projects (
    id                 INTEGER PRIMARY KEY,
    name               TEXT    NOT NULL UNIQUE
                               CHECK (length(trim(name)) > 0 AND length(name) <= 255),
    description        TEXT,
    position           INTEGER NOT NULL DEFAULT 0,
    state              TEXT    NOT NULL DEFAULT 'active'
                               CHECK (state IN ('active', 'hidden', 'completed')),
    default_context_id INTEGER REFERENCES contexts (id) ON DELETE SET NULL,
    default_tags       TEXT,
    completed_at       TEXT,
    last_reviewed      TEXT,
    created_at         TEXT    NOT NULL,
    updated_at         TEXT    NOT NULL
) STRICT;

CREATE INDEX index_projects_on_state_and_position ON projects (state, position);

CREATE TABLE recurring_todos (
    id                    INTEGER PRIMARY KEY,
    context_id            INTEGER NOT NULL REFERENCES contexts (id) ON DELETE CASCADE,
    project_id            INTEGER REFERENCES projects (id) ON DELETE SET NULL,
    description           TEXT    NOT NULL
                                  CHECK (length(trim(description)) > 0
                                         AND length(description) <= 100),
    notes                 TEXT    CHECK (length(notes) <= 60000),
    state                 TEXT    NOT NULL DEFAULT 'active'
                                  CHECK (state IN ('active', 'completed')),

    -- When the series runs.
    start_from            TEXT,
    ends_on               TEXT    NOT NULL DEFAULT 'no_end_date'
                                  CHECK (ends_on IN ('no_end_date', 'ends_on_number_of_times',
                                                     'ends_on_end_date')),
    end_date              TEXT,
    number_of_occurrences INTEGER CHECK (number_of_occurrences > 0),
    occurrences_count     INTEGER NOT NULL DEFAULT 0,

    -- What each generated todo gets.
    target                TEXT    NOT NULL CHECK (target IN ('due_date', 'show_from_date')),
    show_from_delta       INTEGER,
    show_always           INTEGER NOT NULL DEFAULT 0 CHECK (show_always IN (0, 1)),

    -- The pattern. See the mapping table in RUST_DESKTOP_PLAN.md section 2 for
    -- the Rails column each of these replaces.
    period                TEXT    NOT NULL
                                  CHECK (period IN ('daily', 'weekly', 'monthly', 'yearly')),
    interval              INTEGER CHECK (interval > 0),
    only_work_days        INTEGER NOT NULL DEFAULT 0 CHECK (only_work_days IN (0, 1)),
    -- Seven characters, Sunday first; a space means "not on this day".
    weekdays              TEXT    CHECK (length(weekdays) = 7),
    -- 0 = a fixed day of the month, 1 = "the Xth weekday".
    by_weekday            INTEGER NOT NULL DEFAULT 0 CHECK (by_weekday IN (0, 1)),
    day_of_month          INTEGER CHECK (day_of_month BETWEEN 1 AND 31),
    month                 INTEGER CHECK (month BETWEEN 1 AND 12),
    -- 1-4, or 5 for "last".
    ordinal               INTEGER CHECK (ordinal BETWEEN 1 AND 5),
    -- 0 = Sunday.
    weekday               INTEGER CHECK (weekday BETWEEN 0 AND 6),

    completed_at          TEXT,
    created_at            TEXT    NOT NULL,
    updated_at            TEXT    NOT NULL,

    CHECK (ends_on <> 'ends_on_number_of_times' OR number_of_occurrences IS NOT NULL),
    CHECK (ends_on <> 'ends_on_end_date' OR end_date IS NOT NULL),
    CHECK ((state = 'completed') = (completed_at IS NOT NULL)),

    CHECK (period <> 'daily' OR only_work_days = 1 OR interval IS NOT NULL),
    CHECK (period <> 'weekly' OR (interval IS NOT NULL AND weekdays IS NOT NULL
                                  AND trim(weekdays) <> '')),
    CHECK (period <> 'monthly' OR interval IS NOT NULL),
    CHECK (period <> 'yearly' OR month IS NOT NULL),
    CHECK (period NOT IN ('monthly', 'yearly')
           OR (by_weekday = 0 AND day_of_month IS NOT NULL)
           OR (by_weekday = 1 AND ordinal IS NOT NULL AND weekday IS NOT NULL))
) STRICT;

CREATE INDEX index_recurring_todos_on_state ON recurring_todos (state);
CREATE INDEX index_recurring_todos_on_context_id ON recurring_todos (context_id);
CREATE INDEX index_recurring_todos_on_project_id ON recurring_todos (project_id);

CREATE TABLE todos (
    id                INTEGER PRIMARY KEY,
    context_id        INTEGER NOT NULL REFERENCES contexts (id) ON DELETE CASCADE,
    project_id        INTEGER REFERENCES projects (id) ON DELETE CASCADE,
    description       TEXT    NOT NULL
                              CHECK (length(trim(description)) > 0 AND length(description) <= 300),
    notes             TEXT    CHECK (length(notes) <= 60000),
    state             TEXT    NOT NULL DEFAULT 'active'
                              CHECK (state IN ('active', 'deferred', 'pending', 'completed')),
    starred           INTEGER NOT NULL DEFAULT 0 CHECK (starred IN (0, 1)),
    due               TEXT,
    show_from         TEXT,
    completed_at      TEXT,
    recurring_todo_id INTEGER REFERENCES recurring_todos (id) ON DELETE SET NULL,
    created_at        TEXT    NOT NULL,
    updated_at        TEXT    NOT NULL,

    CHECK (state <> 'deferred' OR show_from IS NOT NULL),
    CHECK ((state = 'completed') = (completed_at IS NOT NULL))
) STRICT;

CREATE INDEX index_todos_on_state ON todos (state);
CREATE INDEX index_todos_on_context_id ON todos (context_id);
CREATE INDEX index_todos_on_project_id ON todos (project_id);
CREATE INDEX index_todos_on_due ON todos (due);
CREATE INDEX index_todos_on_show_from ON todos (show_from);
CREATE INDEX index_todos_on_completed_at ON todos (completed_at);
CREATE INDEX index_todos_on_recurring_todo_id ON todos (recurring_todo_id);

-- A successor is blocked until every predecessor is completed.
CREATE TABLE dependencies (
    predecessor_id INTEGER NOT NULL REFERENCES todos (id) ON DELETE CASCADE,
    successor_id   INTEGER NOT NULL REFERENCES todos (id) ON DELETE CASCADE,
    PRIMARY KEY (predecessor_id, successor_id),
    CHECK (predecessor_id <> successor_id)
) STRICT, WITHOUT ROWID;

CREATE INDEX index_dependencies_on_successor_id ON dependencies (successor_id);

CREATE TABLE notes (
    id         INTEGER PRIMARY KEY,
    project_id INTEGER NOT NULL REFERENCES projects (id) ON DELETE CASCADE,
    body       TEXT    NOT NULL,
    created_at TEXT    NOT NULL,
    updated_at TEXT    NOT NULL
) STRICT;

CREATE INDEX index_notes_on_project_id ON notes (project_id);

CREATE TABLE tags (
    id         INTEGER PRIMARY KEY,
    name       TEXT    NOT NULL UNIQUE COLLATE NOCASE CHECK (length(trim(name)) > 0),
    created_at TEXT    NOT NULL,
    updated_at TEXT    NOT NULL
) STRICT;

CREATE TABLE todo_tags (
    todo_id INTEGER NOT NULL REFERENCES todos (id) ON DELETE CASCADE,
    tag_id  INTEGER NOT NULL REFERENCES tags (id) ON DELETE CASCADE,
    PRIMARY KEY (todo_id, tag_id)
) STRICT, WITHOUT ROWID;

CREATE INDEX index_todo_tags_on_tag_id ON todo_tags (tag_id);

CREATE TABLE recurring_todo_tags (
    recurring_todo_id INTEGER NOT NULL REFERENCES recurring_todos (id) ON DELETE CASCADE,
    tag_id            INTEGER NOT NULL REFERENCES tags (id) ON DELETE CASCADE,
    PRIMARY KEY (recurring_todo_id, tag_id)
) STRICT, WITHOUT ROWID;

CREATE INDEX index_recurring_todo_tags_on_tag_id ON recurring_todo_tags (tag_id);

-- File bytes live in the app data directory, named by id.
CREATE TABLE attachments (
    id           INTEGER PRIMARY KEY,
    todo_id      INTEGER NOT NULL REFERENCES todos (id) ON DELETE CASCADE,
    file_name    TEXT    NOT NULL,
    content_type TEXT,
    file_size    INTEGER NOT NULL CHECK (file_size >= 0),
    created_at   TEXT    NOT NULL,
    updated_at   TEXT    NOT NULL
) STRICT;

CREATE INDEX index_attachments_on_todo_id ON attachments (todo_id);

-- Exactly one row, created here with the defaults.
CREATE TABLE preferences (
    id                                 INTEGER PRIMARY KEY CHECK (id = 1),
    date_format                        TEXT    NOT NULL DEFAULT '%d/%m/%Y',
    title_date_format                  TEXT    NOT NULL DEFAULT '%A, %d %B %Y',
    -- IANA zone name.
    time_zone                          TEXT    NOT NULL DEFAULT 'UTC',
    -- 0 = Sunday.
    week_starts                        INTEGER NOT NULL DEFAULT 0 CHECK (week_starts BETWEEN 0 AND 6),
    show_number_completed              INTEGER NOT NULL DEFAULT 5 CHECK (show_number_completed >= 0),
    staleness_starts                   INTEGER NOT NULL DEFAULT 7 CHECK (staleness_starts >= 0),
    review_period                      INTEGER NOT NULL DEFAULT 14 CHECK (review_period > 0),
    due_style                          INTEGER NOT NULL DEFAULT 0 CHECK (due_style IN (0, 1)),
    verbose_action_descriptors         INTEGER NOT NULL DEFAULT 0
                                               CHECK (verbose_action_descriptors IN (0, 1)),
    show_project_on_todo_done          INTEGER NOT NULL DEFAULT 0
                                               CHECK (show_project_on_todo_done IN (0, 1)),
    show_completed_projects_in_sidebar INTEGER NOT NULL DEFAULT 1
                                               CHECK (show_completed_projects_in_sidebar IN (0, 1)),
    show_hidden_projects_in_sidebar    INTEGER NOT NULL DEFAULT 1
                                               CHECK (show_hidden_projects_in_sidebar IN (0, 1)),
    show_hidden_contexts_in_sidebar    INTEGER NOT NULL DEFAULT 1
                                               CHECK (show_hidden_contexts_in_sidebar IN (0, 1)),
    locale                             TEXT,
    theme                              TEXT
) STRICT;

INSERT INTO preferences (id) VALUES (1);
