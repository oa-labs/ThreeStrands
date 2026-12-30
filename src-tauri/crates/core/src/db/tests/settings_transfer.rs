use super::*;
use crate::db::test_support::database;
use crate::transfer::{TransferAccount, TransferSnippet, TransferSplitInbox};

#[test]
fn import_transfer_preserves_local_credentials_and_marks_new_accounts_for_connection() {
    let database = database();
    database.adopt_account("connected@example.com").unwrap();
    database
        .create_split_inbox("Old rule", "domain", "old.example", "connected@example.com")
        .unwrap();

    database
        .import_transfer_data(
            TransferImportData {
                accounts: &[
                    TransferAccount {
                        email: "new@example.com".to_string(),
                        nickname: Some("Personal".to_string()),
                        display_name: Some("New account".to_string()),
                        color: "#123456".to_string(),
                        provider: "gmail".to_string(),
                        sort_order: 0,
                        imap: None,
                        imap_label_bindings: Vec::new(),
                        gmail_imap_converted: false,
                    },
                    TransferAccount {
                        email: "connected@example.com".to_string(),
                        nickname: Some("Work".to_string()),
                        display_name: Some("Connected account".to_string()),
                        color: "#654321".to_string(),
                        provider: "gmail".to_string(),
                        sort_order: 1,
                        imap: None,
                        imap_label_bindings: Vec::new(),
                        gmail_imap_converted: false,
                    },
                ],
                split_inboxes: &[TransferSplitInbox {
                    id: "imported-split".to_string(),
                    name: "Imported rule".to_string(),
                    match_kind: "pattern".to_string(),
                    match_value: "newsletter".to_string(),
                    sort_order: 0,
                    created_at: "2026-03-06T00:00:00Z".to_string(),
                    account_id: "new@example.com".to_string(),
                    label_bindings: Vec::new(),
                }],
                snippets: &[TransferSnippet {
                    id: "imported-snippet".to_string(),
                    name: "Imported snippet".to_string(),
                    body: "Body".to_string(),
                    created_at: "2026-03-06T00:00:00Z".to_string(),
                }],
                contacts: &[],
                retention_days: Some(90),
                ..Default::default()
            },
            &Default::default(),
        )
        .unwrap();

    assert_eq!(
        database
            .get_account("new@example.com")
            .unwrap()
            .unwrap()
            .nickname
            .as_deref(),
        Some("Personal")
    );
    assert_eq!(
        database
            .get_account("connected@example.com")
            .unwrap()
            .unwrap()
            .nickname
            .as_deref(),
        Some("Work")
    );
    assert_eq!(
        database
            .get_account("connected@example.com")
            .unwrap()
            .unwrap()
            .status,
        "connected"
    );
    assert_eq!(
        database
            .get_account("new@example.com")
            .unwrap()
            .unwrap()
            .status,
        "needs_reauth"
    );
    let splits = database.list_split_inboxes().unwrap();
    assert_eq!(splits.len(), 1);
    assert_eq!(splits[0].name, "Imported rule");
    let snippets = database.list_snippets().unwrap();
    assert_eq!(snippets.len(), 1);
    assert_eq!(snippets[0].name, "Imported snippet");
    assert_eq!(database.retention_days().unwrap(), Some(90));
}

#[test]
fn importing_retention_replaces_a_new_installations_default_including_forever() {
    for choice in [None, Some(30), Some(90), Some(365)] {
        let database = Database::open_memory();
        assert_eq!(database.retention_days().unwrap(), Some(90));
        assert_eq!(database.chosen_retention_days().unwrap(), None);
        database
            .import_transfer_data(
                TransferImportData {
                    retention_days: choice,
                    ..Default::default()
                },
                &Default::default(),
            )
            .unwrap();
        assert_eq!(database.retention_days().unwrap(), choice);
        assert_eq!(database.chosen_retention_days().unwrap(), choice);
    }
}

