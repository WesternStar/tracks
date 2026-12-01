//! Schema migrations, embedded in the binary and applied in order.
//!
//! Never edit a migration that has shipped; add a new one.

use rusqlite::Connection;
use rusqlite_migration::{M, Migrations};

/// The schema version this build of the app works with. One per migration.
pub(crate) const LATEST_VERSION: i64 = 4;

fn migrations() -> Migrations<'static> {
    Migrations::new(vec![
        M::up(include_str!("../migrations/0001_initial.sql")),
        M::up(include_str!("../migrations/0002_desktop_settings.sql")),
        M::up(include_str!("../migrations/0003_external_editor.sql")),
        M::up(include_str!("../migrations/0004_sync.sql")),
    ])
}

pub(crate) fn migrate(conn: &mut Connection) -> Result<(), rusqlite_migration::Error> {
    migrations().to_latest(conn)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn migrations_are_well_formed() {
        migrations().validate().unwrap();
    }

    #[test]
    fn latest_version_matches_the_migration_list() {
        let mut conn = Connection::open_in_memory().unwrap();
        migrate(&mut conn).unwrap();
        let version: i64 = conn
            .pragma_query_value(None, "user_version", |row| row.get(0))
            .unwrap();
        assert_eq!(
            version, LATEST_VERSION,
            "update LATEST_VERSION when adding a migration"
        );
    }

    /// A database from before the desktop settings keeps its data and gains
    /// the new settings with their defaults.
    #[test]
    fn a_version_1_database_upgrades_in_place() {
        let mut conn = Connection::open_in_memory().unwrap();
        Migrations::new(vec![M::up(include_str!("../migrations/0001_initial.sql"))])
            .to_latest(&mut conn)
            .unwrap();
        conn.execute("UPDATE preferences SET time_zone = 'Europe/Paris'", [])
            .unwrap();
        conn.execute(
            "INSERT INTO contexts (name, position, created_at, updated_at)
             VALUES ('desk', 1, '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')",
            [],
        )
        .unwrap();

        migrate(&mut conn).unwrap();
        let (zone, keep, daily, key): (String, i64, bool, String) = conn
            .query_row(
                "SELECT time_zone, backup_keep, backup_daily, quick_add_hotkey FROM preferences",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )
            .unwrap();
        assert_eq!(
            (zone.as_str(), keep, daily, key.as_str()),
            ("Europe/Paris", 14, true, "")
        );
        let contexts: i64 = conn
            .query_row("SELECT count(*) FROM contexts", [], |row| row.get(0))
            .unwrap();
        assert_eq!(contexts, 1);
    }
}
