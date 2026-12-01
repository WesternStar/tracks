-- Settings for the desktop integration added in the first packaged release.

-- Take a backup once a day while the app is open, into backups/ beside the
-- database, and keep this many of them.
ALTER TABLE preferences ADD COLUMN backup_daily INTEGER NOT NULL DEFAULT 1
    CHECK (backup_daily IN (0, 1));
ALTER TABLE preferences ADD COLUMN backup_keep INTEGER NOT NULL DEFAULT 14
    CHECK (backup_keep >= 1);

-- Desktop notifications for todos due today and deferred todos coming back.
ALTER TABLE preferences ADD COLUMN notify_due INTEGER NOT NULL DEFAULT 1
    CHECK (notify_due IN (0, 1));

-- System-wide key combination that opens quick add, such as 'Ctrl+Alt+A'.
-- Empty means none.
ALTER TABLE preferences ADD COLUMN quick_add_hotkey TEXT NOT NULL DEFAULT '';

-- Closing the window hides it and leaves the app running in the tray.
ALTER TABLE preferences ADD COLUMN keep_in_tray INTEGER NOT NULL DEFAULT 0
    CHECK (keep_in_tray IN (0, 1));