#[test]
fn import_sets_up_only_the_chosen_accounts_and_never_disconnects_one() {
    let database = database();
    database.adopt_account("connected@example.com").unwrap();
    database.adopt_account("available@example.com").unwrap();
    database
        .disconnect_account_locally("available@example.com")
        .unwrap();
    let account = |email: &str| TransferAccount {
        email: email.to_string(),
        nickname: None,
        display_name: None,
        color: "#123456".to_string(),
        provider: "imap".to_string(),
        sort_order: 0,
        imap: None,
        imap_label_bindings: Vec::new(),
        gmail_imap_converted: false,
    };
    let not_here = ["skipped@example.com", "connected@example.com"]
        .map(str::to_string)
        .into_iter()
        .collect();

    database
        .import_transfer_data(
            TransferImportData {
                accounts: &[
                    account("chosen@example.com"),
                    account("Skipped@example.com"),
                    account("connected@example.com"),
                    account("available@example.com"),
                ],
                ..Default::default()
            },
            &not_here,
        )
        .unwrap();

    let here = |email: &str| database.get_account(email).unwrap().unwrap().on_this_device;
    assert!(here("chosen@example.com"));
    assert!(
        !here("Skipped@example.com"),
        "an unchosen account is listed as available"
    );
    assert!(
        here("connected@example.com"),
        "leaving out a set-up account does not disconnect it"
    );
    assert_eq!(
        database
            .get_account("connected@example.com")
            .unwrap()
            .unwrap()
            .status,
        "connected"
    );
    assert!(
        here("available@example.com"),
        "choosing an available account sets it up here"
    );
    assert_eq!(
        database.list_accounts().unwrap().len(),
        4,
        "every account stays in the catalog"
    );
}

