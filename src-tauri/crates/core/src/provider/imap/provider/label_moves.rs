//! System actions on negotiated label-based mailboxes. Never use \Deleted,
//! EXPUNGE, MOVE, or a replacement label set: only the requested memberships
//! change. Verify through a live destination UID since the source can vanish.
use super::{db_err, moves::SystemMoveOp, mutate::as_write_session, ImapProvider};
use crate::provider::imap::{
    fetch::{fetch_identity, IdentityRow},
    plan::SyncPlan,
    session::ImapSession,
    write::{select_for_write, StoreOp},
    ImapLocation, MailboxRole, SyncRoundWrite,
};
use crate::provider::{ProviderError, ProviderResult};

fn has(labels: &[String], label: &str) -> bool {
    labels.iter().any(|value| value.eq_ignore_ascii_case(label))
}

fn implied_mailbox_label(plan: &SyncPlan, mailbox: &str) -> Option<&'static str> {
    if plan.entry_for(mailbox).is_some_and(|entry| entry.is_inbox)
        || mailbox.eq_ignore_ascii_case("INBOX")
    {
        return Some("\\Inbox");
    }
    match plan.entry_for(mailbox).and_then(|entry| entry.role) {
        Some(MailboxRole::Trash) => Some("\\Trash"),
        Some(MailboxRole::Junk) => Some("\\Spam"),
        Some(MailboxRole::Sent) => Some("\\Sent"),
        _ => None,
    }
}

fn with_implied_mailbox_label(labels: &[String], implied: Option<&str>) -> Vec<String> {
    let mut out = labels.to_vec();
    if let Some(label) = implied.filter(|label| !has(&out, label)) {
        out.push(label.to_string());
    }
    out.sort();
    out.dedup();
    out
}

fn system_labels_for_log(labels: &[String]) -> Vec<&str> {
    labels
        .iter()
        .map(String::as_str)
        .filter(|label| label.starts_with('\\'))
        .collect()
}

fn membership(row: &IdentityRow) -> ProviderResult<&Vec<String>> {
    row.labels.as_ref().ok_or_else(|| {
        ProviderError::TransientTransport("Server omitted message label membership".into())
    })
}

impl ImapProvider {
    /// Find exactly one live coordinate by the authoritative server ID. A
    /// sender Message-ID or a stale cached UID must never address this write.
    pub(super) async fn label_location(
        &self,
        session: &mut dyn ImapSession,
        mailbox: &str,
        server_id: u64,
        expected: &str,
    ) -> ProviderResult<Option<(i64, IdentityRow)>> {
        let status = session.examine(mailbox).await?;
        let validity = status
            .uid_validity
            .ok_or_else(|| ProviderError::TransientTransport("Mailbox has no UIDVALIDITY".into()))?
            as i64;
        let uids = session
            .uid_search(&format!("X-GM-MSGID {server_id}"))
            .await?;
        if uids.is_empty() {
            return Ok(None);
        }
        if uids.len() != 1 {
            return Err(ProviderError::InvalidOperation(
                "Conflicting message identities in destination mailbox".into(),
            ));
        }
        let rows = fetch_identity(session, &uids[0].to_string()).await?;
        let mut matching = rows
            .into_iter()
            .filter(|row| row.uid == uids[0] && row.inputs.gmail_message_id == Some(server_id));
        let row = matching
            .next()
            .filter(|_| matching.next().is_none())
            .ok_or_else(|| {
                ProviderError::TransientTransport(
                    "Message changed while locating its server identity".into(),
                )
            })?;
        if row.labels.is_none() {
            return Err(ProviderError::TransientTransport(
                "Server omitted message label membership".into(),
            ));
        }
        let resolved = self
            .store
            .resolve_message_identity(mailbox, validity, row.uid as i64, &row.inputs)
            .map_err(db_err)?;
        if resolved != expected {
            return Err(ProviderError::InvalidOperation(
                "Message identity does not match this action".into(),
            ));
        }
        Ok(Some((validity, row)))
    }

