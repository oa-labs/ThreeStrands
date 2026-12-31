//! Join-code bookkeeping: invitations this device created, received, or
//! observed, and the redemptions of them. Code generation, signing, and
//! publishing stay in `enrollment/join_codes.rs`.

use chrono::Utc;
use rusqlite::{params, OptionalExtension};
use threestrands_sync_envelope::limits::{MLDSA_PUBLIC_KEY_LEN, MLKEM_PUBLIC_KEY_LEN};
use threestrands_sync_envelope::VerifyingKey;

use super::enrollment::default_device_name;
use super::{Database, DbResult};
use crate::enrollment::{JoinCodeNotice, OutstandingJoinCode, MAX_DEVICE_LABEL_CHARS};
use crate::replicated_sync::{encode_id, DeviceIdentity, SPACE_ID};

/// A pending redemption of one of this device's codes: redemption cid,
/// invitation cid, device id, Ed25519, X25519, ML-KEM, and ML-DSA public keys,
/// device name.
pub type PendingRedemption = (
    String,
    String,
    String,
    Vec<u8>,
    Vec<u8>,
    Vec<u8>,
    Vec<u8>,
    String,
);
type RedemptionInvitation = (String, Option<Vec<u8>>, Option<Vec<u8>>, String);

pub fn rfc3339_from_ms(ms: i64) -> String {
    chrono::DateTime::from_timestamp_millis(ms)
        .map(|time| time.to_rfc3339())
        .unwrap_or_default()
}

/// One redemption of a join code, as stored. Named fields keep the IDs and
/// the four public keys from trading places unnoticed.
pub struct RedemptionRecord<'a> {
    pub redemption_cid: &'a str,
    pub invitation_cid: &'a str,
    pub inviter_device_id: &'a str,
    pub device_id: &'a str,
    pub ed25519_public: &'a [u8],
    pub x25519_public: &'a [u8],
    pub mlkem_public: &'a [u8],
    pub mldsa_public: &'a [u8],
    pub device_name: &'a str,
    pub created_at_ms: i64,
    pub state: &'a str,
    pub received_at_ms: i64,
}

/// A validated roster entry ready to be persisted during join-code enrollment.
pub struct JoinCodeRosterEntry<'a> {
    pub device_id: &'a [u8; 16],
    pub verifying_key: &'a VerifyingKey,
    pub x25519_public: &'a [u8; 32],
    pub mlkem_public: &'a [u8; MLKEM_PUBLIC_KEY_LEN],
    pub mldsa_public: &'a [u8; MLDSA_PUBLIC_KEY_LEN],
    pub revoked: bool,
}

/// Everything persisted atomically in SQLite when finishing a join-code join.
pub struct JoinCodeEnrollmentCommit<'a> {
    pub self_device_id: &'a [u8; 16],
    pub self_verifying_key: &'a VerifyingKey,
    pub self_x25519_public: &'a [u8; 32],
    pub self_mlkem_public: &'a [u8; MLKEM_PUBLIC_KEY_LEN],
    pub self_mldsa_public: &'a [u8; MLDSA_PUBLIC_KEY_LEN],
    pub roster: &'a [JoinCodeRosterEntry<'a>],
    pub recovery_ed25519: &'a [u8; 32],
    pub recovery_x25519: &'a [u8; 32],
    pub recovery_mlkem: &'a [u8; MLKEM_PUBLIC_KEY_LEN],
    pub recovery_mldsa: &'a [u8; MLDSA_PUBLIC_KEY_LEN],
    pub active_epoch: u32,
    pub activated_epochs: &'a [u32],
    pub invitation_cid: &'a str,
    pub inviter_device_id: &'a str,
    pub inviter_name: &'a str,
    pub now_ms: i64,
    pub expires_at_ms: i64,
    pub redemption_cid: &'a str,
}

impl Database {
    /// This device's shared name, for the code and the redemption.
    pub fn self_device_name(&self, identity: &DeviceIdentity) -> DbResult<String> {
        let device_id = encode_id(identity.device_id.as_bytes());
        self.ensure_self_device_name(&device_id)?;
        let label: Option<String> = self
            .connection()?
            .query_row(
                "SELECT label FROM sync_device_labels WHERE device_id=?1",
                params![device_id],
                |row| row.get(0),
            )
            .optional()?;
        Ok(label
            .unwrap_or_else(default_device_name)
            .chars()
            .take(MAX_DEVICE_LABEL_CHARS)
            .collect())
    }

