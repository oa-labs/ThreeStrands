//! Fixtures shared by tests across the crate.

use crate::db::Database;
use crate::provider::imap::{ImapAccountSettings, ImapAuthMethod, LabelStorage, SecurityMode};

/// An in-memory database with `address` adopted as an account and set as the
/// compose identity: the starting point for draft and send tests.
pub fn database_with_account(address: &str) -> Database {
    let database = Database::open_memory();
    database.set_compose_identity(address).unwrap();
    database.adopt_account(address).unwrap();
    database
}

/// Plain IMAP/SMTP settings for a local test server: STARTTLS on both, no
/// label storage, no identities, no pins. Override only what a test cares
/// about with struct-update syntax:
/// `ImapAccountSettings { smtp_port, ..imap_settings() }`.
pub fn imap_settings() -> ImapAccountSettings {
    ImapAccountSettings {
        imap_host: "127.0.0.1".into(),
        imap_port: 1143,
        imap_security: SecurityMode::StartTls,
        imap_username: "me@proton.me".into(),
        smtp_host: "127.0.0.1".into(),
        smtp_port: 1025,
        smtp_security: SecurityMode::StartTls,
        smtp_username: "me@proton.me".into(),
        mailbox_overrides: Default::default(),
        archive_mailbox: None,
        label_storage: LabelStorage::None,
        label_container: None,
        identities: Vec::new(),
        pinned_fingerprints: Default::default(),
        server_saves_sent: false,
        attachment_download_mode: Default::default(),
        auth_method: ImapAuthMethod::Password,
    }
}
