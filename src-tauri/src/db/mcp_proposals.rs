//! Device-local async MCP proposal storage (`docs/async-proposal-queue-design.md`).
//! Headless and interactive assistants stage outbound actions here with
//! `stageForReview`; nothing is queued or sent until a human approves a
//! pending row in **Inbox Assistants**. Rows never leave the device: they
//! are outside the settings export and replicated sync.

use rusqlite::{params, params_from_iter, types::Value, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::{Database, DatabaseError, DbResult};
use crate::mcp::policy;

/// What kind of outbound action a staged proposal will carry out.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum McpProposalKind {
    SendDraft,
    CalendarCreate,
    CalendarUpdate,
}

impl McpProposalKind {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::SendDraft => "send_draft",
            Self::CalendarCreate => "calendar_create",
            Self::CalendarUpdate => "calendar_update",
        }
    }

    pub(crate) fn parse(value: &str) -> Option<Self> {
        match value {
            "send_draft" => Some(Self::SendDraft),
            "calendar_create" => Some(Self::CalendarCreate),
            "calendar_update" => Some(Self::CalendarUpdate),
            _ => None,
        }
    }
}

/// Where a proposal sits in the queue. `resolved` in filters and pruning
/// means anything but `pending`, including `expired`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum McpProposalState {
    Pending,
    Approved,
    Declined,
    EditedByUser,
    Voided,
    Failed,
    Canceled,
    Expired,
}

impl McpProposalState {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Approved => "approved",
            Self::Declined => "declined",
            Self::EditedByUser => "edited_by_user",
            Self::Voided => "voided",
            Self::Failed => "failed",
            Self::Canceled => "canceled",
            Self::Expired => "expired",
        }
    }

    pub(crate) fn parse(value: &str) -> Option<Self> {
        match value {
            "pending" => Some(Self::Pending),
            "approved" => Some(Self::Approved),
            "declined" => Some(Self::Declined),
            "edited_by_user" => Some(Self::EditedByUser),
            "voided" => Some(Self::Voided),
            "failed" => Some(Self::Failed),
            "canceled" => Some(Self::Canceled),
            "expired" => Some(Self::Expired),
            _ => None,
        }
    }
}

/// One staged proposal as the review UI and MCP tools show it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct McpProposal {
    pub id: String,
    pub kind: McpProposalKind,
    pub state: McpProposalState,
    pub account_id: String,
    pub client_name: String,
    pub client_version: String,
    pub token_id: Option<String>,
    pub token_label: Option<String>,
    pub title: String,
    pub summary: String,
    pub reason: Option<String>,
    pub payload_json: serde_json::Value,
    pub result_json: Option<serde_json::Value>,
    pub error: Option<String>,
    pub created_at: String,
    pub updated_at: String,
    pub expires_at: String,
    pub resolved_at: Option<String>,
}

/// A proposal being staged. `payload_json` is the same metadata the
/// interactive approval path records, so approval replays it through
/// the shared execution helpers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct NewMcpProposal {
    pub kind: McpProposalKind,
    pub account_id: String,
    pub client_name: String,
    pub client_version: String,
    pub token_id: Option<String>,
    pub token_label: Option<String>,
    pub title: String,
    pub summary: String,
    pub reason: Option<String>,
    pub payload_json: serde_json::Value,
}

/// `state` is `"pending"`, `"resolved"` (anything but pending), or
/// `"all"`. `account_ids: None` is every account; `Some([])` matches
/// nothing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ListMcpProposalsFilter {
    pub state: String,
    pub account_ids: Option<Vec<String>>,
    pub limit: usize,
    pub offset: usize,
}

const PROPOSAL_COLUMNS: &str = "id, kind, state, account_id, client_name, client_version, \
     token_id, token_label, title, summary, reason, payload_json, result_json, error, \
     created_at, updated_at, expires_at, resolved_at";

