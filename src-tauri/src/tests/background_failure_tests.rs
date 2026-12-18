use super::{force_full_resync, log_failure};
use crate::{db::Database, storage_maintenance::run_storage_maintenance};

#[test]
fn log_failure_passes_through_success_and_absorbs_errors() {
    assert_eq!(log_failure("test step", Ok::<_, String>(7)), Some(7));
    assert_eq!(
        log_failure("test step", Err::<u8, _>("boom".to_string())),
        None
    );
}

#[test]
fn storage_maintenance_runs_every_step_cleanly_on_a_healthy_database() {
    let database = Database::open_memory();
    assert!(run_storage_maintenance(&database).is_empty());
}

#[test]
fn full_resync_after_recovery_tolerates_a_database_without_cursors() {
    let database = Database::open_memory();
    force_full_resync(&database);
    assert!(database.list_accounts().is_ok());
}

#[test]
fn full_resync_after_recovery_clears_every_accounts_cursor() {
    let database = Database::open_memory();
    for (email, cursor) in [
        ("work@example.com", "work-cursor"),
        ("personal@example.com", "personal-cursor"),
    ] {
        database.adopt_account(email).unwrap();
        database.finish_sync(email, cursor).unwrap();
        assert_eq!(database.cursor(email).unwrap().as_deref(), Some(cursor));
    }

    force_full_resync(&database);

    assert_eq!(database.list_accounts().unwrap().len(), 2);
    assert_eq!(database.cursor("work@example.com").unwrap(), None);
    assert_eq!(database.cursor("personal@example.com").unwrap(), None);
}
