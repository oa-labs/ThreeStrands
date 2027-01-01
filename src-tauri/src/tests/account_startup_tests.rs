use super::{catalogued_mail_provider, startup_account_credentials};
use crate::{
    auth::{self, AuthConfig},
    db::Database,
    models::MailProviderKind,
};

#[test]
fn the_builtin_default_profile_starts_with_the_legacy_gmail_placeholder() {
    let database = Database::open_memory();
    let credentials = startup_account_credentials(&database, &AuthConfig::google_for_test(), true);
    assert_eq!(credentials.len(), 1);
    assert_eq!(credentials[0].0, auth::LEGACY_KEY);
    assert_eq!(credentials[0].1.mail_provider(), MailProviderKind::Gmail);
}

#[test]
fn a_new_named_profile_starts_no_mail_accounts_even_with_gmail_oauth_configured() {
    let database = Database::open_memory();
    assert!(
        startup_account_credentials(&database, &AuthConfig::google_for_test(), false).is_empty()
    );
}

#[test]
fn catalogued_accounts_start_through_their_recorded_provider() {
    let database = Database::open_memory();
    database
        .adopt_mail_account("work@example.com", MailProviderKind::Gmail)
        .unwrap();
    database
        .adopt_mail_account("home@example.com", MailProviderKind::Gmail)
        .unwrap();
    let credentials = startup_account_credentials(&database, &AuthConfig::google_for_test(), false);
    let started = credentials
        .iter()
        .map(|(key, auth)| (key.as_str(), auth.key(), auth.mail_provider()))
        .collect::<Vec<_>>();
    assert_eq!(
        started,
        [
            (
                "work@example.com",
                "work@example.com".to_string(),
                MailProviderKind::Gmail
            ),
            (
                "home@example.com",
                "home@example.com".to_string(),
                MailProviderKind::Gmail
            ),
        ]
    );
}

#[test]
fn nothing_starts_without_a_configured_oauth_app() {
    let database = Database::open_memory();
    assert!(startup_account_credentials(&database, &AuthConfig::default(), true).is_empty());
    database
        .adopt_mail_account("work@example.com", MailProviderKind::Gmail)
        .unwrap();
    assert!(startup_account_credentials(&database, &AuthConfig::default(), true).is_empty());
}

// Phase 2 Slice 5a INTENTIONALLY changes the previous contract that IMAP
// accounts are skipped at startup: they now have a real `MailProvider`, so
// a catalogued IMAP account enters the runtime registry and syncs. (The
// provider itself is built lazily at sync time from saved settings + the
// keychain password; an account missing those reports needs-reauth there,
// not here, so it still cannot block startup.) Unlike Gmail, an IMAP
// account needs no configured Google OAuth app to start.
#[test]
fn an_imap_account_now_enters_the_startup_registry() {
    let database = Database::open_memory();
    database
        .adopt_mail_account("imap@example.com", MailProviderKind::Imap)
        .unwrap();

    for config in [AuthConfig::default(), AuthConfig::google_for_test()] {
        let credentials = startup_account_credentials(&database, &config, false);
        let keys = credentials
            .iter()
            .map(|(key, _)| key.as_str())
            .collect::<Vec<_>>();
        assert_eq!(keys, ["imap@example.com"], "IMAP accounts now start");
        assert_eq!(credentials[0].1.mail_provider(), MailProviderKind::Imap);
    }
    assert_eq!(database.list_accounts().unwrap().len(), 1);
    assert_eq!(
        catalogued_mail_provider(&database, "imap@example.com").unwrap(),
        MailProviderKind::Imap
    );
}

#[test]
fn an_account_not_set_up_on_this_device_stays_out_of_the_startup_registry() {
    let database = Database::open_memory();
    database
        .adopt_mail_account("work@example.com", MailProviderKind::Gmail)
        .unwrap();
    database
        .adopt_mail_account("personal@example.com", MailProviderKind::Imap)
        .unwrap();
    database
        .disconnect_account_locally("personal@example.com")
        .unwrap();

    let credentials = startup_account_credentials(&database, &AuthConfig::google_for_test(), false);
    let keys = credentials
        .iter()
        .map(|(key, _)| key.as_str())
        .collect::<Vec<_>>();
    assert_eq!(keys, ["work@example.com"]);
    assert_eq!(
        database.list_accounts().unwrap().len(),
        2,
        "it stays in the catalog"
    );
    assert_eq!(database.primary_account_id(), "work@example.com");
}

// The companion to the above: an IMAP PRIMARY account no longer keeps
// Gmail accounts out of the registry — but now, under the new contract,
// the IMAP account starts alongside Gmail rather than being skipped.
#[test]
fn an_imap_primary_provider_starts_alongside_gmail() {
    let database = Database::open_memory();
    database
        .adopt_mail_account("imap@example.com", MailProviderKind::Imap)
        .unwrap();
    database
        .adopt_mail_account("work@example.com", MailProviderKind::Gmail)
        .unwrap();

    assert_eq!(database.primary_account_id(), "imap@example.com");
    let credentials = startup_account_credentials(&database, &AuthConfig::google_for_test(), false);
    let mut started: Vec<(&str, MailProviderKind)> = credentials
        .iter()
        .map(|(key, auth)| (key.as_str(), auth.mail_provider()))
        .collect();
    started.sort_by(|a, b| a.0.cmp(b.0));
    assert_eq!(
        started,
        [
            ("imap@example.com", MailProviderKind::Imap),
            ("work@example.com", MailProviderKind::Gmail),
        ],
        "both the IMAP primary and the Gmail account start"
    );
    assert_eq!(database.list_accounts().unwrap().len(), 2);
}