/// A stored row before kind/state/JSON decoding, so a corrupt value
/// surfaces as [`DatabaseError::corrupt`] instead of a rusqlite error.
struct RawMcpProposal {
    id: String,
    kind: String,
    state: String,
    account_id: String,
    client_name: String,
    client_version: String,
    token_id: Option<String>,
    token_label: Option<String>,
    title: String,
    summary: String,
    reason: Option<String>,
    payload_json: String,
    result_json: Option<String>,
    error: Option<String>,
    created_at: String,
    updated_at: String,
    expires_at: String,
    resolved_at: Option<String>,
}

fn raw_proposal(row: &rusqlite::Row<'_>) -> rusqlite::Result<RawMcpProposal> {
    Ok(RawMcpProposal {
        id: row.get(0)?,
        kind: row.get(1)?,
        state: row.get(2)?,
        account_id: row.get(3)?,
        client_name: row.get(4)?,
        client_version: row.get(5)?,
        token_id: row.get(6)?,
        token_label: row.get(7)?,
        title: row.get(8)?,
        summary: row.get(9)?,
        reason: row.get(10)?,
        payload_json: row.get(11)?,
        result_json: row.get(12)?,
        error: row.get(13)?,
        created_at: row.get(14)?,
        updated_at: row.get(15)?,
        expires_at: row.get(16)?,
        resolved_at: row.get(17)?,
    })
}

fn decode_proposal(raw: RawMcpProposal) -> DbResult<McpProposal> {
    let kind = McpProposalKind::parse(&raw.kind).ok_or_else(|| {
        DatabaseError::corrupt(format!("unknown MCP proposal kind {:?}", raw.kind))
    })?;
    let state = McpProposalState::parse(&raw.state).ok_or_else(|| {
        DatabaseError::corrupt(format!("unknown MCP proposal state {:?}", raw.state))
    })?;
    let payload_json: serde_json::Value = serde_json::from_str(&raw.payload_json)
        .map_err(|error| DatabaseError::corrupt(error.to_string()))?;
    let result_json = raw
        .result_json
        .as_deref()
        .map(serde_json::from_str)
        .transpose()
        .map_err(|error| DatabaseError::corrupt(error.to_string()))?;
    Ok(McpProposal {
        id: raw.id,
        kind,
        state,
        account_id: raw.account_id,
        client_name: raw.client_name,
        client_version: raw.client_version,
        token_id: raw.token_id,
        token_label: raw.token_label,
        title: raw.title,
        summary: raw.summary,
        reason: raw.reason,
        payload_json,
        result_json,
        error: raw.error,
        created_at: raw.created_at,
        updated_at: raw.updated_at,
        expires_at: raw.expires_at,
        resolved_at: raw.resolved_at,
    })
}

fn load_proposal_conn(conn: &Connection, id: &str) -> DbResult<Option<McpProposal>> {
    let raw = conn
        .query_row(
            &format!("SELECT {PROPOSAL_COLUMNS} FROM mcp_proposals WHERE id = ?1"),
            [id],
            raw_proposal,
        )
        .optional()?;
    raw.map(decode_proposal).transpose()
}

/// Pending rows past their expiry settle as `expired` on every read
/// and write, so no caller sees a stale `pending`.
fn expire_pending_conn(conn: &Connection, now: &str) -> DbResult<()> {
    conn.execute(
        "UPDATE mcp_proposals
         SET state = 'expired', updated_at = ?1, resolved_at = ?1
         WHERE state = 'pending' AND expires_at <= ?1",
        [now],
    )?;
    Ok(())
}

/// Resolved rows older than the retention window go first, then the
/// oldest resolved rows past the total row bound. Pending rows are
/// never pruned here; the pending cap refuses new ones instead.
fn prune_resolved_conn(conn: &Connection, now: chrono::DateTime<chrono::Utc>) -> DbResult<()> {
    let cutoff = (now - chrono::Duration::days(policy::PROPOSAL_RETENTION_DAYS)).to_rfc3339();
    conn.execute(
        "DELETE FROM mcp_proposals
         WHERE state != 'pending' AND COALESCE(resolved_at, updated_at) < ?1",
        [cutoff],
    )?;
    let total: i64 = conn.query_row("SELECT COUNT(*) FROM mcp_proposals", [], |row| row.get(0))?;
    let excess = total - policy::MAX_PROPOSAL_ROWS;
    if excess > 0 {
        conn.execute(
            "DELETE FROM mcp_proposals WHERE id IN (
                 SELECT id FROM mcp_proposals
                 WHERE state != 'pending'
                 ORDER BY created_at ASC, id ASC
                 LIMIT ?1
             )",
            [excess],
        )?;
    }
    Ok(())
}