    pub(super) async fn apply_label_move(
        &self,
        session: &mut dyn ImapSession,
        message_ids: &[String],
        plan: &SyncPlan,
        op: SystemMoveOp,
    ) -> ProviderResult<()> {
        if !session.supports_label_extensions() {
            session.capabilities().await?;
        }
        if !session.supports_label_extensions() {
            return Err(ProviderError::InvalidOperation(
                "The server no longer supports message label operations".into(),
            ));
        }
        let all = self
            .mailbox_with_role(plan, MailboxRole::All)
            .ok_or_else(|| {
                ProviderError::InvalidOperation(
                    "All Mail must be available for label-based archive actions".into(),
                )
            })?;
        let (destination, add, remove): (String, Option<&str>, &[&str]) = match op {
            SystemMoveOp::Archive => (all.clone(), None, &["\\Inbox"]),
            SystemMoveOp::Unarchive | SystemMoveOp::Untrash | SystemMoveOp::NotSpam => (
                plan.entries
                    .iter()
                    .find(|e| e.is_inbox)
                    .map(|e| e.mailbox.clone())
                    .unwrap_or_else(|| "INBOX".into()),
                Some("\\Inbox"),
                &["\\Trash", "\\Spam"],
            ),
            SystemMoveOp::Trash => (
                self.mailbox_with_role(plan, MailboxRole::Trash)
                    .ok_or_else(|| {
                        ProviderError::InvalidOperation("No Trash mailbox is configured".into())
                    })?,
                Some("\\Trash"),
                &["\\Inbox", "\\Spam"],
            ),
            SystemMoveOp::Spam => (
                self.mailbox_with_role(plan, MailboxRole::Junk)
                    .ok_or_else(|| {
                        ProviderError::InvalidOperation("No Junk mailbox is configured".into())
                    })?,
                Some("\\Spam"),
                &["\\Inbox", "\\Trash"],
            ),
        };
        // Check the destination before the first write. No implicit creation of
        // an Archive folder, Trash, or Junk on a label-based server.
        session.examine(&destination).await?;
        for id in message_ids {
            let server_id = self
                .store
                .gmail_message_id(id)
                .map_err(db_err)?
                .ok_or_else(|| {
                    ProviderError::InvalidOperation(
                        "Refresh this message before changing its labels".into(),
                    )
                })?;
            let old_locations = self.store.locations_for_message(id).map_err(db_err)?;
            let mut sources = vec![all.clone(), destination.clone()];
            sources.extend(old_locations.iter().map(|l| l.mailbox.clone()));
            let mut visited = std::collections::BTreeSet::new();
            let mut found = None;
            for source in sources {
                if !visited.insert(source.clone()) {
                    continue;
                }
                if let Some((validity, row)) =
                    self.label_location(session, &source, server_id, id).await?
                {
                    found = Some((source, validity, row));
                    break;
                }
            }
            let (source, validity, before) = found.ok_or_else(|| {
                log::warn!(
                    target: crate::imap_diagnostics::LOG_TARGET,
                    "label_move account={} op={op:?} message_id={id} outcome=source_missing destination={destination}",
                    self.account_id
                );
                ProviderError::TransientTransport(
                    "Message is not currently available for this action".into(),
                )
            })?;
            let original = with_implied_mailbox_label(
                membership(&before)?,
                implied_mailbox_label(plan, &source),
            );
            if let Some(add) = add.filter(|add| !has(&original, add)) {
                log::info!(
                    target: crate::imap_diagnostics::LOG_TARGET,
                    "label_move_store account={} op={op:?} message_id={id} action=add mailbox={source} uid={} label={add}",
                    self.account_id,
                    before.uid
                );
                let writer = as_write_session(session)?;
                select_for_write(writer, &self.store, &source, validity as u32).await?;
                writer
                    .uid_store_labels(&before.uid.to_string(), StoreOp::Add, &[add.to_string()])
                    .await?;
            }
            // Adding Trash/Spam/Inbox can expunge the old selected-folder UID.
            // Re-locate in the destination before removing any other membership.
            let (dest_validity, target) = self
                .label_location(session, &destination, server_id, id)
                .await?
                .ok_or_else(|| {
                    log::warn!(
                        target: crate::imap_diagnostics::LOG_TARGET,
                        "label_move account={} op={op:?} message_id={id} outcome=missing_in_dest destination={destination} add={add:?}",
                        self.account_id
                    );
                    ProviderError::TransientTransport(
                        "Destination membership has not appeared; the action will be retried"
                            .into(),
                    )
                })?;
            let current = with_implied_mailbox_label(
                membership(&target)?,
                implied_mailbox_label(plan, &destination),
            );
            let removing: Vec<String> = remove
                .iter()
                .filter(|label| has(&current, label))
                .map(|label| label.to_string())
                .collect();
            if !removing.is_empty() {
                log::info!(
                    target: crate::imap_diagnostics::LOG_TARGET,
                    "label_move_store account={} op={op:?} message_id={id} action=remove mailbox={destination} uid={} labels={removing:?}",
                    self.account_id,
                    target.uid
                );
                let writer = as_write_session(session)?;
                select_for_write(writer, &self.store, &destination, dest_validity as u32).await?;
                writer
                    .uid_store_labels(&target.uid.to_string(), StoreOp::Remove, &removing)
                    .await?;
            }
            let (verified_validity, verified) = self
                .label_location(session, &destination, server_id, id)
                .await?
                .ok_or_else(|| {
                    log::warn!(
                        target: crate::imap_diagnostics::LOG_TARGET,
                        "label_move account={} op={op:?} message_id={id} outcome=vanished_during_verify destination={destination}",
                        self.account_id
                    );
                    ProviderError::TransientTransport(
                        "Message vanished during label verification".into(),
                    )
                })?;
            if verified_validity != dest_validity {
                log::warn!(
                    target: crate::imap_diagnostics::LOG_TARGET,
                    "label_move account={} op={op:?} message_id={id} outcome=uidvalidity_changed destination={destination} before={dest_validity} after={verified_validity}",
                    self.account_id
                );
                return Err(ProviderError::TransientTransport(
                    "Destination UIDVALIDITY changed during label verification".into(),
                ));
            }
            // Locating the UID in `destination` proves membership there even
            // when Gmail omits the examined mailbox's own label from
            // X-GM-LABELS (matching `refresh.rs`).
            let labels = with_implied_mailbox_label(
                membership(&verified)?,
                implied_mailbox_label(plan, &destination),
            );
            let missing_added = add.is_some_and(|label| !has(&labels, label));
            let still_removed = remove.iter().any(|label| has(&labels, label));
            let lost_preserved = original
                .iter()
                .filter(|label| {
                    !["\\inbox", "\\trash", "\\spam"].contains(&label.to_ascii_lowercase().as_str())
                })
                .any(|label| !has(&labels, label));
            if missing_added || still_removed || lost_preserved {
                log::warn!(
                    target: crate::imap_diagnostics::LOG_TARGET,
                    "label_move account={} op={op:?} message_id={id} outcome=verify_failed destination={destination} missing_added={missing_added} still_removed={still_removed} lost_preserved={lost_preserved} original_system={:?} verified_system={:?} original_count={} verified_count={}",
                    self.account_id,
                    system_labels_for_log(&original),
                    system_labels_for_log(&labels),
                    original.len(),
                    labels.len()
                );
                return Err(ProviderError::TransientTransport(
                    "The server did not preserve the requested message labels".into(),
                ));
            }
            let mut round = SyncRoundWrite {
                label_snapshots: vec![(id.clone(), labels.clone())],
                locations: vec![ImapLocation {
                    mailbox: destination.clone(),
                    uidvalidity: dest_validity,
                    uid: verified.uid as i64,
                    message_id: id.clone(),
                    flags_json: serde_json::to_string(&verified.flags)
                        .map_err(|e| ProviderError::Other(e.to_string()))?,
                    modseq: None,
                }],
                ..Default::default()
            };
            for old in old_locations {
                let absent = plan.entry_for(&old.mailbox).is_some_and(|entry| {
                    if entry.is_inbox {
                        !has(&labels, "\\Inbox")
                    } else {
                        match entry.role {
                            Some(MailboxRole::All) => {
                                has(&labels, "\\Trash") || has(&labels, "\\Spam")
                            }
                            Some(MailboxRole::Trash) => !has(&labels, "\\Trash"),
                            Some(MailboxRole::Junk) => !has(&labels, "\\Spam"),
                            Some(MailboxRole::Sent) => !has(&labels, "\\Sent"),
                            _ => false,
                        }
                    }
                });
                let replaced = old.mailbox == destination
                    && (old.uidvalidity != dest_validity || old.uid != verified.uid as i64);
                if absent || replaced {
                    round
                        .deletions
                        .push((old.mailbox, old.uidvalidity, old.uid));
                }
            }
            if let Some(thread) = self.store.thread_of_message(id).map_err(db_err)? {
                round.changed_threads.push(thread.clone());
                round.hot_threads.push(thread);
            }
            self.commit_sync_round(round).await?;
        }
        Ok(())
    }
}
