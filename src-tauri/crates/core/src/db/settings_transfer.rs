//! Atomic application of native settings transfers across feature tables.
//! This orchestrator keeps one transaction and calls each feature module's
//! import row functions on it; none of them takes the connection lock or
//! commits on its own.

use super::{
    accounts, compose_settings, contact_groups, contacts, sender_rules, signatures,
    signing_preferences, snippets, split_inboxes, Database, DbResult, SigningPreference,
};
use crate::transfer::{
    TransferAccount, TransferBlockedSender, TransferContact, TransferContactGroup,
    TransferSenderRule, TransferSnippet, TransferSplitInbox,
};
use chrono::Utc;

/// The transfer rows to apply in [`Database::import_transfer_data`].
///
/// The `Option` fields (`contact_groups`, `sender_rules`,
/// `blocked_senders`, `signatures`, `signing_preferences`) mean "the bundle
/// had none to offer", so `None` preserves this device's existing rows
/// instead of replacing them with an empty set.
#[derive(Clone, Copy, Default)]
pub struct TransferImportData<'a> {
    pub accounts: &'a [TransferAccount],
    pub split_inboxes: &'a [TransferSplitInbox],
    pub snippets: &'a [TransferSnippet],
    pub contacts: &'a [TransferContact],
    pub contact_groups: Option<&'a [TransferContactGroup]>,
    pub sender_rules: Option<&'a [TransferSenderRule]>,
    pub blocked_senders: Option<&'a [TransferBlockedSender]>,
    pub calendar_accounts: &'a [crate::transfer::TransferCalendarAccount],
    pub retention_days: Option<i64>,
    pub signatures: Option<&'a crate::signatures::SignatureLibrary>,
    pub signing_preferences: Option<&'a [SigningPreference]>,
}

impl Database {
    /// Applies the native portion of a settings transfer atomically. Existing
    /// destination accounts keep their connection status because their
    /// keychain credentials are deliberately not part of the transfer. An
    /// account seen only in the imported file is created as `needs_reauth`.
    ///
    /// `not_here` holds lowercased emails the user chose not to set up on
    /// this device; keys are already lowercased by the caller.
    pub fn import_transfer_data(
        &self,
        data: TransferImportData<'_>,
        not_here: &std::collections::HashSet<String>,
    ) -> DbResult<()> {
        let TransferImportData {
            accounts,
            split_inboxes,
            snippets,
            contacts,
            contact_groups,
            sender_rules,
            blocked_senders,
            calendar_accounts,
            retention_days,
            signatures,
            signing_preferences,
        } = data;
        let sync_signatures = signatures.is_some() && self.replicated_sync_active()?;
        self.with_transaction(|transaction| {
            accounts::shift_account_order(transaction, accounts.len() as i64)?;
            let connected_at = Utc::now().to_rfc3339();
            for account in accounts {
                accounts::upsert_imported_account(
                    transaction,
                    account,
                    &connected_at,
                    !not_here.contains(&account.email.to_ascii_lowercase()),
                )?;
                // An IMAP account carries its non-secret server settings
                // (format version 5). Persist them so a reconnect after the
                // password is re-entered has the host/port/pins ready. A V4
                // export, and every Gmail account, has `imap: None` and writes
                // nothing here. The password is never in the transfer.
                if let Some(imap) = &account.imap {
                    super::imap::label_edits::retire_changed_connection_bindings(
                        transaction,
                        &account.email,
                        imap,
                    )?;
                    super::imap::write_settings_row(transaction, &account.email, imap)?;
                    if account.gmail_imap_converted {
                        transaction.execute(
                            "UPDATE accounts SET gmail_imap_converted=1 WHERE email=?1 AND provider='imap'",
                            [&account.email],
                        )?;
                    }
                    super::imap::label_edits::import_bindings(
                        transaction,
                        &account.email,
                        &account.imap_label_bindings,
                    )?;
                }
            }

            // Calendar accounts merge by address like mail accounts: a new
            // one waits here for reconnect, an existing one keeps its
            // connection. An export with none (from before calendar
            // accounts) changes nothing here.
            for account in calendar_accounts {
                super::calendar_accounts::upsert_imported_calendar_account(
                    transaction,
                    account,
                    &connected_at,
                )?;
            }

            split_inboxes::delete_all_split_inboxes(transaction)?;
            for split in split_inboxes {
                split_inboxes::insert_split_inbox_row(
                    transaction,
                    split_inboxes::SplitInboxRow {
                        id: &split.id,
                        name: &split.name,
                        match_kind: &split.match_kind,
                        match_value: &split.match_value,
                        sort_order: split.sort_order,
                        created_at: &split.created_at,
                        account_id: &split.account_id,
                    },
                )?;
                for binding in &split.label_bindings {
                    split_inboxes::bind_split_label(transaction, &split.id, &split.match_value,
                        &binding.provider, binding.label_id.as_deref())?;
                }
            }

            snippets::delete_all_snippets(transaction)?;
            for snippet in snippets {
                snippets::insert_snippet_row(
                    transaction,
                    &snippet.id,
                    &snippet.name,
                    &snippet.body,
                    &snippet.created_at,
                )?;
            }

            if let Some(library) = signatures {
                signatures::replace_signature_library(transaction, library, sync_signatures)?;
            }

            contacts::delete_all_contacts(transaction)?;
            for contact in contacts {
                contacts::insert_imported_contact(transaction, contact)?;
                for (position, email) in contact.addresses.iter().enumerate() {
                    contacts::insert_contact_address(
                        transaction,
                        &contact.id,
                        email,
                        position as i64,
                    )?;
                }
            }

            // An export from before contact groups has none to offer, so
            // the groups already here stay.
            if let Some(groups) = contact_groups {
                contact_groups::delete_all_contact_groups(transaction)?;
                let now = Utc::now().to_rfc3339();
                for group in groups {
                    contact_groups::insert_imported_group(transaction, group, &now)?;
                    for member in &group.member_ids {
                        contact_groups::insert_group_member(transaction, &group.id, member)?;
                    }
                }
            }

            // An export from before muted senders has none to offer, so the
            // ones already here stay. Removing a rule drops its action log.
            if let Some(rules) = sender_rules {
                sender_rules::delete_all_sender_rules(transaction, "mute")?;
                let now = Utc::now().to_rfc3339();
                for rule in rules {
                    let value =
                        sender_rules::normalize_rule_match(&rule.match_kind, &rule.match_value)?;
                    sender_rules::insert_imported_sender_rule(transaction, rule, &value, &now)?;
                }
            }

            // Blocked senders work the same way: an export with none
            // (from before blocks, or with nothing blocked) keeps this
            // device's.
            if let Some(blocks) = blocked_senders {
                sender_rules::delete_all_sender_rules(transaction, "block")?;
                let now = Utc::now().to_rfc3339();
                for block in blocks {
                    let address = sender_rules::normalize_rule_match("address", &block.address)?;
                    sender_rules::insert_imported_blocked_sender(transaction, block, &address, &now)?;
                }
            }

            // Signing preferences replace as a set, like blocked
            // senders: an export from before signing (or with none
            // set) has none to offer, so this device's stay.
            if let Some(preferences) = signing_preferences {
                signing_preferences::replace_signing_preferences(transaction, preferences)?;
            }

            // Imports replace retention, including older exports' Forever
            // value; an installation default must not reappear underneath it.
            compose_settings::write_retention_days(transaction, retention_days)?;
            Ok(())
        })
    }
}

#[cfg(test)]
#[path = "tests/settings_transfer.rs"]
mod tests;