#[test]
fn an_account_with_an_unsupported_provider_is_skipped_without_blocking_others() {
    let database = Database::open_memory();
    database
        .adopt_mail_account("work@example.com", MailProviderKind::Gmail)
        .unwrap();
    database
        .adopt_mail_account("future@example.com", MailProviderKind::Gmail)
        .unwrap();
    database
            .test_with_connection(|connection| {
                connection.execute(
                    "UPDATE accounts SET provider = 'from-a-newer-build' WHERE email = 'future@example.com'",
                    [],
                )?;
                Ok(())
            })
            .unwrap();
    let credentials = startup_account_credentials(&database, &AuthConfig::google_for_test(), false);
    let keys = credentials
        .iter()
        .map(|(key, _)| key.as_str())
        .collect::<Vec<_>>();
    assert_eq!(keys, ["work@example.com"]);
    assert!(catalogued_mail_provider(&database, "future@example.com")
        .unwrap_err()
        .contains("unsupported mail provider"));
}

fn microsoft_imap_settings(email: &str) -> crate::provider::imap::ImapAccountSettings {
    crate::provider::imap::ImapAccountSettings {
        imap_host: "outlook.office365.com".into(),
        imap_port: 993,
        imap_security: crate::provider::imap::SecurityMode::ImplicitTls,
        imap_username: email.into(),
        smtp_host: "smtp.office365.com".into(),
        smtp_port: 587,
        smtp_security: crate::provider::imap::SecurityMode::StartTls,
        smtp_username: email.into(),
        mailbox_overrides: Default::default(),
        archive_mailbox: None,
        label_storage: crate::provider::imap::LabelStorage::Keywords,
        label_container: None,
        identities: vec![crate::provider::imap::Identity {
            address: email.into(),
            display_name: None,
            ..Default::default()
        }],
        pinned_fingerprints: Default::default(),
        server_saves_sent: false,
        attachment_download_mode: Default::default(),
        auth_method: crate::provider::imap::ImapAuthMethod::MicrosoftOAuth,
    }
}

#[test]
fn a_microsoft_oauth_imap_account_hydrates_alongside_password_imap() {
    let database = Database::open_memory();
    database
        .adopt_mail_account_with_client(
            "org@example.com",
            MailProviderKind::Imap,
            Some("org-client"),
        )
        .unwrap();
    database
        .save_imap_account_settings(
            "org@example.com",
            &microsoft_imap_settings("org@example.com"),
        )
        .unwrap();
    database
        .adopt_mail_account("password@example.com", MailProviderKind::Imap)
        .unwrap();

    let config = AuthConfig::microsoft_for_test();
    config
        .register_microsoft_client("org-client".into(), "contoso.onmicrosoft.com")
        .unwrap();
    // The Microsoft test config has no Google app; Gmail hydration has its
    // own coverage above and in the missing-client test below.
    let credentials = startup_account_credentials(&database, &config, false);
    let started: Vec<(&str, MailProviderKind)> = credentials
        .iter()
        .map(|(key, auth)| (key.as_str(), auth.mail_provider()))
        .collect();
    assert!(
        started.contains(&("org@example.com", MailProviderKind::Imap)),
        "{started:?}"
    );
    assert!(
        started.contains(&("password@example.com", MailProviderKind::Imap)),
        "{started:?}"
    );
    let org_auth = credentials
        .iter()
        .find(|(key, _)| key == "org@example.com")
        .unwrap()
        .1
        .clone();
    assert!(
        org_auth.credential().is_some(),
        "Microsoft IMAP starts on its OAuth credential, not a password"
    );
    assert_eq!(org_auth.key(), "org@example.com");
}

#[test]
fn a_microsoft_imap_account_without_its_entra_client_is_skipped_gracefully() {
    let database = Database::open_memory();
    database
        .adopt_mail_account_with_client(
            "org@example.com",
            MailProviderKind::Imap,
            Some("missing-client"),
        )
        .unwrap();
    database
        .save_imap_account_settings(
            "org@example.com",
            &microsoft_imap_settings("org@example.com"),
        )
        .unwrap();
    database
        .adopt_mail_account("gmail@example.com", MailProviderKind::Gmail)
        .unwrap();
    database
        .adopt_mail_account("password@example.com", MailProviderKind::Imap)
        .unwrap();

    let credentials = startup_account_credentials(&database, &AuthConfig::google_for_test(), false);
    let keys: Vec<&str> = credentials.iter().map(|(key, _)| key.as_str()).collect();
    assert_eq!(keys, ["gmail@example.com", "password@example.com"]);
}

#[test]
fn an_uncatalogued_address_is_treated_as_gmail() {
    let database = Database::open_memory();
    assert_eq!(
        catalogued_mail_provider(&database, "gone@example.com").unwrap(),
        MailProviderKind::Gmail
    );
}
