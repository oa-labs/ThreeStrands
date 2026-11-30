use super::*;
use crate::db::test_support::database;
use rusqlite::OptionalExtension;

#[test]
fn database_combinators_keep_sqlite_errors_typed_and_roll_back() {
    let database = database();
    let error = database
        .with_connection(|connection| {
            connection
                .execute("SELECT missing_database_table", [])
                .map(|_| ())
                .map_err(DatabaseError::from)
        })
        .unwrap_err();
    assert!(matches!(error, DatabaseError::Sqlite(_)));

    let result: DbResult<()> = database.with_transaction(|transaction| {
        transaction
            .execute(
                "INSERT INTO compose_settings(key, value) VALUES ('rollback-test', 'value')",
                [],
            )
            .map_err(DatabaseError::from)?;
        Err(DatabaseError::invalid("test rollback"))
    });
    assert!(matches!(result, Err(DatabaseError::Validation(_))));
    let present: Option<String> = database
        .connection()
        .unwrap()
        .query_row(
            "SELECT value FROM compose_settings WHERE key='rollback-test'",
            [],
            |row| row.get(0),
        )
        .optional()
        .unwrap();
    assert_eq!(present, None);
}

#[test]
fn rejected_input_and_missing_records_keep_distinct_categories() {
    let database = database();
    let missing = database
        .update_split_inbox("no-such-split", "Renamed")
        .unwrap_err();
    assert!(
        matches!(missing, DatabaseError::NotFound("Split inbox")),
        "{missing}"
    );
    assert_eq!(missing.to_string(), "Split inbox not found");

    let rejected = database
        .update_split_inbox("no-such-split", "  ")
        .unwrap_err();
    assert!(
        matches!(rejected, DatabaseError::Validation(_)),
        "{rejected}"
    );
    assert_eq!(rejected.to_string(), "Split inbox name cannot be empty");

    // The frontend still receives the user-facing sentence, unprefixed.
    assert_eq!(String::from(rejected), "Split inbox name cannot be empty");
}

mod template_copy {
    use super::*;

    fn snapshot(database: &Database) -> (Vec<String>, Vec<(String, String)>) {
        let connection = database.connection().unwrap();
        let pragmas = [
            "foreign_keys",
            "synchronous",
            "secure_delete",
            "busy_timeout",
            "wal_autocheckpoint",
            "journal_size_limit",
            "journal_mode",
            "user_version",
        ]
        .map(|name| {
            let value: rusqlite::types::Value = connection
                .query_row(&format!("PRAGMA {name}"), [], |row| row.get(0))
                .unwrap();
            format!("{name}={value:?}")
        })
        .to_vec();
        let mut statement = connection
            .prepare("SELECT name, sql FROM sqlite_master WHERE sql IS NOT NULL ORDER BY name")
            .unwrap();
        let schema = statement
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        (pragmas, schema)
    }

    #[test]
    fn a_copy_matches_a_freshly_migrated_database() {
        let fresh = Database::open_memory_migrating();
        let copy = Database::open_memory();
        assert_eq!(snapshot(&copy), snapshot(&fresh));
        for database in [&fresh, &copy] {
            let connection = database.connection().unwrap();
            let folded: String = connection
                .query_row("SELECT fold_case('MiXed')", [], |row| row.get(0))
                .unwrap();
            assert_eq!(folded, "mixed");
        }
        let count = |database: &Database| -> i64 {
            database
                .connection()
                .unwrap()
                .query_row("SELECT count(*) FROM threads", [], |row| row.get(0))
                .unwrap()
        };
        assert_eq!(count(&copy), count(&fresh));
    }

    #[test]
    fn copies_do_not_share_changes() {
        let first = Database::open_memory();
        let second = Database::open_memory();
        let before: i64 = second
            .connection()
            .unwrap()
            .query_row("SELECT count(*) FROM threads", [], |row| row.get(0))
            .unwrap();
        first
            .connection()
            .unwrap()
            .execute("DELETE FROM threads", [])
            .unwrap();
        let after: i64 = second
            .connection()
            .unwrap()
            .query_row("SELECT count(*) FROM threads", [], |row| row.get(0))
            .unwrap();
        assert_eq!(after, before);
        assert!(Database::open_memory().connection().is_ok());
    }
}