#[test]
fn a_late_settings_failure_rolls_back_every_imported_feature() {
    use crate::db::test_support::table_rows;
    use crate::transfer::{TransferContact, TransferContactGroup};

    // Both retention paths run after every other feature has been imported.
    for retention in [Some(90), None] {
        let database = database();
        database.adopt_account("connected@example.com").unwrap();
        database
            .create_split_inbox(
                "Original rule",
                "domain",
                "old.example",
                "connected@example.com",
            )
            .unwrap();
        database
            .create_snippet("Original snippet", "Original body")
            .unwrap();
        database
            .create_contact_group(
                "Original group",
                &[],
                &["old@example.com".into()],
                None,
                None,
            )
            .unwrap();
        database
            .adopt_calendar_account("local-cal@example.com")
            .unwrap();
        database
            .set_calendar_selection("local-cal@example.com", &["local-cal@example.com".into()])
            .unwrap();
        database.set_retention_days(Some(30)).unwrap();
        database
            .set_signing_preference("connected@example.com", "connected@example.com", true, None)
            .unwrap();

        let source = Database::open_memory();
        source.adopt_account("new@example.com").unwrap();
        source.adopt_account("connected@example.com").unwrap();
        source
            .create_split_inbox("Imported rule", "domain", "new.example", "new@example.com")
            .unwrap();
        source
            .create_snippet("Imported snippet", "Imported body")
            .unwrap();
        source
            .create_contact_group(
                "Imported group",
                &[],
                &["new-contact@example.com".into()],
                None,
                None,
            )
            .unwrap();
        let accounts: Vec<TransferAccount> = source
            .list_accounts()
            .unwrap()
            .into_iter()
            .map(Into::into)
            .collect();
        let splits: Vec<TransferSplitInbox> = source
            .list_split_inboxes()
            .unwrap()
            .into_iter()
            .map(Into::into)
            .collect();
        let snippets: Vec<TransferSnippet> = source
            .list_snippets()
            .unwrap()
            .into_iter()
            .map(Into::into)
            .collect();
        let contacts: Vec<TransferContact> = source
            .list_contact_profiles("", 100)
            .unwrap()
            .into_iter()
            .map(Into::into)
            .collect();
        let groups: Vec<TransferContactGroup> = source
            .list_contact_groups()
            .unwrap()
            .into_iter()
            .map(Into::into)
            .collect();
        let calendar_accounts = vec![crate::transfer::TransferCalendarAccount {
            email: "imported-cal@example.com".to_string(),
            provider: "google".to_string(),
            sort_order: 0,
            calendar_ids: Some(vec!["imported-cal@example.com".to_string()]),
            availability_calendar_ids: None,
        }];
        assert_eq!(contacts.len(), 1);
        assert_eq!(groups.len(), 1);
        let signing_preferences = vec![crate::db::SigningPreference {
            account_id: "new@example.com".to_string(),
            address: "new@example.com".to_string(),
            sign_by_default: true,
            certificate_fingerprint: None,
        }];

        let tables = [
            "accounts",
            "split_inboxes",
            "snippets",
            "contacts",
            "contact_addresses",
            "contact_groups",
            "contact_group_members",
            "calendar_accounts",
            "calendar_selections",
            "compose_settings",
            "signing_preferences",
        ];
        let before: Vec<_> = tables
            .iter()
            .map(|table| table_rows(&database, table))
            .collect();
        let trigger = if retention.is_some() {
            "CREATE TEMP TRIGGER fail_import BEFORE INSERT ON compose_settings
             WHEN NEW.key = 'retention_days'
             BEGIN SELECT RAISE(ABORT, 'late settings failure'); END;"
        } else {
            "CREATE TEMP TRIGGER fail_import BEFORE DELETE ON compose_settings
             WHEN OLD.key = 'retention_days'
             BEGIN SELECT RAISE(ABORT, 'late settings failure'); END;"
        };
        database
            .connection()
            .unwrap()
            .execute_batch(trigger)
            .unwrap();
        let import = || {
            database.import_transfer_data(
                TransferImportData {
                    accounts: &accounts,
                    split_inboxes: &splits,
                    snippets: &snippets,
                    contacts: &contacts,
                    contact_groups: Some(&groups),
                    calendar_accounts: &calendar_accounts,
                    retention_days: retention,
                    signing_preferences: Some(&signing_preferences),
                    ..Default::default()
                },
                &Default::default(),
            )
        };
        let error = import().unwrap_err();
        assert!(matches!(error, crate::db::DatabaseError::Sqlite(_)));
        assert!(error.to_string().contains("late settings failure"));
        let after: Vec<_> = tables
            .iter()
            .map(|table| table_rows(&database, table))
            .collect();
        assert_eq!(
            after, before,
            "a failed import must preserve all destination records"
        );

        database
            .connection()
            .unwrap()
            .execute_batch("DROP TRIGGER fail_import")
            .unwrap();
        import().unwrap();
        assert_eq!(database.retention_days().unwrap(), retention);
        assert_eq!(
            database.list_snippets().unwrap()[0].name,
            "Imported snippet"
        );
        assert_eq!(
            database.list_contact_groups().unwrap()[0].name,
            "Imported group"
        );
        assert_eq!(
            database
                .get_account("connected@example.com")
                .unwrap()
                .unwrap()
                .status,
            "connected"
        );
        assert_eq!(
            database
                .get_account("new@example.com")
                .unwrap()
                .unwrap()
                .status,
            "needs_reauth"
        );
        let imported_cal = database
            .get_calendar_account("imported-cal@example.com")
            .unwrap()
            .unwrap();
        assert_eq!(imported_cal.status, "needs_reauth");
        assert_eq!(
            database
                .calendar_selection("imported-cal@example.com")
                .unwrap(),
            Some(vec!["imported-cal@example.com".to_string()])
        );
        assert_eq!(
            database
                .calendar_selection("local-cal@example.com")
                .unwrap(),
            Some(vec!["local-cal@example.com".to_string()])
        );
    }
}
