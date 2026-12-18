use super::merge_sync_statuses;
use crate::models::SyncStatus;

fn status(
    last_successful_sync: Option<&str>,
    cursor: Option<&str>,
    pending_mutations: i64,
    error: Option<&str>,
) -> SyncStatus {
    SyncStatus {
        state: if error.is_some() { "error" } else { "idle" },
        last_successful_sync: last_successful_sync.map(str::to_string),
        cursor: cursor.map(str::to_string),
        pending_mutations,
        failed_mutations: vec![],
        quarantined_messages: vec![],
        error: error.map(str::to_string),
        fetch_errors: vec![],
    }
}

#[test]
fn keeps_each_accounts_fetch_errors_when_merging() {
    let mut failing = status(None, None, 0, Some("timed out"));
    failing.fetch_errors = vec![crate::models::AccountSyncError {
        account_id: "second@example.com".into(),
        error: "timed out".into(),
    }];
    let merged = merge_sync_statuses(
        vec![
            (
                "first@example.com".into(),
                status(Some("2026-09-18T12:00:00Z"), None, 0, None),
            ),
            ("second@example.com".into(), failing),
        ],
        vec![],
    );
    assert_eq!(merged.fetch_errors.len(), 1);
    assert_eq!(merged.fetch_errors[0].account_id, "second@example.com");
}

#[test]
fn combines_every_accounts_sync_state_and_labels_errors() {
    let merged = merge_sync_statuses(
        vec![
            (
                "first@example.com".into(),
                status(Some("2026-09-18T12:00:00Z"), Some("101"), 1, None),
            ),
            (
                "second@example.com".into(),
                status(
                    Some("2026-09-18T12:05:00Z"),
                    Some("202"),
                    2,
                    Some("token expired"),
                ),
            ),
        ],
        vec![],
    );

    assert_eq!(merged.state, "error");
    assert_eq!(
        merged.last_successful_sync.as_deref(),
        Some("2026-09-18T12:05:00Z")
    );
    assert_eq!(merged.cursor, None, "a merged cursor would be misleading");
    assert_eq!(merged.pending_mutations, 3);
    assert_eq!(
        merged.error.as_deref(),
        Some("second@example.com: token expired")
    );
}

#[test]
fn preserves_the_cursor_for_a_single_account() {
    let merged = merge_sync_statuses(
        vec![(
            "only@example.com".into(),
            status(Some("2026-09-18T12:00:00Z"), Some("101"), 0, None),
        )],
        vec![],
    );

    assert_eq!(merged.state, "idle");
    assert_eq!(merged.cursor.as_deref(), Some("101"));
}