    /// Join codes this device created, newest first.
    pub fn outstanding_join_codes(&self) -> DbResult<Vec<OutstandingJoinCode>> {
        let connection = self.connection()?;
        let mut statement = connection
            .prepare(
                "SELECT i.invitation_cid, i.created_at, i.expires_at_ms, i.status, i.redeemed_by_device_id,
                        (SELECT r.device_name FROM replicated_sync_invitation_redemptions r WHERE r.redemption_cid = i.redemption_cid),
                        (SELECT COUNT(*) FROM replicated_sync_invitation_redemptions r
                          WHERE r.invitation_cid = i.invitation_cid AND r.state='rejected')
                 FROM replicated_sync_invitations i
                 WHERE i.direction='outgoing'
                 ORDER BY i.created_at DESC",
            )
            ?;
        let rows = statement
            .query_map([], |row| {
                Ok(OutstandingJoinCode {
                    invitation_cid: row.get(0)?,
                    created_at: row.get(1)?,
                    expires_at: rfc3339_from_ms(row.get(2)?),
                    status: row.get(3)?,
                    redeemed_by_device_id: row.get(4)?,
                    redeemed_by_name: row.get(5)?,
                    rejected_attempts: row.get(6)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// Undismissed join-code notices: devices that joined with a code (once
    /// they're actually in the roster), and refused attempts on this
    /// device's own codes.
    pub fn join_code_notices(&self) -> DbResult<Vec<JoinCodeNotice>> {
        let connection = self.connection()?;
        let mut statement = connection
            .prepare(
                "SELECT r.redemption_cid,
                        CASE WHEN r.state='rejected' THEN 'rejectedAttempt' ELSE 'joined' END,
                        r.device_id, r.device_name, r.inviter_device_id,
                        (SELECT label FROM sync_device_labels l WHERE l.device_id = r.inviter_device_id),
                        r.created_at_ms
                 FROM replicated_sync_invitation_redemptions r
                 WHERE r.notice_dismissed = 0
                   AND (r.state = 'rejected'
                        OR (r.state IN ('admitted','observed')
                            AND EXISTS (SELECT 1 FROM sync_devices d
                                        WHERE d.device_id = r.device_id AND d.status='active' AND d.is_self=0)))
                 ORDER BY r.created_at_ms",
            )
            ?;
        let rows = statement
            .query_map([], |row| {
                Ok(JoinCodeNotice {
                    redemption_cid: row.get(0)?,
                    kind: row.get(1)?,
                    device_id: row.get(2)?,
                    device_name: row.get(3)?,
                    inviter_device_id: row.get(4)?,
                    inviter_name: row.get(5)?,
                    at: rfc3339_from_ms(row.get(6)?),
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn dismiss_join_code_notice(&self, redemption_cid: &str) -> DbResult<()> {
        self.connection()?
            .execute(
                "UPDATE replicated_sync_invitation_redemptions SET notice_dismissed=1 WHERE redemption_cid=?1",
                params![redemption_cid],
            )
            ?;
        Ok(())
    }

    /// The inviter's name while this device waits for its join-code
    /// admission, and whether that join code has expired. Returns
    /// `(None, false)` once admitted or when it didn't join by code.
    pub fn awaiting_admission(&self, now_ms: i64) -> DbResult<(Option<String>, bool)> {
        let row: Option<(Option<String>, i64)> = self
            .connection()?
            .query_row(
                "SELECT inviter_name, expires_at_ms FROM replicated_sync_invitations WHERE direction='incoming' AND status='pending' LIMIT 1",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        Ok(match row {
            Some((name, expires_at_ms)) => {
                let display_name = name
                    .filter(|name| !name.trim().is_empty())
                    .unwrap_or_else(|| "another device".to_string());
                (Some(display_name), expires_at_ms < now_ms)
            }
            None => (None, false),
        })
    }

    /// Commits all SQLite state for a redeemed join code in one transaction so
    /// an interruption cannot leave a half-joined device.
    pub fn commit_join_code_enrollment(
        &self,
        commit: JoinCodeEnrollmentCommit<'_>,
    ) -> DbResult<()> {
        let mut connection = self.connection()?;
        let tx = connection.transaction()?;
        tx.execute(
            "INSERT INTO sync_spaces(id, active_epoch, lamport, enabled, recovery_public_key, recovery_x25519_public, recovery_mlkem_public, recovery_mldsa_public)
             VALUES (?1, ?2, 0, 1, ?3, ?4, ?5, ?6)
             ON CONFLICT(id) DO UPDATE SET
                 enabled=1,
                 active_epoch=excluded.active_epoch,
                 recovery_public_key=excluded.recovery_public_key,
                 recovery_x25519_public=excluded.recovery_x25519_public,
                 recovery_mlkem_public=excluded.recovery_mlkem_public,
                 recovery_mldsa_public=excluded.recovery_mldsa_public",
            params![
                SPACE_ID,
                commit.active_epoch,
                commit.recovery_ed25519.as_slice(),
                commit.recovery_x25519.as_slice(),
                commit.recovery_mlkem.as_slice(),
                commit.recovery_mldsa.as_slice(),
            ],
        )?;
        for entry in commit.roster {
            let device_id_hex = encode_id(entry.device_id);
            tx.execute(
                "INSERT INTO sync_devices(device_id, public_key, x25519_public, mlkem_public, mldsa_public, status) VALUES (?1,?2,?3,?4,?5,'active')
                 ON CONFLICT(device_id) DO UPDATE SET public_key=excluded.public_key, x25519_public=excluded.x25519_public, mlkem_public=excluded.mlkem_public, mldsa_public=excluded.mldsa_public, status='active'
                 WHERE sync_devices.status <> 'revoked'",
                params![
                    device_id_hex,
                    entry.verifying_key.to_bytes().as_slice(),
                    entry.x25519_public.as_slice(),
                    entry.mlkem_public.as_slice(),
                    entry.mldsa_public.as_slice(),
                ],
            )?;
            if entry.revoked {
                tx.execute(
                    "UPDATE sync_devices SET status='revoked' WHERE device_id=?1",
                    params![device_id_hex],
                )?;
            }
        }
        tx.execute(
            "INSERT INTO sync_devices(device_id, public_key, x25519_public, mlkem_public, mldsa_public, status) VALUES (?1,?2,?3,?4,?5,'active')
             ON CONFLICT(device_id) DO UPDATE SET public_key=excluded.public_key, x25519_public=excluded.x25519_public, mlkem_public=excluded.mlkem_public, mldsa_public=excluded.mldsa_public, status='active'",
            params![
                encode_id(commit.self_device_id),
                commit.self_verifying_key.to_bytes().as_slice(),
                commit.self_x25519_public.as_slice(),
                commit.self_mlkem_public.as_slice(),
                commit.self_mldsa_public.as_slice(),
            ],
        )?;
        let activated_at = Utc::now().to_rfc3339();
        for key_epoch in commit.activated_epochs {
            tx.execute(
                "INSERT OR IGNORE INTO sync_epoch_history(key_epoch, activated_at, source_cid) VALUES (?1,?2,?3)",
                params![key_epoch, activated_at, commit.invitation_cid],
            )?;
        }
        tx.execute(
            "INSERT OR IGNORE INTO sync_control_objects_seen(cid, object_kind) VALUES (?1,'invitation')",
            params![commit.invitation_cid],
        )?;
        tx.execute(
            "INSERT OR IGNORE INTO sync_control_objects_seen(cid, object_kind) VALUES (?1,'invitation_redemption')",
            params![commit.redemption_cid],
        )?;
        tx.execute(
            "INSERT OR REPLACE INTO replicated_sync_invitations(invitation_cid, direction, status, inviter_device_id,
                 inviter_name, created_at, expires_at_ms, redemption_cid)
             VALUES (?1,'incoming','pending',?2,?3,?4,?5,?6)",
            params![
                commit.invitation_cid,
                commit.inviter_device_id,
                commit.inviter_name,
                rfc3339_from_ms(commit.now_ms),
                commit.expires_at_ms,
                commit.redemption_cid,
            ],
        )?;
        let inviter_name: String = commit
            .inviter_name
            .trim()
            .chars()
            .take(MAX_DEVICE_LABEL_CHARS)
            .collect();
        if !inviter_name.is_empty() {
            tx.execute(
                "INSERT OR IGNORE INTO sync_device_labels(device_id,label)
                 SELECT ?1,?2 WHERE EXISTS (SELECT 1 FROM sync_devices WHERE device_id=?1)",
                params![commit.inviter_device_id, inviter_name],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    // ---- Invitations ----

    #[allow(clippy::too_many_arguments)]
    pub fn record_outgoing_invitation(
        &self,
        invitation_cid: &str,
        inviter_device_id: &str,
        inviter_name: &str,
        invite_ed25519_public: &[u8],
        invite_mldsa_public: &[u8],
        created_at_ms: i64,
        expires_at_ms: i64,
    ) -> DbResult<()> {
        let mut connection = self.connection()?;
        let tx = connection.transaction()?;
        tx.execute(
            "INSERT INTO replicated_sync_invitations(invitation_cid, direction, status, inviter_device_id, inviter_name,
                 invite_ed25519_public, invite_mldsa_public, created_at, expires_at_ms)
             VALUES (?1,'outgoing','open',?2,?3,?4,?5,?6,?7)",
            params![invitation_cid, inviter_device_id, inviter_name, invite_ed25519_public, invite_mldsa_public, rfc3339_from_ms(created_at_ms), expires_at_ms],
        )?;
        tx.execute(
            "INSERT OR IGNORE INTO sync_control_objects_seen(cid, object_kind) VALUES (?1,'invitation')",
            [invitation_cid],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Records another member's invitation, so its redemptions can be
    /// verified here.
    #[allow(clippy::too_many_arguments)]
    pub fn record_observed_invitation(
        &self,
        invitation_cid: &str,
        inviter_device_id: &str,
        invite_ed25519_public: &[u8],
        invite_mldsa_public: &[u8],
        created_at_ms: i64,
        expires_at_ms: i64,
    ) -> DbResult<()> {
        self.connection()?.execute(
            "INSERT OR IGNORE INTO replicated_sync_invitations(invitation_cid, direction, status, inviter_device_id,
                 invite_ed25519_public, invite_mldsa_public, created_at, expires_at_ms)
             VALUES (?1,'observed','observed',?2,?3,?4,?5,?6)",
            params![invitation_cid, inviter_device_id, invite_ed25519_public, invite_mldsa_public, rfc3339_from_ms(created_at_ms), expires_at_ms],
        )?;
        Ok(())
    }

    /// An invitation's direction, invite keys, and inviter, if known here.
    pub fn invitation_for_redemption(
        &self,
        invitation_cid: &str,
    ) -> DbResult<Option<RedemptionInvitation>> {
        Ok(self
            .connection()?
            .query_row(
                "SELECT direction, invite_ed25519_public, invite_mldsa_public, inviter_device_id FROM replicated_sync_invitations WHERE invitation_cid=?1",
                params![invitation_cid],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )
            .optional()?)
    }

    pub fn has_publishable_invitation(&self, invitation_cid: &str) -> DbResult<bool> {
        Ok(self.connection()?.query_row(
            "SELECT EXISTS(SELECT 1 FROM replicated_sync_invitations
             WHERE invitation_cid=?1 AND direction='outgoing' AND status IN ('open','redeemed'))",
            [invitation_cid],
            |row| row.get(0),
        )?)
    }

    pub fn invitation_status_and_expiry(&self, invitation_cid: &str) -> DbResult<(String, i64)> {
        Ok(self.connection()?.query_row(
            "SELECT status, expires_at_ms FROM replicated_sync_invitations WHERE invitation_cid=?1",
            params![invitation_cid],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?)
    }

    /// This device was admitted: its pending incoming invitations are done.
    pub fn mark_incoming_invitations_admitted(&self) -> DbResult<()> {
        self.connection()?.execute(
            "UPDATE replicated_sync_invitations SET status='admitted' WHERE direction='incoming' AND status='pending'",
            [],
        )?;
        Ok(())
    }

    /// Codes of this device's still open past `now_ms`.
    pub fn open_invitations_expired_by(&self, now_ms: i64) -> DbResult<Vec<String>> {
        let connection = self.connection()?;
        let mut statement = connection.prepare(
            "SELECT invitation_cid FROM replicated_sync_invitations
             WHERE direction='outgoing' AND status='open' AND expires_at_ms < ?1",
        )?;
        let rows = statement
            .query_map(params![now_ms], |row| row.get(0))?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// Redeemed codes of this device's whose objects outlived the code.
    pub fn redeemed_invitations_expired_by(&self, now_ms: i64) -> DbResult<Vec<String>> {
        let connection = self.connection()?;
        let mut statement = connection.prepare(
            "SELECT invitation_cid FROM replicated_sync_invitations
             WHERE direction='outgoing' AND status='redeemed' AND object_deleted=0 AND expires_at_ms < ?1",
        )?;
        let rows = statement
            .query_map(params![now_ms], |row| row.get(0))?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn expire_invitation(&self, invitation_cid: &str) -> DbResult<()> {
        self.connection()?.execute(
            "UPDATE replicated_sync_invitations SET status='expired' WHERE invitation_cid=?1",
            params![invitation_cid],
        )?;
        Ok(())
    }

    /// Closes one of this device's open codes. Returns the rows changed:
    /// 0 when it was no longer open.
    pub fn cancel_open_invitation(&self, invitation_cid: &str) -> DbResult<usize> {
        Ok(self.connection()?.execute(
            "UPDATE replicated_sync_invitations SET status='cancelled'
             WHERE invitation_cid=?1 AND direction='outgoing' AND status='open'",
            params![invitation_cid],
        )?)
    }

    pub fn mark_invitation_object_deleted(&self, invitation_cid: &str) -> DbResult<()> {
        self.connection()?.execute(
            "UPDATE replicated_sync_invitations SET object_deleted=1 WHERE invitation_cid=?1",
            params![invitation_cid],
        )?;
        Ok(())
    }

    // ---- Redemptions ----

    pub fn record_redemption(&self, redemption: RedemptionRecord<'_>) -> DbResult<()> {
        let RedemptionRecord {
            redemption_cid,
            invitation_cid,
            inviter_device_id,
            device_id,
            ed25519_public,
            x25519_public,
            mlkem_public,
            mldsa_public,
            device_name,
            created_at_ms,
            state,
            received_at_ms,
        } = redemption;
        self.connection()?.execute(
            "INSERT OR IGNORE INTO replicated_sync_invitation_redemptions(redemption_cid, invitation_cid, inviter_device_id,
                 device_id, ed25519_public, x25519_public, mlkem_public, mldsa_public, device_name, created_at_ms, state, received_at)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12)",
            params![
                redemption_cid,
                invitation_cid,
                inviter_device_id,
                device_id,
                ed25519_public,
                x25519_public,
                mlkem_public,
                mldsa_public,
                device_name,
                created_at_ms,
                state,
                rfc3339_from_ms(received_at_ms),
            ],
        )?;
        Ok(())
    }

    /// Pending redemptions of this device's own codes, oldest first.
    pub fn pending_redemptions(&self) -> DbResult<Vec<PendingRedemption>> {
        let connection = self.connection()?;
        let mut statement = connection.prepare(
            "SELECT r.redemption_cid, r.invitation_cid, r.device_id, r.ed25519_public, r.x25519_public, r.mlkem_public, r.mldsa_public, r.device_name
             FROM replicated_sync_invitation_redemptions r
             JOIN replicated_sync_invitations i ON i.invitation_cid = r.invitation_cid
             WHERE r.state='pending' AND i.direction='outgoing'
             ORDER BY r.created_at_ms, r.redemption_cid",
        )?;
        let rows = statement
            .query_map([], |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                    // Rows from before the protocol-5/6 columns have no
                    // ML-KEM/ML-DSA key: empty here, so the admission check
                    // below refuses them (never downgraded).
                    row.get::<_, Option<Vec<u8>>>(5)?.unwrap_or_default(),
                    row.get::<_, Option<Vec<u8>>>(6)?.unwrap_or_default(),
                    row.get(7)?,
                ))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// Marks a code redeemed by `device_id` and its redemption admitted.
    pub fn admit_redemption(
        &self,
        invitation_cid: &str,
        device_id: &str,
        redemption_cid: &str,
    ) -> DbResult<()> {
        let connection = self.connection()?;
        connection.execute(
            "UPDATE replicated_sync_invitations SET status='redeemed', redeemed_by_device_id=?2, redemption_cid=?3
             WHERE invitation_cid=?1",
            params![invitation_cid, device_id, redemption_cid],
        )?;
        connection.execute(
            "UPDATE replicated_sync_invitation_redemptions SET state='admitted' WHERE redemption_cid=?1",
            params![redemption_cid],
        )?;
        Ok(())
    }

    pub fn reject_redemption(&self, redemption_cid: &str) -> DbResult<()> {
        self.connection()?.execute(
            "UPDATE replicated_sync_invitation_redemptions SET state='rejected' WHERE redemption_cid=?1",
            params![redemption_cid],
        )?;
        Ok(())
    }
}