fn check_bounded_text(label: &str, value: &str, max_chars: usize) -> DbResult<()> {
    if value.trim().is_empty() {
        return Err(DatabaseError::invalid(format!("{label} must not be empty")));
    }
    if value.chars().count() > max_chars {
        return Err(DatabaseError::invalid(format!(
            "{label} is over {max_chars} characters"
        )));
    }
    Ok(())
}

fn validate_new_proposal(new: &NewMcpProposal) -> DbResult<()> {
    policy::check_id_text("accountId", &new.account_id).map_err(DatabaseError::invalid)?;
    policy::check_client_name(&new.client_name).map_err(DatabaseError::invalid)?;
    check_bounded_text("title", &new.title, policy::MAX_APPROVAL_TEXT_CHARS)?;
    if new.summary.chars().count() > policy::MAX_APPROVAL_TEXT_CHARS {
        return Err(DatabaseError::invalid(format!(
            "summary is over {} characters",
            policy::MAX_APPROVAL_TEXT_CHARS
        )));
    }
    if new.client_version.chars().count() > policy::MAX_APPROVAL_TEXT_CHARS {
        return Err(DatabaseError::invalid(format!(
            "client version is over {} characters",
            policy::MAX_APPROVAL_TEXT_CHARS
        )));
    }
    if let Some(reason) = &new.reason {
        policy::check_proposal_reason(reason).map_err(DatabaseError::invalid)?;
    }
    if !new.payload_json.is_object() {
        return Err(DatabaseError::invalid(
            "proposal payload must be a JSON object",
        ));
    }
    Ok(())
}

fn state_filter_sql(state: &str) -> DbResult<&'static str> {
    match state {
        "pending" => Ok(" AND state = 'pending'"),
        "resolved" => Ok(" AND state != 'pending'"),
        "all" => Ok(""),
        _ => Err(DatabaseError::invalid(
            "proposal state must be pending, resolved, or all",
        )),
    }
}

fn usize_to_i64(value: usize) -> i64 {
    i64::try_from(value).unwrap_or(i64::MAX)
}

impl Database {
    /// Stages one proposal. Past-due pending rows expire first so a
    /// filled queue frees up, then the pending cap, validation, the
    /// insert, and resolved-row pruning share one transaction.
    pub(crate) fn create_mcp_proposal(&self, new: &NewMcpProposal) -> DbResult<McpProposal> {
        self.with_transaction(|conn| {
            let now = chrono::Utc::now();
            let now_text = now.to_rfc3339();
            expire_pending_conn(conn, &now_text)?;
            let pending: i64 = conn.query_row(
                "SELECT COUNT(*) FROM mcp_proposals WHERE state = 'pending'",
                [],
                |row| row.get(0),
            )?;
            if pending >= policy::MAX_PENDING_PROPOSALS as i64 {
                return Err(DatabaseError::invalid(format!(
                    "too many pending proposals (max {})",
                    policy::MAX_PENDING_PROPOSALS
                )));
            }
            validate_new_proposal(new)?;
            let id = Uuid::new_v4().to_string();
            let expires_at =
                (now + chrono::Duration::days(policy::PROPOSAL_EXPIRY_DAYS)).to_rfc3339();
            let payload_json = serde_json::to_string(&new.payload_json)
                .map_err(|error| DatabaseError::Serialization(error.to_string()))?;
            conn.execute(
                "INSERT INTO mcp_proposals(
                     id, kind, state, account_id, client_name, client_version,
                     token_id, token_label, title, summary, reason, payload_json,
                     created_at, updated_at, expires_at)
                 VALUES (?1, ?2, 'pending', ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?12, ?13)",
                params![
                    id,
                    new.kind.as_str(),
                    new.account_id,
                    new.client_name,
                    new.client_version,
                    new.token_id,
                    new.token_label,
                    new.title,
                    new.summary,
                    new.reason,
                    payload_json,
                    now_text,
                    expires_at,
                ],
            )?;
            prune_resolved_conn(conn, now)?;
            match load_proposal_conn(conn, &id)? {
                Some(proposal) => Ok(proposal),
                None => Err(DatabaseError::corrupt("created MCP proposal is missing")),
            }
        })
    }

    /// One proposal by id, expiring it first when it is past due so the
    /// returned state is already `expired`.
    pub(crate) fn get_mcp_proposal(&self, id: &str) -> DbResult<Option<McpProposal>> {
        let id = id.to_string();
        self.with_transaction(|conn| {
            let now = chrono::Utc::now().to_rfc3339();
            expire_pending_conn(conn, &now)?;
            load_proposal_conn(conn, &id)
        })
    }

    /// Proposals matching the state and account filters, newest first.
    /// Both filters run in SQL before `LIMIT`/`OFFSET`, so pagination
    /// is exact and hidden accounts never leak into a page.
    pub(crate) fn list_mcp_proposals(
        &self,
        filter: &ListMcpProposalsFilter,
    ) -> DbResult<Vec<McpProposal>> {
        let state_sql = state_filter_sql(&filter.state)?;
        if filter
            .account_ids
            .as_ref()
            .is_some_and(|accounts| accounts.is_empty())
        {
            return Ok(Vec::new());
        }
        let mut sql =
            format!("SELECT {PROPOSAL_COLUMNS} FROM mcp_proposals WHERE 1 = 1{state_sql}");
        let mut values: Vec<Value> = Vec::new();
        if let Some(accounts) = &filter.account_ids {
            let marks = std::iter::repeat_n("?", accounts.len())
                .collect::<Vec<_>>()
                .join(",");
            sql.push_str(&format!(" AND lower(account_id) IN ({marks})"));
            values.extend(
                accounts
                    .iter()
                    .map(|account| Value::Text(account.to_ascii_lowercase())),
            );
        }
        sql.push_str(" ORDER BY created_at DESC, id DESC LIMIT ? OFFSET ?");
        values.push(Value::Integer(usize_to_i64(filter.limit)));
        values.push(Value::Integer(usize_to_i64(filter.offset)));

        self.with_transaction(|conn| {
            let now = chrono::Utc::now().to_rfc3339();
            expire_pending_conn(conn, &now)?;
            let mut stmt = conn.prepare(&sql)?;
            let rows = stmt.query_map(params_from_iter(values), raw_proposal)?;
            let mut proposals = Vec::new();
            for raw in rows {
                proposals.push(decode_proposal(raw?)?);
            }
            Ok(proposals)
        })
    }

    /// Cancels a pending proposal the caller may see. A missing row
    /// and a row on a hidden account both answer `Ok(None)` so the
    /// two stay indistinguishable; a visible row that is no longer
    /// pending is refused.
    pub(crate) fn cancel_mcp_proposal(
        &self,
        id: &str,
        visible_accounts: &[String],
    ) -> DbResult<Option<McpProposal>> {
        let visible: Vec<String> = visible_accounts
            .iter()
            .map(|account| account.to_ascii_lowercase())
            .collect();
        self.with_transaction(|conn| {
            let now = chrono::Utc::now().to_rfc3339();
            expire_pending_conn(conn, &now)?;
            let Some(proposal) = load_proposal_conn(conn, id)? else {
                return Ok(None);
            };
            if !visible.contains(&proposal.account_id.to_ascii_lowercase()) {
                return Ok(None);
            }
            if proposal.state != McpProposalState::Pending {
                return Err(DatabaseError::invalid(
                    "only pending proposals can be canceled",
                ));
            }
            let changed = conn.execute(
                "UPDATE mcp_proposals
                 SET state = 'canceled', updated_at = ?2, resolved_at = ?2
                 WHERE id = ?1 AND state = 'pending'",
                params![id, now],
            )?;
            if changed == 0 {
                return Ok(None);
            }
            load_proposal_conn(conn, id)
        })
    }

    /// Moves a pending, non-expired proposal to its next state in one atomic
    /// update, so a cancel racing a resolution wins exactly once.
    /// `Ok(None)` means the row is missing, expired, or already resolved.
    pub(crate) fn transition_mcp_proposal(
        &self,
        id: &str,
        next_state: McpProposalState,
        result_json: Option<&serde_json::Value>,
        error: Option<&str>,
    ) -> DbResult<Option<McpProposal>> {
        let result_text = result_json
            .map(serde_json::to_string)
            .transpose()
            .map_err(|error| DatabaseError::Serialization(error.to_string()))?;
        self.with_transaction(|conn| {
            let now = chrono::Utc::now().to_rfc3339();
            expire_pending_conn(conn, &now)?;
            let changed = conn.execute(
                "UPDATE mcp_proposals
                 SET state = ?2, result_json = ?3, error = ?4,
                     updated_at = ?5, resolved_at = ?5
                 WHERE id = ?1 AND state = 'pending' AND expires_at > ?5",
                params![id, next_state.as_str(), result_text, error, now],
            )?;
            if changed == 0 {
                return Ok(None);
            }
            load_proposal_conn(conn, id)
        })
    }

    /// Records the final outcome (`approved` with `result_json`, or `voided` /
    /// `failed` with `error`) on a row that was already atomically claimed as
    /// `approved` before its side effect ran.
    pub(crate) fn finalize_approved_mcp_proposal(
        &self,
        id: &str,
        final_state: McpProposalState,
        result_json: Option<&serde_json::Value>,
        error: Option<&str>,
    ) -> DbResult<Option<McpProposal>> {
        let result_text = result_json
            .map(serde_json::to_string)
            .transpose()
            .map_err(|error| DatabaseError::Serialization(error.to_string()))?;
        self.with_transaction(|conn| {
            let now = chrono::Utc::now().to_rfc3339();
            let changed = conn.execute(
                "UPDATE mcp_proposals
                 SET state = ?2, result_json = ?3, error = ?4,
                     updated_at = ?5, resolved_at = ?5
                 WHERE id = ?1 AND state = 'approved'",
                params![id, final_state.as_str(), result_text, error, now],
            )?;
            if changed == 0 {
                return Ok(None);
            }
            load_proposal_conn(conn, id)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn new_proposal(kind: McpProposalKind, account_id: &str) -> NewMcpProposal {
        NewMcpProposal {
            kind,
            account_id: account_id.into(),
            client_name: "Test Client".into(),
            client_version: "1.0".into(),
            token_id: Some("tok-1".into()),
            token_label: Some("Test token".into()),
            title: "Send the draft".into(),
            summary: "A staged send".into(),
            reason: Some("please review".into()),
            payload_json: serde_json::json!({ "draftId": "d1", "revision": 1 }),
        }
    }

    fn filter(state: &str, account_ids: Option<Vec<String>>) -> ListMcpProposalsFilter {
        ListMcpProposalsFilter {
            state: state.into(),
            account_ids,
            limit: 100,
            offset: 0,
        }
    }

    /// Moves one row's expiry into the distant past so the next read
    /// lazily expires it.
    fn backdate_expiry(db: &Database, id: &str) {
        db.connection()
            .unwrap()
            .execute(
                "UPDATE mcp_proposals SET expires_at = '2000-01-01T00:00:00+00:00' WHERE id = ?1",
                [id],
            )
            .unwrap();
    }

    fn count_rows(db: &Database) -> i64 {
        db.connection()
            .unwrap()
            .query_row("SELECT COUNT(*) FROM mcp_proposals", [], |row| row.get(0))
            .unwrap()
    }

    #[test]
    fn create_round_trips_and_sets_expiry() {
        let db = Database::open_memory();
        let created = db
            .create_mcp_proposal(&new_proposal(McpProposalKind::SendDraft, "you@example.com"))
            .unwrap();
        assert_eq!(created.kind, McpProposalKind::SendDraft);
        assert_eq!(created.state, McpProposalState::Pending);
        assert_eq!(created.account_id, "you@example.com");
        assert_eq!(created.token_id.as_deref(), Some("tok-1"));
        assert_eq!(created.payload_json["draftId"], "d1");
        assert_eq!(created.result_json, None);
        assert_eq!(created.resolved_at, None);
        assert!(
            created.expires_at > created.created_at,
            "expiry is a week out"
        );

        let loaded = db.get_mcp_proposal(&created.id).unwrap().unwrap();
        assert_eq!(loaded, created);
        assert_eq!(
            McpProposalKind::parse("calendar_create"),
            Some(McpProposalKind::CalendarCreate)
        );
        assert_eq!(McpProposalKind::parse("bogus"), None);
        assert_eq!(
            McpProposalState::parse("edited_by_user"),
            Some(McpProposalState::EditedByUser)
        );
        assert_eq!(McpProposalState::EditedByUser.as_str(), "edited_by_user");
    }

    #[test]
    fn create_validates_inputs() {
        let db = Database::open_memory();
        let base = new_proposal(McpProposalKind::SendDraft, "you@example.com");

        let mut blank_account = base.clone();
        blank_account.account_id = "   ".into();
        assert!(matches!(
            db.create_mcp_proposal(&blank_account),
            Err(DatabaseError::Validation(_))
        ));

        let mut blank_client = base.clone();
        blank_client.client_name = String::new();
        assert!(db.create_mcp_proposal(&blank_client).is_err());

        let mut blank_title = base.clone();
        blank_title.title = " ".into();
        assert!(db.create_mcp_proposal(&blank_title).is_err());

        let mut long_reason = base.clone();
        long_reason.reason = Some("r".repeat(policy::MAX_PROPOSAL_REASON_CHARS + 1));
        assert!(db.create_mcp_proposal(&long_reason).is_err());

        let mut array_payload = base;
        array_payload.payload_json = serde_json::json!(["not", "an", "object"]);
        assert!(db.create_mcp_proposal(&array_payload).is_err());

        assert_eq!(count_rows(&db), 0, "refused creates insert nothing");
    }

    #[test]
    fn pending_cap_refuses_the_fifty_first() {
        let db = Database::open_memory();
        let mut first_id = None;
        for _ in 0..policy::MAX_PENDING_PROPOSALS {
            let created = db
                .create_mcp_proposal(&new_proposal(
                    McpProposalKind::CalendarCreate,
                    "you@example.com",
                ))
                .unwrap();
            if first_id.is_none() {
                first_id = Some(created.id);
            }
        }
        assert!(matches!(
            db.create_mcp_proposal(&new_proposal(
                McpProposalKind::CalendarCreate,
                "you@example.com"
            )),
            Err(DatabaseError::Validation(_))
        ));

        // Resolving one frees a slot.
        let first_id = first_id.unwrap_or_default();
        db.transition_mcp_proposal(&first_id, McpProposalState::Declined, None, None)
            .unwrap()
            .unwrap();
        assert!(db
            .create_mcp_proposal(&new_proposal(
                McpProposalKind::CalendarCreate,
                "you@example.com"
            ))
            .is_ok());
    }

    #[test]
    fn get_list_and_cancel_expire_past_due_rows() {
        let db = Database::open_memory();
        let a = db
            .create_mcp_proposal(&new_proposal(McpProposalKind::SendDraft, "you@example.com"))
            .unwrap();
        let b = db
            .create_mcp_proposal(&new_proposal(McpProposalKind::SendDraft, "you@example.com"))
            .unwrap();
        backdate_expiry(&db, &a.id);

        let loaded = db.get_mcp_proposal(&a.id).unwrap().unwrap();
        assert_eq!(loaded.state, McpProposalState::Expired);
        assert!(loaded.resolved_at.is_some());

        backdate_expiry(&db, &b.id);
        let pending = db.list_mcp_proposals(&filter("pending", None)).unwrap();
        assert!(pending.is_empty(), "list expires past-due rows too");
        let resolved = db.list_mcp_proposals(&filter("resolved", None)).unwrap();
        assert_eq!(resolved.len(), 2);
        assert!(resolved
            .iter()
            .all(|p| p.state == McpProposalState::Expired));

        let c = db
            .create_mcp_proposal(&new_proposal(McpProposalKind::SendDraft, "you@example.com"))
            .unwrap();
        backdate_expiry(&db, &c.id);
        let cancel = db.cancel_mcp_proposal(&c.id, &["you@example.com".to_string()]);
        assert!(matches!(cancel, Err(DatabaseError::Validation(_))));
        assert_eq!(
            db.get_mcp_proposal(&c.id).unwrap().unwrap().state,
            McpProposalState::Expired
        );
        assert_eq!(db.get_mcp_proposal("missing").unwrap(), None);
    }

    #[test]
    fn retention_pruning_drops_old_resolved_rows() {
        let db = Database::open_memory();
        let old = db
            .create_mcp_proposal(&new_proposal(McpProposalKind::SendDraft, "you@example.com"))
            .unwrap();
        db.transition_mcp_proposal(&old.id, McpProposalState::Declined, None, None)
            .unwrap()
            .unwrap();
        db.connection()
            .unwrap()
            .execute(
                "UPDATE mcp_proposals
                 SET resolved_at = '2000-01-01T00:00:00+00:00', updated_at = '2000-01-01T00:00:00+00:00'
                 WHERE id = ?1",
                [&old.id],
            )
            .unwrap();

        // The next create prunes it.
        db.create_mcp_proposal(&new_proposal(McpProposalKind::SendDraft, "you@example.com"))
            .unwrap();
        assert_eq!(db.get_mcp_proposal(&old.id).unwrap(), None);
    }

    #[test]
    fn row_count_pruning_keeps_pending_and_newest_resolved() {
        let db = Database::open_memory();
        let pending = db
            .create_mcp_proposal(&new_proposal(McpProposalKind::SendDraft, "you@example.com"))
            .unwrap();
        let now = chrono::Utc::now().to_rfc3339();
        {
            let conn = db.connection().unwrap();
            for index in 0..(policy::MAX_PROPOSAL_ROWS + 5) {
                conn.execute(
                    "INSERT INTO mcp_proposals(
                         id, kind, state, account_id, client_name, client_version,
                         title, summary, payload_json, result_json,
                         created_at, updated_at, expires_at, resolved_at)
                     VALUES (?1, 'send_draft', 'declined', 'you@example.com', 'C', '1',
                             't', 's', '{}', NULL, ?2, ?2, ?2, ?2)",
                    rusqlite::params![format!("seed-{index:04}"), now],
                )
                .unwrap();
            }
        }
        assert_eq!(count_rows(&db), policy::MAX_PROPOSAL_ROWS + 6);

        db.create_mcp_proposal(&new_proposal(McpProposalKind::SendDraft, "you@example.com"))
            .unwrap();
        assert_eq!(count_rows(&db), policy::MAX_PROPOSAL_ROWS);
        assert_eq!(
            db.get_mcp_proposal(&pending.id).unwrap().unwrap().state,
            McpProposalState::Pending,
            "pending rows are never pruned"
        );
    }

    #[test]
    fn list_filters_state_and_accounts_in_sql_before_paging() {
        let db = Database::open_memory();
        let mut mine = Vec::new();
        for _ in 0..3 {
            mine.push(
                db.create_mcp_proposal(&new_proposal(
                    McpProposalKind::CalendarUpdate,
                    "You@Example.com",
                ))
                .unwrap()
                .id,
            );
        }
        let other = db
            .create_mcp_proposal(&new_proposal(
                McpProposalKind::SendDraft,
                "other@example.com",
            ))
            .unwrap();
        db.transition_mcp_proposal(&mine[0], McpProposalState::Declined, None, None)
            .unwrap()
            .unwrap();

        // Case-insensitive account match, pending only.
        let pending_mine = db
            .list_mcp_proposals(&filter(
                "pending",
                Some(vec!["you@example.COM".to_string()]),
            ))
            .unwrap();
        assert_eq!(pending_mine.len(), 2);
        assert!(pending_mine.iter().all(|p| p.id != other.id));

        // An empty account set matches nothing; no filter matches all.
        assert!(db
            .list_mcp_proposals(&filter("all", Some(Vec::new())))
            .unwrap()
            .is_empty());
        assert_eq!(
            db.list_mcp_proposals(&filter("all", None)).unwrap().len(),
            4
        );
        let resolved = db.list_mcp_proposals(&filter("resolved", None)).unwrap();
        assert_eq!(resolved.len(), 1);
        assert_eq!(resolved[0].id, mine[0]);

        // Pagination is exact: pages are disjoint and cover the set.
        let page = |offset: usize, limit: usize| {
            db.list_mcp_proposals(&ListMcpProposalsFilter {
                state: "pending".into(),
                account_ids: Some(vec!["you@example.com".to_string()]),
                limit,
                offset,
            })
            .unwrap()
        };
        let first_page = page(0, 1);
        let second_page = page(1, 1);
        assert_eq!(first_page.len(), 1);
        assert_eq!(second_page.len(), 1);
        assert_ne!(first_page[0].id, second_page[0].id);
        assert!(page(2, 1).is_empty());

        assert!(matches!(
            db.list_mcp_proposals(&filter("bogus", None)),
            Err(DatabaseError::Validation(_))
        ));
    }

    #[test]
    fn cancel_hides_missing_and_hidden_rows_identically() {
        let db = Database::open_memory();
        let created = db
            .create_mcp_proposal(&new_proposal(McpProposalKind::SendDraft, "you@example.com"))
            .unwrap();
        let visible = vec!["you@example.com".to_string()];

        assert_eq!(db.cancel_mcp_proposal("missing", &visible).unwrap(), None);
        assert_eq!(
            db.cancel_mcp_proposal(&created.id, &["other@example.com".to_string()])
                .unwrap(),
            None
        );
        assert_eq!(
            db.get_mcp_proposal(&created.id).unwrap().unwrap().state,
            McpProposalState::Pending,
            "a hidden cancel changes nothing"
        );

        // Visibility is case-insensitive.
        let canceled = db
            .cancel_mcp_proposal(&created.id, &["YOU@example.com".to_string()])
            .unwrap()
            .unwrap();
        assert_eq!(canceled.state, McpProposalState::Canceled);
        assert!(canceled.resolved_at.is_some());

        // A resolved proposal refuses a second cancel, visibly.
        assert!(matches!(
            db.cancel_mcp_proposal(&created.id, &visible),
            Err(DatabaseError::Validation(_))
        ));
    }

    #[test]
    fn transition_is_atomic_and_reports_races_as_none() {
        let db = Database::open_memory();
        let created = db
            .create_mcp_proposal(&new_proposal(McpProposalKind::SendDraft, "you@example.com"))
            .unwrap();
        let result = serde_json::json!({ "outboxId": "o1", "status": "undo_pending" });
        let approved = db
            .transition_mcp_proposal(&created.id, McpProposalState::Approved, Some(&result), None)
            .unwrap()
            .unwrap();
        assert_eq!(approved.state, McpProposalState::Approved);
        assert_eq!(approved.result_json, Some(result));
        assert!(approved.resolved_at.is_some());

        // Already resolved (or missing): no second transition lands.
        assert_eq!(
            db.transition_mcp_proposal(&created.id, McpProposalState::Declined, None, None)
                .unwrap(),
            None
        );
        assert_eq!(
            db.transition_mcp_proposal("missing", McpProposalState::Declined, None, None)
                .unwrap(),
            None
        );
        let reloaded = db.get_mcp_proposal(&created.id).unwrap().unwrap();
        assert_eq!(reloaded.state, McpProposalState::Approved);
    }
}
