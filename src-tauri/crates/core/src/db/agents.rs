//! SQLite persistence for standing Inbox Assistants, runs, and proposals.

use std::collections::HashMap;

use rusqlite::{params, params_from_iter, types::Value, Connection, OptionalExtension};
use serde::{de::DeserializeOwned, Serialize};
use uuid::Uuid;

use super::{decode_json, Database, DatabaseError, DbResult};
use crate::agents::candidates::CandidateBatch;
use crate::agents::policy::*;
use crate::agents::runner::RunExecutionReport;
use crate::agents::{
    AgentId, AiRunConfig, InboxAgentConfig, InboxAgentLastRun, InboxAgentProposal, InboxAgentRun,
    InboxAgentRunCost, InboxAgentRunUsage, InboxAgentsSnapshot, ProposalEvidence, ProposalKind,
    ProposalPayload, ProposalState, RunState, UpdateInboxAgentConfig,
};
use crate::ai::AiProvider;

#[path = "agents/candidates.rs"]
mod candidates;
use candidates::select_candidates;

const RUNNER_ENABLED_KEY: &str = "inbox_agent_runner_enabled";
const AI_CONFIG_KEY: &str = "inbox_agent_ai_config";
const AI_PROVIDER_STORAGE_KEY: &str = "threestrands.settings.ai.provider";

fn encode<T: Serialize>(value: &T) -> DbResult<String> {
    serde_json::to_string(value).map_err(|e| DatabaseError::Serialization(e.to_string()))
}

fn decode<T: DeserializeOwned>(raw: &str) -> DbResult<T> {
    serde_json::from_str(raw).map_err(|e| DatabaseError::corrupt(e.to_string()))
}

fn runner_enabled_conn(conn: &Connection) -> DbResult<bool> {
    Ok(conn
        .query_row(
            "SELECT value != 'false' FROM compose_settings WHERE key = ?1",
            [RUNNER_ENABLED_KEY],
            |r| r.get(0),
        )
        .optional()?
        .unwrap_or(true))
}

fn saved_ai_config_conn(conn: &Connection) -> DbResult<Option<AiRunConfig>> {
    let raw: Option<String> = conn
        .query_row(
            "SELECT value FROM compose_settings WHERE key = ?1",
            [AI_CONFIG_KEY],
            |r| r.get(0),
        )
        .optional()?;
    raw.as_deref().map(decode).transpose()
}

/// Persists `ai` (upserting `Some`, deleting `None`) and rewrites the
/// `ai_config_json` of still-queued runs to match, so no queued run later
/// executes with a superseded or disabled AI config. Runs in any other
/// state keep their stored config.
fn save_ai_config_conn(conn: &Connection, ai: Option<&AiRunConfig>) -> DbResult<()> {
    let encoded = ai.map(encode).transpose()?;
    if let Some(value) = encoded.as_deref() {
        conn.execute(
            "INSERT INTO compose_settings(key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![AI_CONFIG_KEY, value],
        )?;
    } else {
        conn.execute(
            "DELETE FROM compose_settings WHERE key = ?1",
            [AI_CONFIG_KEY],
        )?;
    }
    conn.execute(
        "UPDATE inbox_agent_runs SET ai_config_json = ?1 WHERE state = 'queued'",
        params![encoded],
    )?;
    Ok(())
}

/// Fail-closed backstop for when the frontend `save_inbox_agent_ai_config`
/// sync fails after turning AI Provider off: `client_storage` is written
/// via its own `client_storage_update` IPC before that sync runs, so a
/// persisted provider of exactly `"none"` vetoes a stale saved config or
/// a queued run's stored config. An absent row allows the saved config
/// (legacy/headless behaviour); any other provider string also allows it.
fn ai_config_allowed_by_client_storage_conn(
    conn: &Connection,
    cfg: &AiRunConfig,
) -> DbResult<bool> {
    if matches!(cfg.provider, AiProvider::None) {
        return Ok(false);
    }
    let raw: Option<String> = conn
        .query_row(
            "SELECT value FROM client_storage WHERE key = ?1",
            [AI_PROVIDER_STORAGE_KEY],
            |r| r.get(0),
        )
        .optional()?;
    Ok(raw.as_deref() != Some("none"))
}

fn default_config(agent_id: AgentId) -> InboxAgentConfig {
    let entry = agent_id.catalog();
    InboxAgentConfig {
        agent_id,
        name: entry.name.into(),
        description: entry.description.into(),
        enabled: false,
        age_days: entry.default_age_days,
        max_threads_per_run: entry.default_max_threads,
        include_starred: entry.default_include_starred,
        account_id: None,
        schedule_hours: entry.default_schedule_hours,
        last_run: None,
        recent_runs: Vec::new(),
        updated_at: 0,
    }
}

fn load_configs_conn(conn: &Connection) -> DbResult<Vec<InboxAgentConfig>> {
    let mut map: HashMap<AgentId, InboxAgentConfig> = AgentId::ALL
        .into_iter()
        .map(|id| (id, default_config(id)))
        .collect();
    let mut stmt = conn.prepare(
        "SELECT agent_id, enabled, age_days, max_threads_per_run, include_starred,
                account_id, schedule_hours, updated_at
         FROM inbox_agent_configs",
    )?;
    let rows = stmt.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, i64>(1)? != 0,
            row.get::<_, i64>(2)?,
            row.get::<_, i64>(3)?,
            row.get::<_, i64>(4)? != 0,
            row.get::<_, Option<String>>(5)?,
            row.get::<_, Option<i64>>(6)?,
            row.get::<_, i64>(7)?,
        ))
    })?;
    for row in rows {
        let (
            raw_id,
            enabled,
            age_days,
            max_threads_per_run,
            include_starred,
            account_id,
            schedule_hours,
            updated_at,
        ) = row?;
        let Some(agent_id) = AgentId::parse(&raw_id) else {
            continue;
        };
        if let Some(cfg) = map.get_mut(&agent_id) {
            cfg.enabled = enabled;
            cfg.age_days = age_days;
            cfg.max_threads_per_run = max_threads_per_run;
            cfg.include_starred = include_starred;
            cfg.account_id = account_id;
            cfg.schedule_hours = schedule_hours;
            cfg.updated_at = updated_at;
        }
    }
    let mut configs = Vec::new();
    for id in AgentId::ALL {
        let mut cfg = map.remove(&id).unwrap();
        cfg.last_run = last_run_conn(conn, id)?;
        cfg.recent_runs = recent_runs_conn(conn, id)?;
        configs.push(cfg);
    }
    Ok(configs)
}

/// The assistant's most recently finished run. Paused, cancelled, queued and
/// running runs don't count.
fn last_run_conn(conn: &Connection, agent_id: AgentId) -> DbResult<Option<InboxAgentLastRun>> {
    let found = conn
        .query_row(
            "SELECT id, account_id, state, reason, scanned_count, proposed_count, finished_at,
                    usage_recorded
             FROM inbox_agent_runs
             WHERE agent_id = ?1 AND state IN ('completed', 'failed') AND finished_at IS NOT NULL
             ORDER BY finished_at DESC, created_at DESC, id DESC
             LIMIT 1",
            [agent_id.as_str()],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    InboxAgentLastRun {
                        account_id: r.get(1)?,
                        state: parse_run_state(&r.get::<_, String>(2)?),
                        error: r.get(3)?,
                        scanned: r.get(4)?,
                        proposed: r.get(5)?,
                        finished_at: r.get(6)?,
                        usage_recorded: r.get::<_, i64>(7)? != 0,
                        usage: Vec::new(),
                    },
                ))
            },
        )
        .optional()?;
    let Some((run_id, mut last_run)) = found else {
        return Ok(None);
    };
    last_run.usage = run_usage_conn(conn, &run_id)?;
    Ok(Some(last_run))
}

fn usage_from_row(r: &rusqlite::Row<'_>, offset: usize) -> rusqlite::Result<InboxAgentRunUsage> {
    Ok(InboxAgentRunUsage {
        provider: r.get(offset)?,
        model: r.get(offset + 1)?,
        requests: r.get(offset + 2)?,
        input_tokens: r.get(offset + 3)?,
        output_tokens: r.get(offset + 4)?,
        reported_cost_requests: r.get(offset + 5)?,
        reported_cost_usd: r.get(offset + 6)?,
    })
}

fn run_usage_conn(conn: &Connection, run_id: &str) -> DbResult<Vec<InboxAgentRunUsage>> {
    let mut stmt = conn.prepare(
        "SELECT provider, model, requests, input_tokens, output_tokens,
                reported_cost_requests, reported_cost_usd
         FROM inbox_agent_run_usage WHERE run_id = ?1 ORDER BY provider, model",
    )?;
    let rows = stmt.query_map([run_id], |r| usage_from_row(r, 0))?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// The assistant's 10 newest completed runs with measured usage, with their
/// usage rows, in one query.
fn recent_runs_conn(conn: &Connection, agent_id: AgentId) -> DbResult<Vec<InboxAgentRunCost>> {
    let mut stmt = conn.prepare(
        "SELECT r.id, r.finished_at, r.account_id,
                u.provider, u.model, u.requests, u.input_tokens, u.output_tokens,
                u.reported_cost_requests, u.reported_cost_usd
         FROM (SELECT id, finished_at, account_id, created_at FROM inbox_agent_runs
               WHERE agent_id = ?1 AND state = 'completed' AND usage_recorded = 1
                 AND finished_at IS NOT NULL
               ORDER BY finished_at DESC, created_at DESC, id DESC
               LIMIT 10) r
         LEFT JOIN inbox_agent_run_usage u ON u.run_id = r.id
         ORDER BY r.finished_at DESC, r.created_at DESC, r.id DESC, u.provider, u.model",
    )?;
    let mut runs: Vec<InboxAgentRunCost> = Vec::new();
    let mut rows = stmt.query([agent_id.as_str()])?;
    while let Some(r) = rows.next()? {
        let id: String = r.get(0)?;
        if runs.last().map(|run| run.run_id.as_str()) != Some(id.as_str()) {
            runs.push(InboxAgentRunCost {
                run_id: id,
                finished_at: r.get(1)?,
                account_id: r.get(2)?,
                usage: Vec::new(),
            });
        }
        if r.get::<_, Option<String>>(3)?.is_some() {
            if let Some(run) = runs.last_mut() {
                run.usage.push(usage_from_row(r, 3)?);
            }
        }
    }
    Ok(runs)
}

/// When the assistant last finished a run covering exactly this scope: `None`
/// matches only all-accounts runs, an email matches case-insensitively.
fn last_finished_in_scope_conn(
    conn: &Connection,
    agent_id: AgentId,
    account_id: Option<&str>,
) -> DbResult<Option<i64>> {
    Ok(conn.query_row(
        "SELECT MAX(finished_at) FROM inbox_agent_runs
             WHERE agent_id = ?1 AND state IN ('completed', 'failed')
               AND finished_at IS NOT NULL
               AND ((?2 IS NULL AND account_id IS NULL)
                    OR lower(account_id) = lower(?2))",
        params![agent_id.as_str(), account_id],
        |r| r.get::<_, Option<i64>>(0),
    )?)
}

fn agent_run_active_conn(conn: &Connection, agent_id: AgentId) -> DbResult<bool> {
    Ok(conn.query_row(
        "SELECT EXISTS(
             SELECT 1 FROM inbox_agent_runs
             WHERE agent_id = ?1 AND state IN ('queued', 'running')
         )",
        [agent_id.as_str()],
        |r| r.get(0),
    )?)
}

/// A scheduled agent is due when its interval has elapsed since its last
/// finished run and it has no queued or running run that enqueueing would
/// skip anyway.
fn scheduled_config_due_conn(
    conn: &Connection,
    cfg: &InboxAgentConfig,
    now: i64,
) -> DbResult<bool> {
    let Some(hours) = cfg.schedule_hours else {
        return Ok(false);
    };
    if !cfg.enabled || agent_run_active_conn(conn, cfg.agent_id)? {
        return Ok(false);
    }
    Ok(
        last_finished_in_scope_conn(conn, cfg.agent_id, cfg.account_id.as_deref())?
            .is_none_or(|last| last.saturating_add(hours.saturating_mul(3600)) <= now),
    )
}

fn ensure_config_row(conn: &Connection, agent_id: AgentId, now: i64) -> DbResult<()> {
    let def = default_config(agent_id);
    conn.execute(
        "INSERT OR IGNORE INTO inbox_agent_configs(
            agent_id, enabled, age_days, max_threads_per_run, include_starred,
            account_id, schedule_hours, updated_at
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        params![
            agent_id.as_str(),
            i64::from(def.enabled),
            def.age_days,
            def.max_threads_per_run,
            i64::from(def.include_starred),
            def.account_id,
            def.schedule_hours,
            now
        ],
    )?;
    Ok(())
}

fn parse_run_state(raw: &str) -> RunState {
    match raw {
        "queued" => RunState::Queued,
        "running" => RunState::Running,
        "paused" => RunState::Paused,
        "completed" => RunState::Completed,
        "failed" => RunState::Failed,
        _ => RunState::Cancelled,
    }
}

fn list_active_runs_conn(conn: &Connection) -> DbResult<Vec<InboxAgentRun>> {
    let mut stmt = conn.prepare(
        "SELECT id, agent_id, account_id, state, reason, scanned_count, proposed_count,
                created_at, started_at, finished_at
         FROM inbox_agent_runs
         WHERE state IN ('queued', 'running')
         ORDER BY created_at ASC",
    )?;
    let rows = stmt.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, Option<String>>(2)?,
            row.get::<_, String>(3)?,
            row.get::<_, Option<String>>(4)?,
            row.get::<_, i64>(5)?,
            row.get::<_, i64>(6)?,
            row.get::<_, i64>(7)?,
            row.get::<_, Option<i64>>(8)?,
            row.get::<_, Option<i64>>(9)?,
        ))
    })?;
    let mut out = Vec::new();
    for row in rows {
        let (
            id,
            raw_agent,
            account_id,
            state_raw,
            reason,
            scanned_count,
            proposed_count,
            created_at,
            started_at,
            finished_at,
        ) = row?;
        let Some(agent_id) = AgentId::parse(&raw_agent) else {
            continue;
        };
        out.push(InboxAgentRun {
            id,
            agent_id,
            account_id,
            state: parse_run_state(&state_raw),
            reason,
            scanned_count,
            proposed_count,
            created_at,
            started_at,
            finished_at,
        });
    }
    Ok(out)
}

fn enqueue_run_conn(
    conn: &Connection,
    agent_id: AgentId,
    ai_config: Option<&AiRunConfig>,
    account_id: Option<&str>,
    now: i64,
) -> DbResult<bool> {
    if !runner_enabled_conn(conn)? {
        return Err(DatabaseError::invalid(
            "Inbox assistants are paused. Resume them before running.",
        ));
    }
    if agent_run_active_conn(conn, agent_id)? {
        return Ok(false);
    }
    let effective_ai = ai_config.map(encode).transpose()?;
    let id = Uuid::new_v4().to_string();
    conn.execute(
        "INSERT INTO inbox_agent_runs(
            id, agent_id, account_id, state, ai_config_json,
            scanned_count, proposed_count, created_at
         ) VALUES (?1, ?2, ?3, 'queued', ?4, 0, 0, ?5)",
        params![id, agent_id.as_str(), account_id, effective_ai, now],
    )?;
    Ok(true)
}

/// The joined proposal/thread columns every proposal read decodes,
/// in the order [`agent_proposal_row`] returns them.
const AGENT_PROPOSAL_SELECT: &str =
    "SELECT p.id, p.agent_id, p.account_id, p.thread_id, p.thread_revision,
                t.subject, t.participants_json,
                CASE WHEN p.kind = 'draft_follow_up'
                     THEN t.last_message_at
                     ELSE COALESCE(NULLIF(t.last_received_at, ''), t.last_message_at)
                END,
                t.snippet, t.unread, t.starred,
                p.kind, p.state, p.headline, p.reason,
                p.payload_json, p.evidence_json, p.created_at, p.updated_at,
                (SELECT m.sender FROM messages m
                 WHERE m.thread_id = t.id
                 ORDER BY m.sent_at DESC LIMIT 1) AS latest_sender
         FROM inbox_agent_proposals p
         JOIN threads t ON t.id = p.thread_id";

/// One joined row before agent/kind/state parsing: ids and raw
/// kind/state strings, the sender the row shows, then payload text.
type AgentProposalTuple = (
    String,
    String,
    String,
    String,
    String,
    String,
    String,
    String,
    String,
    bool,
    bool,
    String,
    String,
    String,
    String,
    String,
    String,
    i64,
    i64,
);

fn agent_proposal_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<AgentProposalTuple> {
    let participants = decode_json(row.get::<_, String>(6)?)?;
    let latest_sender: Option<String> = row.get(19)?;
    let sender = latest_sender
        .filter(|s| !s.trim().is_empty())
        .or_else(|| participants.first().cloned())
        .unwrap_or_default();
    Ok((
        row.get::<_, String>(0)?,
        row.get::<_, String>(1)?,
        row.get::<_, String>(2)?,
        row.get::<_, String>(3)?,
        row.get::<_, String>(4)?,
        row.get::<_, String>(5)?,
        sender,
        row.get::<_, String>(7)?,
        row.get::<_, String>(8)?,
        row.get::<_, i64>(9)? != 0,
        row.get::<_, i64>(10)? != 0,
        row.get::<_, String>(11)?,
        row.get::<_, String>(12)?,
        row.get::<_, String>(13)?,
        row.get::<_, String>(14)?,
        row.get::<_, String>(15)?,
        row.get::<_, String>(16)?,
        row.get::<_, i64>(17)?,
        row.get::<_, i64>(18)?,
    ))
}

/// Decodes one joined row into the UI snapshot shape. Rows whose
/// agent, kind, or state no longer parses are skipped (`Ok(None)`),
/// exactly as the snapshot has always skipped them.
fn decode_agent_proposal(raw: AgentProposalTuple) -> DbResult<Option<InboxAgentProposal>> {
    let (
        id,
        raw_agent,
        account_id,
        thread_id,
        thread_revision,
        thread_subject,
        thread_sender,
        thread_last_received_at,
        thread_snippet,
        thread_unread,
        thread_starred,
        raw_kind,
        raw_state,
        headline,
        reason,
        payload_json,
        evidence_json,
        created_at,
        updated_at,
    ) = raw;
    let Some(agent_id) = AgentId::parse(&raw_agent) else {
        return Ok(None);
    };
    let Some(kind) = ProposalKind::parse(&raw_kind) else {
        return Ok(None);
    };
    let Some(state) = ProposalState::parse(&raw_state) else {
        return Ok(None);
    };
    let payload: ProposalPayload = decode(&payload_json)?;
    let display_sender = if kind == ProposalKind::DraftFollowUp {
        payload
            .recipients
            .as_ref()
            .and_then(|list| list.first())
            .cloned()
            .unwrap_or(thread_sender)
    } else {
        thread_sender
    };
    Ok(Some(InboxAgentProposal {
        id,
        agent_id,
        account_id,
        thread_id,
        thread_revision,
        thread_subject,
        thread_sender: display_sender,
        thread_last_received_at,
        thread_snippet,
        thread_unread,
        thread_starred,
        kind,
        state,
        headline,
        reason,
        payload,
        evidence: decode(&evidence_json)?,
        created_at,
        updated_at,
    }))
}

const PROPOSAL_SUPERSEDED_PREDICATE: &str = "(
    NOT EXISTS (
        SELECT 1 FROM threads t
        WHERE t.id = inbox_agent_proposals.thread_id
          AND (inbox_agent_proposals.kind = 'draft_follow_up' OR t.archived = 0)
          AND t.trashed = 0
          AND t.last_message_at = inbox_agent_proposals.thread_revision
          AND NOT EXISTS (
              SELECT 1 FROM conversation_snoozes s
              WHERE s.id = t.id AND json_extract(s.record_json, '$.state') = 'active'
          )
    )
    OR (
        kind = 'draft_follow_up'
        AND (
            EXISTS (
                SELECT 1 FROM tasks k
                WHERE k.thread_id = inbox_agent_proposals.thread_id
                  AND k.status IN ('open', 'in_progress')
                  AND k.kind IN ('waiting_for', 'follow_up')
            )
            OR EXISTS (
                SELECT 1 FROM offered_time_holds h
                JOIN threads t ON t.id = inbox_agent_proposals.thread_id
                WHERE h.account_id = inbox_agent_proposals.account_id
                  AND h.release_reason = 'booked'
                  AND (
                      h.thread_id = t.provider_thread_id
                      OR (h.thread_id IS NULL
                          AND h.sent_message_id IN (SELECT id FROM messages WHERE thread_id = t.id))
                  )
                  AND julianday(h.released_at) >= julianday(inbox_agent_proposals.thread_revision)
            )
        )
    )
    OR (
        agent_id = 'sender_hygiene'
        AND EXISTS (
            SELECT 1 FROM sender_rules r
            WHERE lower(r.account_id) = lower(inbox_agent_proposals.account_id)
              AND (
                  (r.match_kind = 'address'
                   AND r.match_value = json_extract(inbox_agent_proposals.payload_json, '$.senderEmail'))
                  OR (r.match_kind = 'domain'
                   AND r.match_value = substr(
                       json_extract(inbox_agent_proposals.payload_json, '$.senderEmail'),
                       instr(json_extract(inbox_agent_proposals.payload_json, '$.senderEmail'), '@') + 1))
              )
        )
    )
)";

const PROPOSAL_EXPIRED_PREDICATE: &str = "?1 - created_at >= CASE kind
    WHEN 'draft_reply' THEN ?2
    WHEN 'archive_with_summary' THEN ?3
    WHEN 'archive_as_expired' THEN ?4
    WHEN 'archive_as_resolved' THEN ?5
    WHEN 'sender_hygiene' THEN ?6
    WHEN 'digest_item' THEN ?7
    WHEN 'draft_follow_up' THEN ?8
    ELSE NULL END";

fn expiry_params(now: i64) -> [i64; 8] {
    [
        now,
        ProposalKind::DraftReply.expires_after_secs(),
        ProposalKind::ArchiveWithSummary.expires_after_secs(),
        ProposalKind::ArchiveAsExpired.expires_after_secs(),
        ProposalKind::ArchiveAsResolved.expires_after_secs(),
        ProposalKind::SenderHygiene.expires_after_secs(),
        ProposalKind::DigestItem.expires_after_secs(),
        ProposalKind::DraftFollowUp.expires_after_secs(),
    ]
}

fn has_stale_pending_proposals_conn(conn: &Connection, now: i64) -> DbResult<bool> {
    let sql = format!(
        "SELECT EXISTS(
             SELECT 1 FROM inbox_agent_proposals
             WHERE state = 'pending'
               AND ({PROPOSAL_SUPERSEDED_PREDICATE} OR ({PROPOSAL_EXPIRED_PREDICATE}))
         )"
    );
    Ok(conn.query_row(&sql, params_from_iter(expiry_params(now)), |row| row.get(0))?)
}

fn settle_proposals_conn(conn: &Connection, now: i64) -> DbResult<()> {
    // Supersede proposals whose underlying thread moved out of Inbox (for
    // inbox-bound kinds), received a new message, or is currently snoozed;
    // whose draft_follow_up is settled by a waiting/follow-up task or booked
    // offered-time hold; or whose sender_hygiene sender is now muted/blocked.
    let supersede_sql = format!(
        "UPDATE inbox_agent_proposals
         SET state = 'superseded', updated_at = ?1
         WHERE state = 'pending' AND {PROPOSAL_SUPERSEDED_PREDICATE}"
    );
    conn.execute(&supersede_sql, [now])?;

    // What is still pending after those checks and past its kind's limit has
    // gone unanswered: it expires, which blocks re-proposal of the revision.
    let expire_sql = format!(
        "UPDATE inbox_agent_proposals
         SET state = 'expired', updated_at = ?1
         WHERE state = 'pending' AND ({PROPOSAL_EXPIRED_PREDICATE})"
    );
    conn.execute(&expire_sql, params_from_iter(expiry_params(now)))?;
    Ok(())
}

fn list_proposals_conn(
    conn: &Connection,
    account_id: Option<&str>,
) -> DbResult<Vec<InboxAgentProposal>> {
    let mut sql = format!("{AGENT_PROPOSAL_SELECT} WHERE p.state = 'pending'");
    if account_id.is_some() {
        sql.push_str(" AND p.account_id = ?1");
    }
    sql.push_str(" ORDER BY p.created_at DESC, t.last_message_at DESC");

    let mut stmt = conn.prepare(&sql)?;

    let rows = if let Some(account) = account_id {
        stmt.query_map([account], agent_proposal_row)?
            .collect::<Result<Vec<_>, _>>()?
    } else {
        stmt.query_map([], agent_proposal_row)?
            .collect::<Result<Vec<_>, _>>()?
    };

    let mut proposals = Vec::with_capacity(rows.len());
    for raw in rows {
        if let Some(proposal) = decode_agent_proposal(raw)? {
            proposals.push(proposal);
        }
    }
    Ok(proposals)
}

fn read_inbox_agents_snapshot_conn(
    conn: &Connection,
    account_id: Option<&str>,
) -> DbResult<InboxAgentsSnapshot> {
    Ok(InboxAgentsSnapshot {
        runner_enabled: runner_enabled_conn(conn)?,
        agents: load_configs_conn(conn)?,
        active_runs: list_active_runs_conn(conn)?,
        proposals: list_proposals_conn(conn, account_id)?,
    })
}

impl Database {
    pub fn set_inbox_agent_runner_enabled(&self, value: bool, now: i64) -> DbResult<()> {
        self.with_transaction(|conn| {
            conn.execute(
                "INSERT INTO compose_settings(key, value) VALUES (?1, ?2)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                params![RUNNER_ENABLED_KEY, if value { "true" } else { "false" }],
            )?;
            if !value {
                conn.execute(
                    "UPDATE inbox_agent_runs
                     SET state = 'paused', reason = 'disabled', owner = NULL, lease_until = NULL, finished_at = ?1
                     WHERE state IN ('queued', 'running')",
                    [now],
                )?;
            }
            Ok(())
        })
    }

    pub fn save_inbox_agent_ai_config(&self, ai: Option<&AiRunConfig>) -> DbResult<()> {
        self.with_transaction(|conn| save_ai_config_conn(conn, ai))
    }

    pub fn get_inbox_agent_config(&self, agent_id: AgentId) -> DbResult<InboxAgentConfig> {
        self.with_connection(|conn| {
            Ok(load_configs_conn(conn)?
                .into_iter()
                .find(|c| c.agent_id == agent_id)
                .unwrap_or_else(|| default_config(agent_id)))
        })
    }

    pub fn update_inbox_agent_config(
        &self,
        update: &UpdateInboxAgentConfig,
        now: i64,
    ) -> DbResult<InboxAgentConfig> {
        if !(MIN_AGE_DAYS..=MAX_AGE_DAYS).contains(&update.age_days) {
            return Err(DatabaseError::invalid(format!(
                "Age threshold must be between {MIN_AGE_DAYS} and {MAX_AGE_DAYS} days"
            )));
        }
        if !(MIN_THREADS_PER_RUN..=MAX_THREADS_PER_RUN).contains(&update.max_threads_per_run) {
            return Err(DatabaseError::invalid(format!(
                "Max threads per run must be between {MIN_THREADS_PER_RUN} and {MAX_THREADS_PER_RUN}"
            )));
        }
        if !valid_schedule_hours(update.schedule_hours) {
            return Err(DatabaseError::invalid("Unsupported schedule cadence"));
        }
        self.with_transaction(|conn| {
            if let Some(account_id) = update.account_id.as_deref() {
                let exists: bool = conn.query_row(
                    "SELECT EXISTS(SELECT 1 FROM accounts WHERE email = ?1 AND on_this_device = 1)",
                    [account_id],
                    |r| r.get(0),
                )?;
                if !exists {
                    return Err(DatabaseError::invalid(
                        "Selected account is not available on this device",
                    ));
                }
            }
            ensure_config_row(conn, update.agent_id, now)?;
            conn.execute(
                "UPDATE inbox_agent_configs
                 SET enabled = ?2, age_days = ?3, max_threads_per_run = ?4,
                     include_starred = ?5, account_id = ?6, schedule_hours = ?7, updated_at = ?8
                 WHERE agent_id = ?1",
                params![
                    update.agent_id.as_str(),
                    i64::from(update.enabled),
                    update.age_days,
                    update.max_threads_per_run,
                    i64::from(update.include_starred),
                    update.account_id,
                    update.schedule_hours,
                    now
                ],
            )?;
            Ok(load_configs_conn(conn)?
                .into_iter()
                .find(|c| c.agent_id == update.agent_id)
                .unwrap())
        })
    }

    pub fn enqueue_inbox_agent_run(
        &self,
        agent_id: AgentId,
        ai_config: Option<&AiRunConfig>,
        account_id: Option<&str>,
        now: i64,
    ) -> DbResult<bool> {
        self.with_transaction(|conn| {
            save_ai_config_conn(conn, ai_config)?;
            enqueue_run_conn(conn, agent_id, ai_config, account_id, now)
        })
    }

    pub fn enqueue_enabled_inbox_agent_runs(
        &self,
        ai_config: Option<&AiRunConfig>,
        account_id: Option<&str>,
        now: i64,
    ) -> DbResult<usize> {
        self.with_transaction(|conn| {
            save_ai_config_conn(conn, ai_config)?;
            let configs = load_configs_conn(conn)?;
            let mut count = 0usize;
            for cfg in configs {
                if cfg.enabled && enqueue_run_conn(conn, cfg.agent_id, ai_config, account_id, now)?
                {
                    count += 1;
                }
            }
            Ok(count)
        })
    }

    pub fn enqueue_due_scheduled_inbox_agents(&self, now: i64) -> DbResult<()> {
        let has_due = self.with_read_snapshot(|conn| {
            if !runner_enabled_conn(conn)? {
                return Ok(false);
            }
            for cfg in load_configs_conn(conn)? {
                if scheduled_config_due_conn(conn, &cfg, now)? {
                    return Ok(true);
                }
            }
            Ok(false)
        })?;
        if !has_due {
            return Ok(());
        }
        self.with_transaction(|conn| {
            if !runner_enabled_conn(conn)? {
                return Ok(());
            }
            let saved_ai = saved_ai_config_conn(conn)?;
            let scheduled_ai = match saved_ai {
                Some(cfg) if ai_config_allowed_by_client_storage_conn(conn, &cfg)? => Some(cfg),
                _ => None,
            };
            let configs = load_configs_conn(conn)?;
            for cfg in configs {
                if scheduled_config_due_conn(conn, &cfg, now)? {
                    let _ = enqueue_run_conn(
                        conn,
                        cfg.agent_id,
                        scheduled_ai.as_ref(),
                        cfg.account_id.as_deref(),
                        now,
                    )?;
                }
            }
            Ok(())
        })
    }

    pub fn claim_inbox_agent_run(
        &self,
        owner: &str,
        now: i64,
    ) -> DbResult<Option<(InboxAgentRun, Option<AiRunConfig>)>> {
        let has_claimable = self.with_read_snapshot(|conn| {
            if !runner_enabled_conn(conn)? {
                return Ok(false);
            }
            Ok(conn.query_row(
                "SELECT EXISTS(
                     SELECT 1 FROM inbox_agent_runs
                     WHERE state = 'queued'
                        OR (state = 'running' AND lease_until IS NOT NULL AND lease_until <= ?1)
                 )",
                [now],
                |row| row.get::<_, bool>(0),
            )?)
        })?;
        if !has_claimable {
            return Ok(None);
        }
        self.with_transaction(|conn| {
            if !runner_enabled_conn(conn)? {
                return Ok(None);
            }
            let row = conn
                .query_row(
                    "SELECT id, agent_id, account_id, state, reason, ai_config_json,
                            scanned_count, proposed_count, created_at, started_at, finished_at
                     FROM inbox_agent_runs
                     WHERE state = 'queued'
                        OR (state = 'running' AND lease_until IS NOT NULL AND lease_until <= ?1)
                     ORDER BY created_at ASC
                     LIMIT 1",
                    [now],
                    |row| {
                        Ok((
                            row.get::<_, String>(0)?,
                            row.get::<_, String>(1)?,
                            row.get::<_, Option<String>>(2)?,
                            row.get::<_, Option<String>>(4)?,
                            row.get::<_, Option<String>>(5)?,
                            row.get::<_, i64>(6)?,
                            row.get::<_, i64>(7)?,
                            row.get::<_, i64>(8)?,
                            row.get::<_, Option<i64>>(9)?,
                            row.get::<_, Option<i64>>(10)?,
                        ))
                    },
                )
                .optional()?;
            let Some((
                id,
                raw_agent,
                account_id,
                reason,
                ai_json,
                scanned_count,
                proposed_count,
                created_at,
                started_at,
                finished_at,
            )) = row
            else {
                return Ok(None);
            };
            let Some(agent_id) = AgentId::parse(&raw_agent) else {
                conn.execute(
                    "UPDATE inbox_agent_runs SET state = 'failed', reason = 'Unknown assistant', finished_at = ?2 WHERE id = ?1",
                    params![id, now],
                )?;
                return Ok(None);
            };
            let lease_until = now.saturating_add(LEASE_SECONDS);
            let actual_start = started_at.unwrap_or(now);
            conn.execute(
                "UPDATE inbox_agent_runs
                 SET state = 'running', owner = ?2, lease_until = ?3, started_at = ?4
                 WHERE id = ?1",
                params![id, owner, lease_until, actual_start],
            )?;
            let ai_cfg = ai_json.as_deref().map(decode).transpose()?;
            let ai_cfg = match ai_cfg {
                Some(cfg) if ai_config_allowed_by_client_storage_conn(conn, &cfg)? => Some(cfg),
                _ => None,
            };
            Ok(Some((
                InboxAgentRun {
                    id,
                    agent_id,
                    account_id,
                    state: RunState::Running,
                    reason,
                    scanned_count,
                    proposed_count,
                    created_at,
                    started_at: Some(actual_start),
                    finished_at,
                },
                ai_cfg,
            )))
        })
    }

    pub fn renew_inbox_agent_run_lease(
        &self,
        run_id: &str,
        owner: &str,
        now: i64,
    ) -> DbResult<bool> {
        self.with_transaction(|conn| {
            if !runner_enabled_conn(conn)? {
                return Ok(false);
            }
            let updated = conn.execute(
                "UPDATE inbox_agent_runs
                 SET lease_until = ?3
                 WHERE id = ?1 AND owner = ?2 AND state = 'running'",
                params![run_id, owner, now.saturating_add(LEASE_SECONDS)],
            )?;
            Ok(updated > 0)
        })
    }

    pub fn finish_inbox_agent_run(
        &self,
        run_id: &str,
        owner: &str,
        result: Result<RunExecutionReport, String>,
        usage: &[InboxAgentRunUsage],
        now: i64,
    ) -> DbResult<()> {
        self.with_transaction(|conn| {
            let state_str: Option<String> = conn
                .query_row(
                    "SELECT state FROM inbox_agent_runs WHERE id = ?1 AND owner = ?2",
                    params![run_id, owner],
                    |r| r.get(0),
                )
                .optional()?;
            if state_str.as_deref() != Some("running") {
                return Ok(());
            }
            match result {
                Ok(report) => {
                    conn.execute(
                        "UPDATE inbox_agent_runs
                         SET state = 'completed', reason = NULL, scanned_count = ?2, proposed_count = ?3,
                             owner = NULL, lease_until = NULL, finished_at = ?4
                         WHERE id = ?1",
                        params![run_id, report.scanned, report.proposed, now],
                    )?;
                }
                Err(error) => {
                    conn.execute(
                        "UPDATE inbox_agent_runs
                         SET state = 'failed', reason = ?2, owner = NULL, lease_until = NULL, finished_at = ?3
                         WHERE id = ?1",
                        params![run_id, error, now],
                    )?;
                }
            }
            conn.execute(
                "UPDATE inbox_agent_runs SET usage_recorded = 1 WHERE id = ?1",
                [run_id],
            )?;
            conn.execute(
                "DELETE FROM inbox_agent_run_usage WHERE run_id = ?1",
                [run_id],
            )?;
            for row in usage {
                conn.execute(
                    "INSERT INTO inbox_agent_run_usage(
                        run_id, provider, model, requests, input_tokens, output_tokens,
                        reported_cost_requests, reported_cost_usd)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                    params![
                        run_id,
                        row.provider,
                        row.model,
                        row.requests,
                        row.input_tokens,
                        row.output_tokens,
                        row.reported_cost_requests,
                        row.reported_cost_usd
                    ],
                )?;
            }
            Ok(())
        })
    }

    pub fn release_inbox_agent_owner(&self, owner: &str, _now: i64) -> DbResult<()> {
        self.with_transaction(|conn| {
            conn.execute(
                "UPDATE inbox_agent_runs
                 SET state = 'queued', owner = NULL, lease_until = NULL
                 WHERE owner = ?1 AND state = 'running'",
                [owner],
            )?;
            Ok(())
        })
    }

    pub fn with_inbox_agent_candidates(
        &self,
        config: &InboxAgentConfig,
        now: i64,
    ) -> DbResult<CandidateBatch> {
        self.with_connection(|conn| select_candidates(conn, config, now))
    }

    #[allow(clippy::too_many_arguments)]
    pub fn save_inbox_agent_proposal(
        &self,
        agent_id: AgentId,
        account_id: &str,
        thread_id: &str,
        thread_revision: &str,
        kind: ProposalKind,
        headline: &str,
        reason: &str,
        payload: &ProposalPayload,
        evidence: &[ProposalEvidence],
        now: i64,
    ) -> DbResult<bool> {
        self.with_transaction(|conn| {
            let id = Uuid::new_v4().to_string();
            let inserted = conn.execute(
                "INSERT OR IGNORE INTO inbox_agent_proposals(
                    id, agent_id, account_id, thread_id, thread_revision, kind, state,
                    headline, reason, payload_json, evidence_json, created_at, updated_at
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, 'pending', ?7, ?8, ?9, ?10, ?11, ?11)",
                params![
                    id,
                    agent_id.as_str(),
                    account_id,
                    thread_id,
                    thread_revision,
                    kind.as_str(),
                    headline,
                    reason,
                    encode(payload)?,
                    encode(&evidence)?,
                    now
                ],
            )?;
            Ok(inserted > 0)
        })
    }

    pub fn resolve_inbox_agent_proposal(
        &self,
        id: &str,
        state: ProposalState,
        now: i64,
    ) -> DbResult<()> {
        if !matches!(state, ProposalState::Accepted | ProposalState::Dismissed) {
            return Err(DatabaseError::invalid(
                "Proposal resolution must be accepted or dismissed",
            ));
        }
        self.with_transaction(|conn| {
            let changed = conn.execute(
                "UPDATE inbox_agent_proposals SET state = ?2, updated_at = ?3 WHERE id = ?1",
                params![id, state.as_str(), now],
            )?;
            if changed == 0 {
                return Err(DatabaseError::NotFound("Assistant proposal"));
            }
            Ok(())
        })
    }

    pub fn inbox_agents_snapshot(&self, account_id: Option<&str>) -> DbResult<InboxAgentsSnapshot> {
        self.inbox_agents_snapshot_at(account_id, chrono::Utc::now().timestamp())
    }

    /// The snapshot as of `now`, which decides what has expired.
    pub fn inbox_agents_snapshot_at(
        &self,
        account_id: Option<&str>,
        now: i64,
    ) -> DbResult<InboxAgentsSnapshot> {
        let fast = self.with_read_snapshot(|conn| {
            if has_stale_pending_proposals_conn(conn, now)? {
                return Ok(None);
            }
            Ok(Some(read_inbox_agents_snapshot_conn(conn, account_id)?))
        })?;
        if let Some(snapshot) = fast {
            return Ok(snapshot);
        }
        self.with_transaction(|conn| {
            settle_proposals_conn(conn, now)?;
            read_inbox_agents_snapshot_conn(conn, account_id)
        })
    }

    /// Inbox Assistants proposals on the visible accounts, newest
    /// first, in the same shape the snapshot returns.
    /// `state_filter` is `"pending"`, `"resolved"` (anything but
    /// pending), or `"all"`; account (case-insensitive) and state run
    /// in SQL before `LIMIT`/`OFFSET`. Rows are read as stored:
    /// unlike the snapshot this never settles or expires them, so
    /// callers paging the queue see stable pages.
    #[allow(dead_code)]
    pub fn list_inbox_agent_proposals_for_accounts(
        &self,
        visible_accounts: &[String],
        state_filter: &str,
        limit: usize,
        offset: usize,
    ) -> DbResult<Vec<InboxAgentProposal>> {
        let state_sql = match state_filter {
            "pending" => " AND p.state = 'pending'",
            "resolved" => " AND p.state != 'pending'",
            "all" => "",
            _ => {
                return Err(DatabaseError::invalid(
                    "proposal state must be pending, resolved, or all",
                ))
            }
        };
        if visible_accounts.is_empty() {
            return Ok(Vec::new());
        }
        let marks = std::iter::repeat_n("?", visible_accounts.len())
            .collect::<Vec<_>>()
            .join(",");
        let sql = format!(
            "{AGENT_PROPOSAL_SELECT} WHERE 1 = 1{state_sql} AND lower(p.account_id) IN ({marks}) \
             ORDER BY p.created_at DESC, p.id DESC LIMIT ? OFFSET ?"
        );
        let mut values: Vec<Value> = visible_accounts
            .iter()
            .map(|account| Value::Text(account.to_ascii_lowercase()))
            .collect();
        values.push(Value::Integer(i64::try_from(limit).unwrap_or(i64::MAX)));
        values.push(Value::Integer(i64::try_from(offset).unwrap_or(i64::MAX)));
        self.with_connection(|conn| {
            let mut stmt = conn.prepare(&sql)?;
            let rows = stmt
                .query_map(params_from_iter(values), agent_proposal_row)?
                .collect::<Result<Vec<_>, _>>()?;
            let mut proposals = Vec::with_capacity(rows.len());
            for raw in rows {
                if let Some(proposal) = decode_agent_proposal(raw)? {
                    proposals.push(proposal);
                }
            }
            Ok(proposals)
        })
    }

    /// One Inbox Assistants proposal visible to the caller.
    /// `Ok(None)` covers a missing id, an empty visible set, and a
    /// proposal on a hidden account alike.
    #[allow(dead_code)]
    pub fn get_inbox_agent_proposal_for_accounts(
        &self,
        id: &str,
        visible_accounts: &[String],
    ) -> DbResult<Option<InboxAgentProposal>> {
        if visible_accounts.is_empty() {
            return Ok(None);
        }
        let marks = std::iter::repeat_n("?", visible_accounts.len())
            .collect::<Vec<_>>()
            .join(",");
        let sql =
            format!("{AGENT_PROPOSAL_SELECT} WHERE p.id = ?1 AND lower(p.account_id) IN ({marks})");
        let values: Vec<Value> = std::iter::once(Value::Text(id.to_string()))
            .chain(
                visible_accounts
                    .iter()
                    .map(|account| Value::Text(account.to_ascii_lowercase())),
            )
            .collect();
        self.with_connection(|conn| {
            let raw = conn
                .query_row(&sql, params_from_iter(values), agent_proposal_row)
                .optional()?;
            match raw {
                Some(raw) => decode_agent_proposal(raw),
                None => Ok(None),
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::MailProviderKind;

    fn seed_thread(
        db: &Database,
        thread_id: &str,
        subject: &str,
        sender: &str,
        sent_at: &str,
        body: &str,
        labels: &str,
        unsubscribe_json: Option<&str>,
    ) {
        let conn = db.connection().unwrap();
        conn.execute(
            "INSERT INTO threads(id, provider_thread_id, subject, snippet, participants_json, last_message_at, labels_json, account_id, last_received_at)
             VALUES (?1, ?1, ?2, ?3, ?4, ?5, ?6, 'me@example.com', ?5)",
            params![
                thread_id,
                subject,
                body.chars().take(60).collect::<String>(),
                serde_json::to_string(&vec![sender, "me@example.com"]).unwrap(),
                sent_at,
                labels
            ],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO messages(id, thread_id, sender, recipients_json, sent_at, body_html, body_text, unsubscribe_json, unread)
             VALUES (?1, ?2, ?3, '[\"me@example.com\"]', ?4, '', ?5, ?6, 1)",
            params![
                format!("msg-{thread_id}"),
                thread_id,
                sender,
                sent_at,
                body,
                unsubscribe_json
            ],
        )
        .unwrap();
    }

    #[test]
    fn default_configs_and_bounds_validation() {
        let db = Database::open_memory();
        let snapshot = db.inbox_agents_snapshot(None).unwrap();
        assert!(snapshot.runner_enabled);
        assert_eq!(snapshot.agents.len(), 6);
        assert!(snapshot.agents.iter().all(|a| !a.enabled));

        assert!(db
            .update_inbox_agent_config(
                &UpdateInboxAgentConfig {
                    agent_id: AgentId::StaleReads,
                    enabled: true,
                    age_days: 0,
                    max_threads_per_run: 10,
                    include_starred: false,
                    account_id: None,
                    schedule_hours: None,
                },
                100
            )
            .is_err());

        let updated = db
            .update_inbox_agent_config(
                &UpdateInboxAgentConfig {
                    agent_id: AgentId::StaleReads,
                    enabled: true,
                    age_days: 14,
                    max_threads_per_run: 5,
                    include_starred: true,
                    account_id: None,
                    schedule_hours: Some(24),
                },
                100,
            )
            .unwrap();
        assert!(updated.enabled);
        assert_eq!(updated.age_days, 14);
        assert_eq!(updated.schedule_hours, Some(24));
    }

    #[test]
    fn candidates_and_deterministic_completed_task_detection() {
        let db = Database::open_memory();
        db.adopt_mail_account("me@example.com", MailProviderKind::Gmail)
            .unwrap();
        db.connection()
            .unwrap()
            .execute("DELETE FROM threads WHERE id = 'welcome'", [])
            .unwrap();

        // 15-day-old newsletter (stale_reads), 15-day-old thread with completed task, 10-day-old human question
        seed_thread(
            &db,
            "t-news",
            "Weekly Tech Digest",
            "digest@news.example",
            "2026-11-01T10:00:00Z",
            &"Long article content. ".repeat(80),
            "[\"CATEGORY_UPDATES\"]",
            Some("{\"webUrl\":\"https://news.example/unsub\"}"),
        );
        seed_thread(
            &db,
            "t-task",
            "Send tax receipt",
            "acct@partner.example",
            "2026-11-01T10:00:00Z",
            "Please submit your receipt.",
            "[]",
            None,
        );
        db.connection()
            .unwrap()
            .execute(
                "INSERT INTO tasks(id, account_id, thread_id, title, kind, due_kind, status, completion_source, created_at, updated_at, completed_at)
                 VALUES ('task-1', 'me@example.com', 't-task', 'Submit tax receipt', 'action', 'none', 'completed', 'user', '2026-11-02T10:00:00Z', '2026-11-03T10:00:00Z', '2026-11-03T10:00:00Z')",
                [],
            )
            .unwrap();
        seed_thread(
            &db,
            "t-human",
            "Coffee next week?",
            "Alex <alex@friend.example>",
            "2026-11-10T10:00:00Z",
            "Are you free Tuesday for coffee?",
            "[\"INBOX\"]",
            None,
        );

        let now = chrono::DateTime::parse_from_rfc3339("2026-11-25T10:00:00Z")
            .unwrap()
            .timestamp();

        let mut stale_cfg = db.get_inbox_agent_config(AgentId::StaleReads).unwrap();
        stale_cfg.account_id = Some("me@example.com".into());
        let stale_batch = db.with_inbox_agent_candidates(&stale_cfg, now).unwrap();
        assert_eq!(stale_batch.ai_candidates.len(), 1);
        assert_eq!(stale_batch.ai_candidates[0].thread_id, "t-news");

        let mut resolved_cfg = db
            .get_inbox_agent_config(AgentId::ResolvedAndExpired)
            .unwrap();
        resolved_cfg.account_id = Some("me@example.com".into());
        let resolved_batch = db.with_inbox_agent_candidates(&resolved_cfg, now).unwrap();
        assert_eq!(resolved_batch.deterministic.len(), 1);
        assert_eq!(resolved_batch.deterministic[0].thread_id, "t-task");
        assert_eq!(
            resolved_batch.deterministic[0].kind,
            ProposalKind::ArchiveAsResolved
        );
        assert_eq!(
            resolved_batch.deterministic[0]
                .payload
                .task_completion_source
                .as_deref(),
            Some("user")
        );

        let mut reply_cfg = db.get_inbox_agent_config(AgentId::AgingReplies).unwrap();
        reply_cfg.account_id = Some("me@example.com".into());
        let reply_batch = db.with_inbox_agent_candidates(&reply_cfg, now).unwrap();
        let reply_ids: Vec<_> = reply_batch
            .ai_candidates
            .iter()
            .map(|c| c.thread_id.as_str())
            .collect();
        assert_eq!(reply_ids, vec!["t-human"]);
    }

    #[test]
    fn completed_task_sweeper_requires_strict_user_completion_and_no_active_tasks() {
        let db = Database::open_memory();
        db.adopt_mail_account("me@example.com", MailProviderKind::Gmail)
            .unwrap();
        db.connection()
            .unwrap()
            .execute("DELETE FROM threads WHERE id = 'welcome'", [])
            .unwrap();

        seed_thread(
            &db,
            "t-reply-closed",
            "Waiting thread",
            "sam@example.com",
            "2026-11-01T10:00:00Z",
            "Will get back to you.",
            "[\"INBOX\"]",
            None,
        );
        seed_thread(
            &db,
            "t-sent-closed",
            "Data Quality Resources",
            "carolyn@example.com",
            "2026-11-01T10:00:00Z",
            "Here are some resource links.",
            "[\"INBOX\"]",
            None,
        );
        seed_thread(
            &db,
            "t-has-open",
            "Dual task thread",
            "pat@example.com",
            "2026-11-01T10:00:00Z",
            "Please do two things.",
            "[\"INBOX\"]",
            None,
        );
        seed_thread(
            &db,
            "t-stale-done",
            "Old completion",
            "kim@example.com",
            "2026-11-10T10:00:00Z",
            "Following up on Nov 10.",
            "[\"INBOX\"]",
            None,
        );

        let conn = db.connection().unwrap();
        // 1) completion_source='reply' must not trigger deterministic archive.
        conn.execute(
            "INSERT INTO tasks(id, account_id, thread_id, title, kind, due_kind, status, completion_source, created_at, updated_at, completed_at)
             VALUES ('task-reply', 'me@example.com', 't-reply-closed', 'Waiting on Sam', 'waiting_for', 'none', 'completed', 'reply', '2026-11-01T09:00:00Z', '2026-11-05T10:00:00Z', '2026-11-05T10:00:00Z')",
            [],
        )
        .unwrap();
        // 2) completed_by_email set (even with completion_source='user') must not trigger deterministic archive.
        conn.execute(
            "INSERT INTO tasks(id, account_id, thread_id, title, kind, due_kind, status, completion_source, completed_by_email, created_at, updated_at, completed_at)
             VALUES ('task-email', 'me@example.com', 't-sent-closed', 'Review Carolyn links', 'follow_up', 'none', 'completed', 'user', '{\"accountId\":\"me@example.com\"}', '2026-11-01T09:00:00Z', '2026-11-05T10:00:00Z', '2026-11-05T10:00:00Z')",
            [],
        )
        .unwrap();
        // 3) User-completed task alongside an active open task must not trigger deterministic archive.
        conn.execute(
            "INSERT INTO tasks(id, account_id, thread_id, title, kind, due_kind, status, completion_source, created_at, updated_at, completed_at)
             VALUES ('task-done-1', 'me@example.com', 't-has-open', 'Part 1', 'action', 'none', 'completed', 'user', '2026-11-01T09:00:00Z', '2026-11-05T10:00:00Z', '2026-11-05T10:00:00Z')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO tasks(id, account_id, thread_id, title, kind, due_kind, status, created_at, updated_at)
             VALUES ('task-open-2', 'me@example.com', 't-has-open', 'Part 2', 'action', 'none', 'open', '2026-11-01T09:00:00Z', '2026-11-05T10:00:00Z')",
            [],
        )
        .unwrap();
        // 4) User-completed task whose completed_at <= last_received_at must not trigger deterministic archive.
        conn.execute(
            "INSERT INTO tasks(id, account_id, thread_id, title, kind, due_kind, status, completion_source, created_at, updated_at, completed_at)
             VALUES ('task-old', 'me@example.com', 't-stale-done', 'Older step', 'action', 'none', 'completed', 'user', '2026-11-01T09:00:00Z', '2026-11-12T10:00:00Z', '2026-11-05T10:00:00Z')",
            [],
        )
        .unwrap();
        drop(conn);

        let now = chrono::DateTime::parse_from_rfc3339("2026-11-25T10:00:00Z")
            .unwrap()
            .timestamp();
        let mut resolved_cfg = db
            .get_inbox_agent_config(AgentId::ResolvedAndExpired)
            .unwrap();
        resolved_cfg.account_id = Some("me@example.com".into());
        let resolved_batch = db.with_inbox_agent_candidates(&resolved_cfg, now).unwrap();
        assert!(resolved_batch.deterministic.is_empty());
    }

    #[test]
    fn aging_replies_excludes_mail_where_the_user_was_only_copied() {
        let db = Database::open_memory();
        db.adopt_mail_account("me@example.com", MailProviderKind::Gmail)
            .unwrap();
        for (id, body) in [
            ("t-direct", "Can you review the new layout?"),
            ("t-copied", "Can you review the new schedule?"),
        ] {
            seed_thread(
                &db,
                id,
                "Review request",
                "sender@example.test",
                "2026-11-05T10:00:00Z",
                body,
                r#"["INBOX"]"#,
                None,
            );
        }
        db.connection()
            .unwrap()
            .execute(
                r#"UPDATE messages SET recipients_json = '["reader@example.test"]',
                cc_json = '["me@example.com"]' WHERE thread_id = 't-copied'"#,
                [],
            )
            .unwrap();
        let mut config = db.get_inbox_agent_config(AgentId::AgingReplies).unwrap();
        config.account_id = Some("me@example.com".into());
        let now = chrono::DateTime::parse_from_rfc3339("2026-11-25T10:00:00Z")
            .unwrap()
            .timestamp();
        let batch = db.with_inbox_agent_candidates(&config, now).unwrap();
        assert_eq!(batch.ai_candidates.len(), 1);
        assert_eq!(batch.ai_candidates[0].thread_id, "t-direct");
        assert!(batch.ai_candidates[0]
            .user_addresses
            .contains("me@example.com"));
    }

    #[test]
    fn sweeper_loads_resolving_message_text_and_cached_event_description() {
        let db = Database::open_memory();
        db.adopt_mail_account("me@example.com", MailProviderKind::Gmail)
            .unwrap();
        seed_thread(
            &db,
            "t-request",
            "Layout review",
            "recipient@example.test",
            "2026-11-05T10:00:00Z",
            "Can you send the revised layout?",
            r#"["INBOX"]"#,
            None,
        );
        seed_thread(
            &db,
            "t-confirm",
            "Layout signoff",
            "recipient@example.test",
            "2026-11-12T10:00:00Z",
            "The revised layout arrived and is approved.",
            r#"["SENT"]"#,
            None,
        );
        let conn = db.connection().unwrap();
        conn.execute("UPDATE threads SET archived=1 WHERE id='t-confirm'", [])
            .unwrap();
        conn.execute(
            "INSERT INTO note_event_cache VALUES ('calendar-account', 'calendar', 'event', ?1, ?2, ?3)",
            params![
                "2026-11-10T08:00:00-05:00",
                "2026-11-10T08:30:00-05:00",
                serde_json::json!({
                    "title": "Layout sync",
                    "description": "Outcome: the revised layout was delivered.",
                    "attendees": ["recipient@example.test"]
                }).to_string(),
            ],
        ).unwrap();
        drop(conn);
        let mut config = db
            .get_inbox_agent_config(AgentId::ResolvedAndExpired)
            .unwrap();
        config.account_id = Some("me@example.com".into());
        let now = chrono::DateTime::parse_from_rfc3339("2026-11-25T10:00:00Z")
            .unwrap()
            .timestamp();
        let batch = db.with_inbox_agent_candidates(&config, now).unwrap();
        let candidate = batch
            .ai_candidates
            .iter()
            .find(|thread| thread.thread_id == "t-request")
            .unwrap();
        assert_eq!(candidate.related_threads[0].messages[0].id, "msg-t-confirm");
        assert_eq!(
            candidate.related_threads[0].messages[0].body_text,
            "The revised layout arrived and is approved."
        );
        assert_eq!(
            candidate.related_events[0].description,
            "Outcome: the revised layout was delivered."
        );
    }

    #[test]
    fn dismissed_proposals_do_not_reappear_for_same_revision_and_archive_supersedes() {
        let db = Database::open_memory();
        db.adopt_mail_account("me@example.com", MailProviderKind::Gmail)
            .unwrap();
        seed_thread(
            &db,
            "t1",
            "Newsletter",
            "news@example.com",
            "2026-11-01T10:00:00Z",
            "Body",
            "[\"CATEGORY_UPDATES\"]",
            Some("{}"),
        );

        assert!(db
            .save_inbox_agent_proposal(
                AgentId::StaleReads,
                "me@example.com",
                "t1",
                "2026-11-01T10:00:00Z",
                ProposalKind::ArchiveWithSummary,
                "Summary",
                "Old newsletter",
                &ProposalPayload::default(),
                &[],
                100
            )
            .unwrap());

        let snap = db.inbox_agents_snapshot_at(None, 140).unwrap();
        assert_eq!(snap.proposals.len(), 1);
        let id = snap.proposals[0].id.clone();

        db.resolve_inbox_agent_proposal(&id, ProposalState::Dismissed, 110)
            .unwrap();
        assert!(db
            .inbox_agents_snapshot_at(None, 140)
            .unwrap()
            .proposals
            .is_empty());

        // Re-inserting for same revision is ignored.
        assert!(!db
            .save_inbox_agent_proposal(
                AgentId::StaleReads,
                "me@example.com",
                "t1",
                "2026-11-01T10:00:00Z",
                ProposalKind::ArchiveWithSummary,
                "Summary",
                "Old newsletter",
                &ProposalPayload::default(),
                &[],
                120
            )
            .unwrap());

        // A fresh proposal on another thread supersedes automatically once archived.
        seed_thread(
            &db,
            "t2",
            "Newsletter 2",
            "news@example.com",
            "2026-11-01T10:00:00Z",
            "Body 2",
            "[]",
            Some("{}"),
        );
        db.save_inbox_agent_proposal(
            AgentId::StaleReads,
            "me@example.com",
            "t2",
            "2026-11-01T10:00:00Z",
            ProposalKind::ArchiveWithSummary,
            "Summary 2",
            "Old",
            &ProposalPayload::default(),
            &[],
            130,
        )
        .unwrap();
        db.connection()
            .unwrap()
            .execute("UPDATE threads SET archived = 1 WHERE id = 't2'", [])
            .unwrap();
        assert!(db
            .inbox_agents_snapshot_at(None, 140)
            .unwrap()
            .proposals
            .is_empty());
    }

    // ---- Sender Hygiene Advisor ----

    const HYGIENE_NOW: &str = "2026-11-25T10:00:00Z";

    fn hygiene_now() -> i64 {
        chrono::DateTime::parse_from_rfc3339(HYGIENE_NOW)
            .unwrap()
            .timestamp()
    }

    fn hygiene_db() -> Database {
        let db = Database::open_memory();
        db.adopt_mail_account("me@example.com", MailProviderKind::Gmail)
            .unwrap();
        db.connection()
            .unwrap()
            .execute("DELETE FROM threads WHERE id = 'welcome'", [])
            .unwrap();
        db
    }

    /// `count` unread Inbox conversations from `sender`, all older than the default 14 days.
    fn seed_unread_threads(db: &Database, prefix: &str, sender: &str, count: usize, unsub: bool) {
        for index in 0..count {
            let id = format!("{prefix}-{index}");
            seed_thread(
                db,
                &id,
                &format!("{prefix} issue {index}"),
                sender,
                &format!("2026-11-0{}T10:00:00Z", index + 1),
                "Body",
                "[\"INBOX\"]",
                (unsub && index == 0).then_some("{\"webUrl\":\"https://x.example/u\"}"),
            );
            db.connection()
                .unwrap()
                .execute("UPDATE threads SET unread = 1 WHERE id = ?1", [&id])
                .unwrap();
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn triage_event(
        db: &Database,
        thread_id: &str,
        email: &str,
        kind: &str,
        action: Option<&str>,
        dwell_ms: Option<i64>,
        scrolled: bool,
        batch: bool,
    ) {
        db.connection()
            .unwrap()
            .execute(
                "INSERT INTO triage_events(id, account_id, thread_id, sender_email, sender_domain,
                    event_kind, context, action, opened, dwell_ms, scrolled, batch, created_at)
                 VALUES (?1, 'me@example.com', ?2, ?3, 'x', ?4, 'inbox', ?5, 1, ?6, ?7, ?8, '2026-11-20T10:00:00Z')",
                params![
                    Uuid::new_v4().to_string(),
                    thread_id,
                    email,
                    kind,
                    action,
                    dwell_ms,
                    scrolled,
                    batch
                ],
            )
            .unwrap();
    }

    fn quick_dismissals(db: &Database, thread_id: &str, email: &str, count: usize) {
        for _ in 0..count {
            triage_event(
                db,
                thread_id,
                email,
                "disposition",
                Some("archive"),
                Some(400),
                false,
                false,
            );
        }
    }

    fn hygiene_batch(db: &Database) -> crate::agents::candidates::CandidateBatch {
        let cfg = db.get_inbox_agent_config(AgentId::SenderHygiene).unwrap();
        db.with_inbox_agent_candidates(&cfg, hygiene_now()).unwrap()
    }

    fn hygiene_senders(db: &Database) -> Vec<String> {
        hygiene_batch(db)
            .deterministic
            .into_iter()
            .map(|p| p.payload.sender_email.unwrap())
            .collect()
    }

    #[test]
    fn sender_hygiene_defaults_are_registered() {
        let db = Database::open_memory();
        let cfg = db.get_inbox_agent_config(AgentId::SenderHygiene).unwrap();
        assert_eq!(cfg.name, "Sender Hygiene Advisor");
        assert_eq!(
            (cfg.age_days, cfg.max_threads_per_run, cfg.include_starred),
            (14, 10, false)
        );
        assert!(!cfg.enabled);
    }

    #[test]
    fn sender_hygiene_qualifies_on_quick_dismissals_with_concrete_numbers() {
        let db = hygiene_db();
        seed_thread(
            &db,
            "d1",
            "Acme Deals",
            "Acme Deals <deals@acme.example>",
            "2026-11-24T10:00:00Z",
            "Sale",
            "[\"INBOX\"]",
            Some("{\"webUrl\":\"https://acme.example/u\"}"),
        );
        quick_dismissals(&db, "d1", "deals@acme.example", 6);
        triage_event(
            &db,
            "d1",
            "deals@acme.example",
            "disposition",
            Some("archive"),
            Some(5000),
            false,
            false,
        );

        let batch = hygiene_batch(&db);
        assert!(batch.ai_candidates.is_empty());
        assert_eq!(batch.deterministic.len(), 1);
        let proposal = &batch.deterministic[0];
        assert_eq!(proposal.kind, ProposalKind::SenderHygiene);
        assert_eq!(proposal.thread_id, "d1");
        assert_eq!(proposal.thread_revision, "2026-11-24T10:00:00Z");
        assert_eq!(proposal.headline, "You usually skip Acme Deals");
        assert_eq!(proposal.reason, "Dismissed 6 of 7 emails within a second.");
        let payload = &proposal.payload;
        assert_eq!(payload.sender_email.as_deref(), Some("deals@acme.example"));
        assert_eq!(payload.quick_dismiss_count, Some(6));
        assert_eq!(payload.dismiss_count, Some(7));
        assert_eq!(payload.recommendation.as_deref(), Some("unsubscribe"));
        assert_eq!(payload.message_id.as_deref(), Some("msg-d1"));
        assert_eq!(
            payload.inbox_thread_ids.as_deref(),
            Some(&["d1".to_string()][..])
        );
        assert_eq!(proposal.evidence.len(), 1);
        assert_eq!(proposal.evidence[0].kind, "thread");
    }

    #[test]
    fn sender_hygiene_qualifies_on_aging_unread_and_recommends_mute_without_unsubscribe() {
        let db = hygiene_db();
        seed_unread_threads(&db, "a", "Pat <pat@club.example>", 4, false);
        seed_unread_threads(&db, "b", "news@list.example", 3, true);
        // Two aging unread conversations is below the threshold.
        seed_unread_threads(&db, "c", "few@list.example", 2, false);

        let batch = hygiene_batch(&db);
        let by_sender: HashMap<_, _> = batch
            .deterministic
            .iter()
            .map(|p| (p.payload.sender_email.clone().unwrap(), p))
            .collect();
        assert_eq!(by_sender.len(), 2);
        let pat = by_sender["pat@club.example"];
        assert_eq!(pat.payload.recommendation.as_deref(), Some("mute"));
        assert_eq!(pat.payload.message_id, None);
        assert_eq!(pat.payload.aging_unread_count, Some(4));
        assert_eq!(pat.reason, "4 unread emails older than 14 days.");
        assert_eq!(pat.headline, "You usually skip Pat");
        assert_eq!(pat.payload.inbox_thread_ids.as_ref().unwrap().len(), 4);
        assert_eq!(pat.evidence.len(), 3);
        // Anchor is the sender's newest Inbox conversation.
        assert_eq!(pat.thread_id, "a-3");
        assert_eq!(
            by_sender["news@list.example"]
                .payload
                .recommendation
                .as_deref(),
            Some("unsubscribe")
        );
    }

    #[test]
    fn sender_hygiene_ignores_batch_scrolled_slow_and_read_mail() {
        let db = hygiene_db();
        seed_thread(
            &db,
            "x1",
            "X",
            "x@x.example",
            "2026-11-24T10:00:00Z",
            "B",
            "[\"INBOX\"]",
            None,
        );
        for _ in 0..3 {
            triage_event(
                &db,
                "x1",
                "x@x.example",
                "disposition",
                Some("archive"),
                Some(300),
                false,
                true,
            );
            triage_event(
                &db,
                "x1",
                "x@x.example",
                "disposition",
                Some("archive"),
                Some(300),
                true,
                false,
            );
            triage_event(
                &db,
                "x1",
                "x@x.example",
                "disposition",
                Some("archive"),
                Some(1500),
                false,
                false,
            );
        }
        // Aging but already read: not counted.
        seed_unread_threads(&db, "r", "read@x.example", 3, false);
        db.connection()
            .unwrap()
            .execute("UPDATE threads SET unread = 0", [])
            .unwrap();
        // Quick rate below 60%: 3 quick of 6.
        seed_thread(
            &db,
            "y1",
            "Y",
            "y@x.example",
            "2026-11-24T10:00:00Z",
            "B",
            "[\"INBOX\"]",
            None,
        );
        quick_dismissals(&db, "y1", "y@x.example", 3);
        for _ in 0..3 {
            triage_event(
                &db,
                "y1",
                "y@x.example",
                "disposition",
                Some("trash"),
                Some(9000),
                false,
                false,
            );
        }
        assert!(hygiene_senders(&db).is_empty());
    }

    #[test]
    fn sender_hygiene_applies_exclusions() {
        let db = hygiene_db();
        for (prefix, sender) in [
            ("own", "me@example.com"),
            ("resp", "resp@x.example"),
            ("rest", "rest@x.example"),
            ("wrote", "wrote@x.example"),
            ("mute", "mute@x.example"),
            ("dom", "anyone@muted.example"),
            ("blk", "blk@x.example"),
            ("ok", "ok@x.example"),
        ] {
            seed_unread_threads(&db, prefix, sender, 3, false);
        }
        triage_event(
            &db,
            "resp-0",
            "resp@x.example",
            "response",
            None,
            None,
            false,
            false,
        );
        triage_event(
            &db,
            "rest-0",
            "rest@x.example",
            "restore",
            Some("archive"),
            None,
            false,
            false,
        );
        db.connection()
            .unwrap()
            .execute(
                "INSERT INTO contact_interactions(message_id, thread_id, account_id, email, direction, sent_at)
                 VALUES ('msg-wrote-0', 'wrote-0', 'me@example.com', 'wrote@x.example', 'sent', '2026-10-01T10:00:00Z')",
                [],
            )
            .unwrap();
        for (kind, value, action) in [
            ("address", "mute@x.example", "mute"),
            ("domain", "muted.example", "mute"),
            ("address", "blk@x.example", "block"),
        ] {
            db.connection()
                .unwrap()
                .execute(
                    "INSERT INTO sender_rules(id, account_id, match_kind, match_value, action, created_at)
                     VALUES (?1, 'me@example.com', ?2, ?3, ?4, '2026-10-01T00:00:00Z')",
                    params![Uuid::new_v4().to_string(), kind, value, action],
                )
                .unwrap();
        }
        assert_eq!(hygiene_senders(&db), vec!["ok@x.example".to_string()]);
    }

    #[test]
    fn sender_hygiene_skips_recently_dismissed_and_already_pending_senders() {
        let db = hygiene_db();
        seed_unread_threads(&db, "ok", "ok@x.example", 3, false);
        let run = |now: i64| {
            let cfg = db.get_inbox_agent_config(AgentId::SenderHygiene).unwrap();
            let batch = db.with_inbox_agent_candidates(&cfg, now).unwrap();
            for p in &batch.deterministic {
                db.save_inbox_agent_proposal(
                    AgentId::SenderHygiene,
                    &p.account_id,
                    &p.thread_id,
                    &p.thread_revision,
                    p.kind,
                    &p.headline,
                    &p.reason,
                    &p.payload,
                    &p.evidence,
                    now,
                )
                .unwrap();
            }
            batch.deterministic.len()
        };
        let now = hygiene_now();
        assert_eq!(run(now), 1);
        // Pending already: a second run proposes nothing new.
        assert_eq!(run(now), 0);
        let id = db.inbox_agents_snapshot_at(None, now).unwrap().proposals[0]
            .id
            .clone();
        db.resolve_inbox_agent_proposal(&id, ProposalState::Dismissed, now - 10 * 86_400)
            .unwrap();
        assert_eq!(run(now), 0, "dismissed 10 days ago");
        db.resolve_inbox_agent_proposal(&id, ProposalState::Dismissed, now - 40 * 86_400)
            .unwrap();
        assert_eq!(run(now + 100), 0, "same anchor revision stays dismissed");
        // New mail changes the anchor revision; after the cooldown the sender can return.
        seed_thread(
            &db,
            "more-0",
            "newer",
            "ok@x.example",
            "2026-11-10T10:00:00Z",
            "Body",
            "[\"INBOX\"]",
            None,
        );
        db.connection()
            .unwrap()
            .execute("UPDATE threads SET unread = 1 WHERE id = 'more-0'", [])
            .unwrap();
        assert_eq!(run(now), 1);
    }

    #[test]
    fn sender_hygiene_respects_account_scope_and_max_per_run() {
        let db = hygiene_db();
        db.adopt_mail_account("other@example.com", MailProviderKind::Gmail)
            .unwrap();
        db.connection()
            .unwrap()
            .execute(
                "DELETE FROM threads WHERE id <> ''  AND account_id = 'other@example.com'",
                [],
            )
            .unwrap();
        seed_unread_threads(&db, "p", "p@x.example", 3, false);
        seed_unread_threads(&db, "q", "q@x.example", 3, false);
        seed_unread_threads(&db, "o", "o@x.example", 3, false);
        db.connection()
            .unwrap()
            .execute(
                "UPDATE threads SET account_id = 'other@example.com' WHERE id LIKE 'o-%'",
                [],
            )
            .unwrap();
        quick_dismissals(&db, "q-0", "q@x.example", 2);

        let mut cfg = db.get_inbox_agent_config(AgentId::SenderHygiene).unwrap();
        cfg.account_id = Some("me@example.com".into());
        let batch = db.with_inbox_agent_candidates(&cfg, hygiene_now()).unwrap();
        let senders: Vec<_> = batch
            .deterministic
            .iter()
            .map(|p| p.payload.sender_email.clone().unwrap())
            .collect();
        assert_eq!(senders.len(), 2);
        assert!(!senders.contains(&"o@x.example".to_string()));

        cfg.account_id = None;
        assert_eq!(
            db.with_inbox_agent_candidates(&cfg, hygiene_now())
                .unwrap()
                .deterministic
                .len(),
            3
        );

        // More quick dismissals rank first when the cap bites.
        cfg.max_threads_per_run = 1;
        triage_event(
            &db,
            "q-0",
            "q@x.example",
            "disposition",
            Some("trash"),
            Some(100),
            false,
            false,
        );
        let capped = db.with_inbox_agent_candidates(&cfg, hygiene_now()).unwrap();
        assert_eq!(capped.deterministic.len(), 1);
        assert_eq!(
            capped.deterministic[0].payload.sender_email.as_deref(),
            Some("q@x.example")
        );
    }

    #[test]
    fn a_new_mute_rule_supersedes_a_pending_sender_hygiene_proposal() {
        let db = hygiene_db();
        seed_unread_threads(&db, "ok", "ok@x.example", 3, false);
        seed_unread_threads(&db, "ot", "other@kept.example", 3, false);
        let now = hygiene_now();
        let cfg = db.get_inbox_agent_config(AgentId::SenderHygiene).unwrap();
        for p in db
            .with_inbox_agent_candidates(&cfg, now)
            .unwrap()
            .deterministic
        {
            db.save_inbox_agent_proposal(
                AgentId::SenderHygiene,
                &p.account_id,
                &p.thread_id,
                &p.thread_revision,
                p.kind,
                &p.headline,
                &p.reason,
                &p.payload,
                &p.evidence,
                now,
            )
            .unwrap();
        }
        assert_eq!(
            db.inbox_agents_snapshot_at(None, now)
                .unwrap()
                .proposals
                .len(),
            2
        );
        db.connection()
            .unwrap()
            .execute(
                "INSERT INTO sender_rules(id, account_id, match_kind, match_value, action, created_at)
                 VALUES ('r1', 'me@example.com', 'domain', 'x.example', 'mute', '2026-11-25T00:00:00Z')",
                [],
            )
            .unwrap();
        let remaining = db.inbox_agents_snapshot_at(None, now).unwrap().proposals;
        assert_eq!(remaining.len(), 1);
        assert_eq!(
            remaining[0].payload.sender_email.as_deref(),
            Some("other@kept.example")
        );
    }

    const DIGEST_NOW: &str = "2026-11-25T10:00:00Z";

    fn digest_now() -> i64 {
        chrono::DateTime::parse_from_rfc3339(DIGEST_NOW)
            .unwrap()
            .timestamp()
    }

    /// An unread bulk read (labelled Updates) from a newsletter sender.
    fn seed_digest_thread(db: &Database, id: &str, sent_at: &str) {
        seed_thread(
            db,
            id,
            &format!("Issue {id}"),
            "News <news@letters.example>",
            sent_at,
            "A long weekly roundup of things worth knowing.",
            "[\"INBOX\",\"CATEGORY_UPDATES\"]",
            None,
        );
        db.connection()
            .unwrap()
            .execute("UPDATE threads SET unread = 1 WHERE id = ?1", [id])
            .unwrap();
    }

    fn digest_ids(db: &Database) -> Vec<String> {
        let cfg = db
            .get_inbox_agent_config(AgentId::StaleReadsDigest)
            .unwrap();
        db.with_inbox_agent_candidates(&cfg, digest_now())
            .unwrap()
            .deterministic
            .into_iter()
            .map(|p| p.thread_id)
            .collect()
    }

    #[test]
    fn stale_reads_digest_defaults_are_registered_with_a_weekly_schedule() {
        let db = Database::open_memory();
        let cfg = db
            .get_inbox_agent_config(AgentId::StaleReadsDigest)
            .unwrap();
        assert_eq!(cfg.name, "Stale Reads Digest");
        assert_eq!(
            (cfg.age_days, cfg.max_threads_per_run, cfg.include_starred),
            (7, 30, false)
        );
        assert_eq!(cfg.schedule_hours, Some(168));
        assert!(!cfg.enabled);
        // Other assistants keep their unscheduled defaults.
        let stale = db.get_inbox_agent_config(AgentId::StaleReads).unwrap();
        assert_eq!(stale.schedule_hours, None);
    }

    #[test]
    fn stale_reads_digest_selects_only_unread_bulk_reads_older_than_the_age_setting() {
        let db = hygiene_db();
        // Qualifies: unread, 10 days old, labelled Updates.
        seed_digest_thread(&db, "ok-label", "2026-11-15T10:00:00Z");
        // Qualifies through an unsubscribe option instead of a label.
        seed_thread(
            &db,
            "ok-unsub",
            "Weekly",
            "News <news@letters.example>",
            "2026-11-14T10:00:00Z",
            "Body text",
            "[\"INBOX\"]",
            Some("{\"webUrl\":\"https://x.example/u\"}"),
        );
        db.connection()
            .unwrap()
            .execute("UPDATE threads SET unread = 1 WHERE id = 'ok-unsub'", [])
            .unwrap();
        // Too recent (3 days).
        seed_digest_thread(&db, "recent", "2026-11-22T10:00:00Z");
        // Read already.
        seed_digest_thread(&db, "read", "2026-11-10T10:00:00Z");
        db.connection()
            .unwrap()
            .execute("UPDATE threads SET unread = 0 WHERE id = 'read'", [])
            .unwrap();
        // A person writing to the user: not a bulk read.
        seed_thread(
            &db,
            "human",
            "Coffee?",
            "Alex <alex@friend.example>",
            "2026-11-10T10:00:00Z",
            "Free Tuesday?",
            "[\"INBOX\"]",
            None,
        );
        db.connection()
            .unwrap()
            .execute("UPDATE threads SET unread = 1 WHERE id = 'human'", [])
            .unwrap();
        // Bulk, but the user wrote in the conversation.
        seed_digest_thread(&db, "replied", "2026-11-09T10:00:00Z");
        db.connection()
            .unwrap()
            .execute(
                "INSERT INTO messages(id, thread_id, sender, recipients_json, sent_at, body_html, body_text, unread)
                 VALUES ('mine', 'replied', 'me@example.com', '[]', '2026-11-09T11:00:00Z', '', 'thanks', 0)",
                [],
            )
            .unwrap();
        // Archived.
        seed_digest_thread(&db, "archived", "2026-11-08T10:00:00Z");
        db.connection()
            .unwrap()
            .execute("UPDATE threads SET archived = 1 WHERE id = 'archived'", [])
            .unwrap();

        // Oldest first.
        assert_eq!(digest_ids(&db), vec!["ok-unsub", "ok-label"]);

        let cfg = db
            .get_inbox_agent_config(AgentId::StaleReadsDigest)
            .unwrap();
        let batch = db.with_inbox_agent_candidates(&cfg, digest_now()).unwrap();
        assert_eq!(batch.ai_candidates.len(), 2);
        let item = batch
            .deterministic
            .iter()
            .find(|p| p.thread_id == "ok-label")
            .unwrap();
        assert_eq!(item.kind, ProposalKind::DigestItem);
        assert_eq!(item.headline, "Issue ok-label");
        assert_eq!(item.reason, "Unread for 10 days");
        assert_eq!(
            item.payload.summary.as_deref(),
            Some("A long weekly roundup of things worth knowing.")
        );
        assert_eq!(item.payload.suggest_save_to_note, Some(false));
        assert_eq!(item.payload.note_title.as_deref(), Some("Issue ok-label"));
        assert_eq!(item.evidence.len(), 1);
    }

    #[test]
    fn stale_reads_digest_trims_the_gist_to_the_limit() {
        let db = hygiene_db();
        seed_digest_thread(&db, "long", "2026-11-10T10:00:00Z");
        db.connection()
            .unwrap()
            .execute(
                "UPDATE threads SET snippet = ?1 WHERE id = 'long'",
                [format!(
                    "{}   {}",
                    "w".repeat(DIGEST_GIST_MAX_CHARS),
                    "tail"
                )],
            )
            .unwrap();
        let cfg = db
            .get_inbox_agent_config(AgentId::StaleReadsDigest)
            .unwrap();
        let batch = db.with_inbox_agent_candidates(&cfg, digest_now()).unwrap();
        let gist = batch.deterministic[0].payload.summary.clone().unwrap();
        assert_eq!(gist.chars().count(), DIGEST_GIST_MAX_CHARS);
        assert!(gist.ends_with('\u{2026}'));
    }

    #[test]
    fn stale_reads_digest_respects_starred_account_scope_and_the_cap() {
        let db = hygiene_db();
        seed_digest_thread(&db, "d1", "2026-11-01T10:00:00Z");
        seed_digest_thread(&db, "d2", "2026-11-02T10:00:00Z");
        seed_digest_thread(&db, "d3", "2026-11-03T10:00:00Z");
        db.connection()
            .unwrap()
            .execute("UPDATE threads SET starred = 1 WHERE id = 'd1'", [])
            .unwrap();
        assert_eq!(digest_ids(&db), vec!["d2", "d3"]);

        let mut cfg = db
            .get_inbox_agent_config(AgentId::StaleReadsDigest)
            .unwrap();
        cfg.include_starred = true;
        cfg.max_threads_per_run = 2;
        let capped = db.with_inbox_agent_candidates(&cfg, digest_now()).unwrap();
        // The cap keeps the oldest threads.
        let ids: Vec<_> = capped
            .deterministic
            .iter()
            .map(|p| p.thread_id.as_str())
            .collect();
        assert_eq!(ids, vec!["d1", "d2"]);
        assert_eq!(capped.ai_candidates.len(), 2);

        cfg.account_id = Some("someone-else@example.com".into());
        assert!(db
            .with_inbox_agent_candidates(&cfg, digest_now())
            .unwrap()
            .deterministic
            .is_empty());
    }

    #[test]
    fn stale_reads_digest_and_stale_reads_never_propose_the_same_thread() {
        let db = hygiene_db();
        seed_digest_thread(&db, "shared", "2026-11-10T10:00:00Z");
        seed_digest_thread(&db, "other", "2026-11-11T10:00:00Z");
        let stale_ids = |db: &Database| {
            let cfg = db.get_inbox_agent_config(AgentId::StaleReads).unwrap();
            db.with_inbox_agent_candidates(&cfg, digest_now())
                .unwrap()
                .ai_candidates
                .into_iter()
                .map(|c| c.thread_id)
                .collect::<Vec<_>>()
        };
        assert_eq!(digest_ids(&db).len(), 2);
        assert_eq!(stale_ids(&db).len(), 2);

        // A pending digest item hides the thread from Stale Reads Summarizer.
        assert!(db
            .save_inbox_agent_proposal(
                AgentId::StaleReadsDigest,
                "me@example.com",
                "shared",
                "2026-11-10T10:00:00Z",
                ProposalKind::DigestItem,
                "H",
                "R",
                &ProposalPayload::default(),
                &[],
                1,
            )
            .unwrap());
        assert_eq!(stale_ids(&db), vec!["other"]);
        // ... and is not re-proposed by the digest itself.
        assert_eq!(digest_ids(&db), vec!["other"]);

        // A pending stale-reads proposal hides the thread from the digest.
        assert!(db
            .save_inbox_agent_proposal(
                AgentId::StaleReads,
                "me@example.com",
                "other",
                "2026-11-11T10:00:00Z",
                ProposalKind::ArchiveWithSummary,
                "H",
                "R",
                &ProposalPayload::default(),
                &[],
                1,
            )
            .unwrap());
        assert!(digest_ids(&db).is_empty());
    }

    #[test]
    fn a_dismissed_digest_item_is_not_proposed_again_for_the_same_revision() {
        let db = hygiene_db();
        seed_digest_thread(&db, "once", "2026-11-10T10:00:00Z");
        db.save_inbox_agent_proposal(
            AgentId::StaleReadsDigest,
            "me@example.com",
            "once",
            "2026-11-10T10:00:00Z",
            ProposalKind::DigestItem,
            "H",
            "R",
            &ProposalPayload::default(),
            &[],
            1,
        )
        .unwrap();
        let id = db.inbox_agents_snapshot_at(None, 3).unwrap().proposals[0]
            .id
            .clone();
        db.resolve_inbox_agent_proposal(&id, ProposalState::Dismissed, 2)
            .unwrap();
        assert!(digest_ids(&db).is_empty());
    }

    #[test]
    fn digest_items_supersede_when_the_thread_is_archived() {
        let db = hygiene_db();
        seed_digest_thread(&db, "gone", "2026-11-10T10:00:00Z");
        db.save_inbox_agent_proposal(
            AgentId::StaleReadsDigest,
            "me@example.com",
            "gone",
            "2026-11-10T10:00:00Z",
            ProposalKind::DigestItem,
            "H",
            "R",
            &ProposalPayload::default(),
            &[],
            1,
        )
        .unwrap();
        assert_eq!(
            db.inbox_agents_snapshot_at(None, 3)
                .unwrap()
                .proposals
                .len(),
            1
        );
        db.connection()
            .unwrap()
            .execute("UPDATE threads SET archived = 1 WHERE id = 'gone'", [])
            .unwrap();
        assert!(db
            .inbox_agents_snapshot_at(None, 3)
            .unwrap()
            .proposals
            .is_empty());
    }

    // ---- Suggestion expiry ----

    const DAY: i64 = 86_400;

    fn save_kind(db: &Database, thread: &str, rev: &str, kind: ProposalKind, created: i64) {
        let agent = match kind {
            ProposalKind::DraftReply => AgentId::AgingReplies,
            ProposalKind::DraftFollowUp => AgentId::UnansweredSent,
            ProposalKind::SenderHygiene => AgentId::SenderHygiene,
            ProposalKind::DigestItem => AgentId::StaleReadsDigest,
            ProposalKind::ArchiveAsExpired | ProposalKind::ArchiveAsResolved => {
                AgentId::ResolvedAndExpired
            }
            ProposalKind::ArchiveWithSummary => AgentId::StaleReads,
        };
        assert!(db
            .save_inbox_agent_proposal(
                agent,
                "me@example.com",
                thread,
                rev,
                kind,
                "H",
                "R",
                &ProposalPayload::default(),
                &[],
                created,
            )
            .unwrap());
    }

    fn pending_at(db: &Database, now: i64) -> usize {
        db.inbox_agents_snapshot_at(None, now)
            .unwrap()
            .proposals
            .len()
    }

    fn state_of(db: &Database, thread: &str) -> String {
        db.connection()
            .unwrap()
            .query_row(
                "SELECT state FROM inbox_agent_proposals WHERE thread_id = ?1",
                [thread],
                |r| r.get(0),
            )
            .unwrap()
    }

    #[test]
    fn every_kind_expires_exactly_at_its_limit() {
        let limits = [
            (ProposalKind::DraftReply, 7),
            (ProposalKind::ArchiveWithSummary, 14),
            (ProposalKind::ArchiveAsExpired, 21),
            (ProposalKind::ArchiveAsResolved, 21),
            (ProposalKind::SenderHygiene, 30),
            (ProposalKind::DigestItem, 14),
        ];
        for (kind, days) in limits {
            assert_eq!(kind.expires_after_secs(), days * DAY);
            let db = hygiene_db();
            seed_thread(
                &db,
                "t",
                "S",
                "a@x.example",
                "2026-11-01T10:00:00Z",
                "Body",
                "[\"INBOX\"]",
                None,
            );
            save_kind(&db, "t", "2026-11-01T10:00:00Z", kind, 1_000);
            assert_eq!(pending_at(&db, 1_000 + days * DAY - 1), 1, "{kind:?} below");
            assert_eq!(state_of(&db, "t"), "pending");
            assert_eq!(pending_at(&db, 1_000 + days * DAY), 0, "{kind:?} at");
            assert_eq!(state_of(&db, "t"), "expired");
        }
    }

    #[test]
    fn expiry_records_when_it_happened_and_leaves_resolved_proposals_alone() {
        let db = hygiene_db();
        for id in ["a", "b"] {
            seed_thread(
                &db,
                id,
                "S",
                "a@x.example",
                "2026-11-01T10:00:00Z",
                "Body",
                "[\"INBOX\"]",
                None,
            );
            save_kind(&db, id, "2026-11-01T10:00:00Z", ProposalKind::DraftReply, 0);
        }
        let accepted: String = db
            .connection()
            .unwrap()
            .query_row(
                "SELECT id FROM inbox_agent_proposals WHERE thread_id = 'a'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        db.resolve_inbox_agent_proposal(&accepted, ProposalState::Accepted, 5)
            .unwrap();
        let now = 30 * DAY;
        assert_eq!(pending_at(&db, now), 0);
        assert_eq!(state_of(&db, "a"), "accepted");
        assert_eq!(state_of(&db, "b"), "expired");
        let updated: i64 = db
            .connection()
            .unwrap()
            .query_row(
                "SELECT updated_at FROM inbox_agent_proposals WHERE thread_id = 'b'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(updated, now);
    }

    #[test]
    fn superseded_wins_over_expired() {
        let db = hygiene_db();
        seed_thread(
            &db,
            "t",
            "S",
            "a@x.example",
            "2026-11-01T10:00:00Z",
            "Body",
            "[\"INBOX\"]",
            None,
        );
        save_kind(
            &db,
            "t",
            "2026-11-01T10:00:00Z",
            ProposalKind::DraftReply,
            0,
        );
        db.connection()
            .unwrap()
            .execute("UPDATE threads SET archived = 1 WHERE id = 't'", [])
            .unwrap();
        assert_eq!(pending_at(&db, 100 * DAY), 0);
        assert_eq!(state_of(&db, "t"), "superseded");
    }

    #[test]
    fn resolving_a_proposal_as_expired_is_rejected() {
        let db = hygiene_db();
        seed_thread(
            &db,
            "t",
            "S",
            "a@x.example",
            "2026-11-01T10:00:00Z",
            "Body",
            "[\"INBOX\"]",
            None,
        );
        save_kind(
            &db,
            "t",
            "2026-11-01T10:00:00Z",
            ProposalKind::DraftReply,
            0,
        );
        let id: String = db
            .connection()
            .unwrap()
            .query_row("SELECT id FROM inbox_agent_proposals", [], |r| r.get(0))
            .unwrap();
        for state in [
            ProposalState::Expired,
            ProposalState::Superseded,
            ProposalState::Pending,
        ] {
            assert!(db.resolve_inbox_agent_proposal(&id, state, 1).is_err());
        }
        assert_eq!(state_of(&db, "t"), "pending");
    }

    #[test]
    fn an_expired_proposal_blocks_the_same_revision_until_new_mail_arrives() {
        let db = hygiene_db();
        seed_thread(
            &db,
            "old",
            "Old thread",
            "a@x.example",
            "2026-11-01T10:00:00Z",
            &"Long article content. ".repeat(80),
            "[\"INBOX\"]",
            None,
        );
        let cfg = db.get_inbox_agent_config(AgentId::StaleReads).unwrap();
        let now = chrono::DateTime::parse_from_rfc3339("2026-11-25T10:00:00Z")
            .unwrap()
            .timestamp();
        let candidates = |db: &Database| {
            db.with_inbox_agent_candidates(&cfg, now)
                .unwrap()
                .ai_candidates
                .into_iter()
                .map(|c| c.thread_id)
                .collect::<Vec<_>>()
        };
        assert_eq!(candidates(&db), vec!["old".to_string()]);
        save_kind(
            &db,
            "old",
            "2026-11-01T10:00:00Z",
            ProposalKind::ArchiveWithSummary,
            now - 20 * DAY,
        );
        assert_eq!(pending_at(&db, now), 0);
        assert_eq!(state_of(&db, "old"), "expired");
        assert!(candidates(&db).is_empty(), "same revision stays blocked");
        // The unique index also rejects a direct re-proposal.
        assert!(!db
            .save_inbox_agent_proposal(
                AgentId::StaleReads,
                "me@example.com",
                "old",
                "2026-11-01T10:00:00Z",
                ProposalKind::ArchiveWithSummary,
                "H",
                "R",
                &ProposalPayload::default(),
                &[],
                now,
            )
            .unwrap());
        // New mail is a new revision and may be proposed again.
        db.connection()
            .unwrap()
            .execute(
                "UPDATE threads SET last_message_at = '2026-11-02T10:00:00Z' WHERE id = 'old'",
                [],
            )
            .unwrap();
        assert_eq!(candidates(&db), vec!["old".to_string()]);
    }

    #[test]
    fn an_expired_digest_item_is_not_proposed_again_for_the_same_revision() {
        let db = hygiene_db();
        seed_digest_thread(&db, "once", "2026-11-10T10:00:00Z");
        save_kind(
            &db,
            "once",
            "2026-11-10T10:00:00Z",
            ProposalKind::DigestItem,
            1,
        );
        assert_eq!(pending_at(&db, 1 + 14 * DAY), 0);
        assert!(digest_ids(&db).is_empty());
    }

    #[test]
    fn sender_hygiene_cooldown_counts_expired_from_when_it_expired() {
        let db = hygiene_db();
        seed_unread_threads(&db, "ok", "ok@x.example", 3, false);
        let now = hygiene_now();
        let cfg = db.get_inbox_agent_config(AgentId::SenderHygiene).unwrap();
        let batch = db.with_inbox_agent_candidates(&cfg, now).unwrap();
        assert_eq!(batch.deterministic.len(), 1);
        let p = &batch.deterministic[0];
        db.save_inbox_agent_proposal(
            AgentId::SenderHygiene,
            &p.account_id,
            &p.thread_id,
            &p.thread_revision,
            p.kind,
            &p.headline,
            &p.reason,
            &p.payload,
            &p.evidence,
            now - 31 * DAY,
        )
        .unwrap();
        // It expired 1 day ago: inside the 30-day cooldown.
        db.connection()
            .unwrap()
            .execute(
                "UPDATE inbox_agent_proposals SET state = 'expired', updated_at = ?1",
                [now - DAY],
            )
            .unwrap();
        let again = db.with_inbox_agent_candidates(&cfg, now).unwrap();
        assert!(again.deterministic.is_empty(), "within cooldown");
        // Past the cooldown, a new revision of the anchor thread may return.
        db.connection()
            .unwrap()
            .execute(
                "UPDATE inbox_agent_proposals SET updated_at = ?1",
                [now - 31 * DAY],
            )
            .unwrap();
        seed_thread(
            &db,
            "more-0",
            "newer",
            "ok@x.example",
            "2026-11-10T10:00:00Z",
            "Body",
            "[\"INBOX\"]",
            None,
        );
        db.connection()
            .unwrap()
            .execute("UPDATE threads SET unread = 1 WHERE id = 'more-0'", [])
            .unwrap();
        let later = db.with_inbox_agent_candidates(&cfg, now).unwrap();
        assert_eq!(later.deterministic.len(), 1);
    }

    fn insert_run(
        db: &Database,
        id: &str,
        account: Option<&str>,
        state: &str,
        reason: Option<&str>,
        counts: (i64, i64),
        created_at: i64,
        finished_at: Option<i64>,
    ) {
        db.connection()
            .unwrap()
            .execute(
                "INSERT INTO inbox_agent_runs(id, agent_id, account_id, state, reason, scanned_count, proposed_count, created_at, finished_at)
                 VALUES (?1, 'stale_reads', ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![id, account, state, reason, counts.0, counts.1, created_at, finished_at],
            )
            .unwrap();
    }

    fn last_run(db: &Database) -> Option<InboxAgentLastRun> {
        db.get_inbox_agent_config(AgentId::StaleReads)
            .unwrap()
            .last_run
    }

    fn schedule_stale_reads(db: &Database, account: Option<&str>) {
        db.update_inbox_agent_config(
            &UpdateInboxAgentConfig {
                agent_id: AgentId::StaleReads,
                enabled: true,
                age_days: 7,
                max_threads_per_run: 10,
                include_starred: false,
                account_id: account.map(str::to_string),
                schedule_hours: Some(24),
            },
            0,
        )
        .unwrap();
    }

    fn queued_runs(db: &Database) -> i64 {
        db.connection()
            .unwrap()
            .query_row(
                "SELECT COUNT(*) FROM inbox_agent_runs WHERE state = 'queued'",
                [],
                |r| r.get(0),
            )
            .unwrap()
    }

    #[test]
    fn last_run_is_the_newest_finished_run_with_its_account_and_counts() {
        let db = Database::open_memory();
        assert_eq!(last_run(&db), None);
        insert_run(
            &db,
            "a",
            Some("a@example.com"),
            "completed",
            None,
            (5, 2),
            100,
            Some(110),
        );
        insert_run(&db, "b", None, "completed", None, (9, 3), 200, Some(210));
        // Older than "b" even though created last: the newer finish wins.
        insert_run(
            &db,
            "c",
            Some("a@example.com"),
            "completed",
            None,
            (1, 1),
            300,
            Some(150),
        );
        assert_eq!(
            last_run(&db),
            Some(InboxAgentLastRun {
                account_id: None,
                state: RunState::Completed,
                error: None,
                scanned: 9,
                proposed: 3,
                finished_at: 210,
                usage_recorded: false,
                usage: Vec::new(),
            })
        );
        insert_run(
            &db,
            "d",
            Some("b@example.com"),
            "failed",
            Some("Provider timeout"),
            (0, 0),
            400,
            Some(410),
        );
        let failed = last_run(&db).unwrap();
        assert_eq!(failed.account_id.as_deref(), Some("b@example.com"));
        assert_eq!(failed.state, RunState::Failed);
        assert_eq!(failed.error.as_deref(), Some("Provider timeout"));
        // Two accounts, two finishes: the newer one wins.
        insert_run(
            &db,
            "e",
            Some("a@example.com"),
            "completed",
            None,
            (7, 4),
            500,
            Some(510),
        );
        let newest = last_run(&db).unwrap();
        assert_eq!(newest.account_id.as_deref(), Some("a@example.com"));
        assert_eq!((newest.scanned, newest.proposed), (7, 4));
    }

    fn record_usage(db: &Database, run_id: &str, recorded: bool, models: &[(&str, i64)]) {
        let conn = db.connection().unwrap();
        conn.execute(
            "UPDATE inbox_agent_runs SET usage_recorded = ?2 WHERE id = ?1",
            params![run_id, recorded],
        )
        .unwrap();
        for (model, requests) in models {
            conn.execute(
                "INSERT INTO inbox_agent_run_usage VALUES (?1, 'custom', ?2, ?3, 100, 10, 1, 0.5)",
                params![run_id, model, requests],
            )
            .unwrap();
        }
    }

    fn usage_rows(db: &Database) -> i64 {
        db.connection()
            .unwrap()
            .query_row("SELECT COUNT(*) FROM inbox_agent_run_usage", [], |r| {
                r.get(0)
            })
            .unwrap()
    }

    #[test]
    fn last_run_reports_usage_and_whether_it_was_recorded() {
        let db = Database::open_memory();
        insert_run(&db, "old", None, "completed", None, (1, 0), 100, Some(110));
        let old = last_run(&db).unwrap();
        assert!(!old.usage_recorded);
        assert!(old.usage.is_empty());
        insert_run(&db, "new", None, "completed", None, (1, 0), 200, Some(210));
        record_usage(&db, "new", true, &[("m2", 3), ("m1", 1)]);
        let new = last_run(&db).unwrap();
        assert!(new.usage_recorded);
        assert_eq!(new.usage.len(), 2);
        assert_eq!(new.usage[0].model, "m1");
        assert_eq!(new.usage[1].requests, 3);
        assert_eq!(new.usage[1].reported_cost_usd, 0.5);
    }

    #[test]
    fn recent_runs_are_recorded_completed_runs_newest_first_capped_at_ten() {
        let db = Database::open_memory();
        let recent = |db: &Database| {
            db.get_inbox_agent_config(AgentId::StaleReads)
                .unwrap()
                .recent_runs
        };
        assert!(recent(&db).is_empty());
        insert_run(&db, "legacy", None, "completed", None, (1, 0), 1, Some(2));
        insert_run(&db, "failed", None, "failed", Some("x"), (0, 0), 3, Some(4));
        record_usage(&db, "failed", true, &[("m", 1)]);
        assert!(recent(&db).is_empty());
        for index in 0..12 {
            let id = format!("r{index:02}");
            insert_run(
                &db,
                &id,
                Some("a@example.com"),
                "completed",
                None,
                (1, 0),
                100 + index,
                Some(200 + index),
            );
            let models: &[(&str, i64)] = if index == 11 { &[] } else { &[("m", 1)] };
            record_usage(&db, &id, true, models);
        }
        let runs = recent(&db);
        assert_eq!(runs.len(), 10);
        assert_eq!(runs[0].run_id, "r11");
        assert!(runs[0].usage.is_empty());
        assert_eq!(runs[0].account_id.as_deref(), Some("a@example.com"));
        assert_eq!(runs[1].run_id, "r10");
        assert_eq!(runs[1].usage.len(), 1);
        assert_eq!(runs[9].run_id, "r02");
    }

    #[test]
    fn removing_or_disconnecting_an_account_removes_its_runs_usage() {
        let db = Database::open_memory();
        for (id, account) in [("mine", "a@example.com"), ("other", "b@example.com")] {
            db.adopt_account(account).unwrap();
            insert_run(
                &db,
                id,
                Some(account),
                "completed",
                None,
                (1, 0),
                1,
                Some(2),
            );
            record_usage(&db, id, true, &[("m", 1)]);
        }
        db.disconnect_account_locally("a@example.com").unwrap();
        assert_eq!(usage_rows(&db), 1);
        db.remove_account("b@example.com").unwrap();
        assert_eq!(usage_rows(&db), 0);
    }

    #[test]
    fn last_run_ignores_runs_that_did_not_finish_and_breaks_ties_deterministically() {
        let db = Database::open_memory();
        insert_run(
            &db,
            "done",
            Some("a@example.com"),
            "completed",
            None,
            (5, 2),
            100,
            Some(110),
        );
        insert_run(
            &db,
            "paused",
            None,
            "paused",
            Some("Paused"),
            (0, 0),
            200,
            Some(210),
        );
        insert_run(
            &db,
            "cancelled",
            None,
            "cancelled",
            Some("Cancelled"),
            (0, 0),
            300,
            Some(310),
        );
        insert_run(&db, "queued", None, "queued", None, (0, 0), 400, None);
        assert_eq!(last_run(&db).unwrap().finished_at, 110);
        // Same finish time: the later-created run wins, then the larger id.
        insert_run(
            &db,
            "tie-a",
            Some("x@example.com"),
            "completed",
            None,
            (1, 1),
            120,
            Some(500),
        );
        insert_run(
            &db,
            "tie-b",
            Some("y@example.com"),
            "completed",
            None,
            (2, 2),
            130,
            Some(500),
        );
        assert_eq!(
            last_run(&db).unwrap().account_id.as_deref(),
            Some("y@example.com")
        );
    }

    #[test]
    fn a_manual_run_on_one_account_does_not_delay_an_all_accounts_schedule() {
        let db = Database::open_memory();
        schedule_stale_reads(&db, None);
        let now = 1_000_000;
        insert_run(
            &db,
            "all",
            None,
            "completed",
            None,
            (3, 1),
            now - 26 * 3600,
            Some(now - 25 * 3600),
        );
        insert_run(
            &db,
            "manual",
            Some("a@example.com"),
            "completed",
            None,
            (3, 1),
            now - 3600,
            Some(now - 3600),
        );
        db.enqueue_due_scheduled_inbox_agents(now).unwrap();
        assert_eq!(queued_runs(&db), 1);
    }

    #[test]
    fn a_recent_run_in_the_scheduled_scope_keeps_the_assistant_not_due() {
        let db = Database::open_memory();
        schedule_stale_reads(&db, None);
        let now = 1_000_000;
        insert_run(
            &db,
            "all",
            None,
            "failed",
            Some("boom"),
            (0, 0),
            now - 3600,
            Some(now - 3600),
        );
        db.enqueue_due_scheduled_inbox_agents(now).unwrap();
        assert_eq!(queued_runs(&db), 0);
        // Exactly at the interval it is due.
        db.enqueue_due_scheduled_inbox_agents(now - 3600 + 24 * 3600)
            .unwrap();
        assert_eq!(queued_runs(&db), 1);
    }

    #[test]
    fn an_account_schedule_matches_its_account_case_insensitively() {
        let db = hygiene_db();
        schedule_stale_reads(&db, Some("me@example.com"));
        let now = 1_000_000;
        // A recent all-accounts run does not count for an account schedule.
        insert_run(
            &db,
            "all",
            None,
            "completed",
            None,
            (1, 1),
            now - 600,
            Some(now - 600),
        );
        // A recent run on the same account in another case does.
        insert_run(
            &db,
            "same",
            Some("me@example.com"),
            "completed",
            None,
            (1, 1),
            now - 3600,
            Some(now - 3600),
        );
        db.enqueue_due_scheduled_inbox_agents(now).unwrap();
        assert_eq!(queued_runs(&db), 0);
    }

    #[test]
    fn an_assistant_that_never_ran_in_its_scope_is_due() {
        let db = hygiene_db();
        schedule_stale_reads(&db, Some("me@example.com"));
        let now = 1_000_000;
        insert_run(
            &db,
            "other",
            Some("other@example.com"),
            "completed",
            None,
            (1, 1),
            now - 60,
            Some(now - 60),
        );
        insert_run(
            &db,
            "all",
            None,
            "completed",
            None,
            (1, 1),
            now - 60,
            Some(now - 60),
        );
        db.enqueue_due_scheduled_inbox_agents(now).unwrap();
        assert_eq!(queued_runs(&db), 1);
    }

    fn openai_ai_config(model: &str) -> AiRunConfig {
        AiRunConfig {
            provider: AiProvider::OpenAi,
            model: model.into(),
            fast_model: None,
            model_price: None,
            fast_model_price: None,
            endpoint: None,
            custom_endpoint_id: None,
            reasoning: Default::default(),
        }
    }

    fn insert_run_with_ai(
        db: &Database,
        id: &str,
        state: &str,
        ai: Option<&AiRunConfig>,
        created_at: i64,
        finished_at: Option<i64>,
    ) {
        let ai_json = ai.map(encode).transpose().unwrap();
        db.connection()
            .unwrap()
            .execute(
                "INSERT INTO inbox_agent_runs(id, agent_id, state, ai_config_json, scanned_count, proposed_count, created_at, finished_at)
                 VALUES (?1, 'stale_reads', ?2, ?3, 0, 0, ?4, ?5)",
                params![id, state, ai_json, created_at, finished_at],
            )
            .unwrap();
    }

    fn run_ai_json(db: &Database, id: &str) -> Option<String> {
        db.connection()
            .unwrap()
            .query_row(
                "SELECT ai_config_json FROM inbox_agent_runs WHERE id = ?1",
                [id],
                |r| r.get(0),
            )
            .unwrap()
    }

    fn saved_ai_config(db: &Database) -> Option<AiRunConfig> {
        let conn = db.connection().unwrap();
        saved_ai_config_conn(&conn).unwrap()
    }

    fn set_client_ai_provider(db: &Database, value: &str) {
        db.connection()
            .unwrap()
            .execute(
                "INSERT INTO client_storage(key, value, updated_at) VALUES (?1, ?2, '2026-11-25T10:00:00Z')
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
                params![AI_PROVIDER_STORAGE_KEY, value],
            )
            .unwrap();
    }

    #[test]
    fn save_none_clears_saved_config_and_queued_runs_but_not_completed_runs() {
        let db = Database::open_memory();
        let old = openai_ai_config("gpt-4o-mini");
        db.save_inbox_agent_ai_config(Some(&old)).unwrap();
        insert_run_with_ai(&db, "queued-1", "queued", Some(&old), 100, None);
        insert_run_with_ai(&db, "done-1", "completed", Some(&old), 90, Some(95));

        db.save_inbox_agent_ai_config(None).unwrap();

        assert!(saved_ai_config(&db).is_none());
        assert_eq!(run_ai_json(&db, "queued-1"), None);
        assert_eq!(
            run_ai_json(&db, "done-1"),
            Some(encode(&old).unwrap()),
            "completed runs keep their stored config"
        );
    }

    #[test]
    fn save_some_updates_queued_runs_to_the_new_config() {
        let db = Database::open_memory();
        let old = openai_ai_config("gpt-4o-mini");
        let new = openai_ai_config("gpt-4o");
        insert_run_with_ai(&db, "queued-1", "queued", Some(&old), 100, None);
        insert_run_with_ai(&db, "done-1", "completed", Some(&old), 90, Some(95));

        db.save_inbox_agent_ai_config(Some(&new)).unwrap();

        assert_eq!(
            saved_ai_config(&db).map(|cfg| cfg.model),
            Some("gpt-4o".to_string())
        );
        assert_eq!(run_ai_json(&db, "queued-1"), Some(encode(&new).unwrap()));
        assert_eq!(
            run_ai_json(&db, "done-1"),
            Some(encode(&old).unwrap()),
            "completed runs keep their stored config"
        );
    }

    #[test]
    fn manual_run_with_none_never_falls_back_to_the_saved_config() {
        let db = Database::open_memory();
        let old = openai_ai_config("gpt-4o-mini");
        db.save_inbox_agent_ai_config(Some(&old)).unwrap();

        assert!(db
            .enqueue_inbox_agent_run(AgentId::StaleReads, None, None, 1000)
            .unwrap());
        assert!(
            saved_ai_config(&db).is_none(),
            "a manual run with AI off clears the stale saved config"
        );

        let (run, ai_cfg) = db
            .claim_inbox_agent_run("test-owner", 1000)
            .unwrap()
            .expect("the manual run is claimable");
        assert_eq!(run.agent_id, AgentId::StaleReads);
        assert!(ai_cfg.is_none());
    }

    #[test]
    fn run_all_with_none_never_falls_back_to_the_saved_config() {
        let db = Database::open_memory();
        schedule_stale_reads(&db, None);
        let old = openai_ai_config("gpt-4o-mini");
        db.save_inbox_agent_ai_config(Some(&old)).unwrap();

        assert_eq!(
            db.enqueue_enabled_inbox_agent_runs(None, None, 1000)
                .unwrap(),
            1
        );
        assert!(
            saved_ai_config(&db).is_none(),
            "run-all with AI off clears the stale saved config"
        );
        let stored = {
            let conn = db.connection().unwrap();
            conn.query_row(
                "SELECT ai_config_json FROM inbox_agent_runs
                 WHERE state = 'queued' AND agent_id = 'stale_reads'",
                [],
                |r| r.get::<_, Option<String>>(0),
            )
            .unwrap()
        };
        assert_eq!(stored, None);

        let (_, ai_cfg) = db
            .claim_inbox_agent_run("test-owner", 1000)
            .unwrap()
            .expect("the run-all run is claimable");
        assert!(ai_cfg.is_none());
    }

    #[test]
    fn scheduled_run_uses_saved_config_when_client_provider_is_not_none() {
        for provider_row in [None, Some("openai")] {
            let db = Database::open_memory();
            schedule_stale_reads(&db, None);
            let cfg = openai_ai_config("gpt-4o-mini");
            db.save_inbox_agent_ai_config(Some(&cfg)).unwrap();
            if let Some(value) = provider_row {
                set_client_ai_provider(&db, value);
            }

            db.enqueue_due_scheduled_inbox_agents(1_000_000).unwrap();
            assert_eq!(queued_runs(&db), 1, "provider_row = {provider_row:?}");

            let (_, ai_cfg) = db
                .claim_inbox_agent_run("test-owner", 1_000_000)
                .unwrap()
                .expect("the scheduled run is claimable");
            let claimed = ai_cfg.expect("saved AI config is passed through");
            assert_eq!(claimed.provider, AiProvider::OpenAi);
            assert_eq!(claimed.model, "gpt-4o-mini");
        }
    }

    #[test]
    fn scheduled_enqueue_and_claim_veto_ai_config_when_client_provider_is_none() {
        // The reported bug: client_storage says "none" but the saved
        // AI_CONFIG_KEY row was never deleted.
        let db = Database::open_memory();
        schedule_stale_reads(&db, None);
        let cfg = openai_ai_config("gpt-4o-mini");
        db.save_inbox_agent_ai_config(Some(&cfg)).unwrap();
        set_client_ai_provider(&db, "none");
        assert!(
            saved_ai_config(&db).is_some(),
            "the stale saved config is still present"
        );

        db.enqueue_due_scheduled_inbox_agents(1_000_000).unwrap();
        assert_eq!(
            queued_runs(&db),
            1,
            "the due run is still enqueued, without AI"
        );
        let (_, ai_cfg) = db
            .claim_inbox_agent_run("test-owner", 1_000_000)
            .unwrap()
            .expect("the scheduled run is claimable");
        assert!(
            ai_cfg.is_none(),
            "the old provider must never reach the executor"
        );

        // A run queued with a provider before AI was turned off is also
        // claimed without AI once client_storage says "none".
        let db = Database::open_memory();
        assert!(db
            .enqueue_inbox_agent_run(AgentId::StaleReads, Some(&cfg), None, 100)
            .unwrap());
        set_client_ai_provider(&db, "none");

        let (_, ai_cfg) = db
            .claim_inbox_agent_run("test-owner", 100)
            .unwrap()
            .expect("the queued run is claimable");
        assert!(ai_cfg.is_none());
    }

    #[test]
    fn claim_vetoes_a_none_provider_config() {
        let db = Database::open_memory();
        let mut cfg = openai_ai_config("gpt-4o-mini");
        cfg.provider = AiProvider::None;
        insert_run_with_ai(&db, "queued-1", "queued", Some(&cfg), 100, None);

        let (_, ai_cfg) = db
            .claim_inbox_agent_run("test-owner", 100)
            .unwrap()
            .expect("the queued run is claimable");
        assert!(ai_cfg.is_none());
    }

    fn seed_sent_thread(
        db: &Database,
        thread_id: &str,
        sent_at: &str,
        recipients: &[&str],
        cc: &[&str],
        archived: bool,
    ) {
        let conn = db.connection().unwrap();
        let participants_json = serde_json::to_string(
            &std::iter::once("me@example.com")
                .chain(recipients.iter().copied())
                .collect::<Vec<_>>(),
        )
        .unwrap();
        conn.execute(
            "INSERT INTO threads(id, provider_thread_id, subject, snippet, participants_json, last_message_at, last_received_at, labels_json, account_id, archived, trashed, starred)
             VALUES(?1, ?1, ?2, 'Sent question', ?3, ?4, '', '[\"SENT\"]', 'me@example.com', ?5, 0, 0)",
            params![thread_id, format!("Subject {thread_id}"), participants_json, sent_at, archived as i64],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO messages(id, thread_id, sender, recipients_json, cc_json, sent_at, body_html, body_text, unread)
             VALUES(?1, ?2, 'me@example.com', ?3, ?4, ?5, '', 'Can you confirm Tuesday or Wednesday?', 0)",
            params![
                format!("msg-{thread_id}"),
                thread_id,
                serde_json::to_string(recipients).unwrap(),
                serde_json::to_string(cc).unwrap(),
                sent_at
            ],
        )
        .unwrap();
    }

    fn seed_hold(
        db: &Database,
        id: &str,
        provider_thread_id: &str,
        start_at: &str,
        end_at: &str,
        expires_at: &str,
        released_at: Option<&str>,
        release_reason: Option<&str>,
        conflict_json: Option<&str>,
    ) {
        db.connection()
            .unwrap()
            .execute(
                "INSERT INTO offered_time_holds(id, account_id, thread_id, recipients_json, start_at, end_at, offered_at, expires_at, released_at, release_reason, conflict_json)
                 VALUES(?1, 'me@example.com', ?2, '[{\"email\":\"stan@example.com\",\"name\":\"Stan\"}]', ?3, ?4, '2026-11-20T10:00:00Z', ?5, ?6, ?7, ?8)",
                params![id, provider_thread_id, start_at, end_at, expires_at, released_at, release_reason, conflict_json],
            )
            .unwrap();
    }

    #[test]
    fn unanswered_sent_defaults_are_daily_and_include_starred() {
        let db = hygiene_db();
        let cfg = db.get_inbox_agent_config(AgentId::UnansweredSent).unwrap();
        assert!(!cfg.enabled);
        assert_eq!(cfg.age_days, 3);
        assert_eq!(cfg.max_threads_per_run, 10);
        assert!(cfg.include_starred);
        assert_eq!(cfg.schedule_hours, Some(24));
    }

    #[test]
    fn unanswered_sent_selects_archived_outbound_and_applies_filters_and_hold_priority() {
        let db = hygiene_db();
        let now = digest_now(); // 2026-11-25T10:00:00Z
                                // Eligible archived thread with Cc (multi-recipient)
        seed_sent_thread(
            &db,
            "eligible-archived",
            "2026-11-21T10:00:00Z",
            &["Stan <stan@example.com>"],
            &["Ana <ana@example.com>"],
            true,
        );
        // Eligible older thread WITH active offered-time hold (should sort first!)
        seed_sent_thread(
            &db,
            "held-thread",
            "2026-11-20T10:00:00Z",
            &["Stan <stan@example.com>"],
            &[],
            true,
        );
        seed_hold(
            &db,
            "h1",
            "held-thread",
            "2026-11-24T10:00:00Z",
            "2026-11-24T10:30:00Z",
            "2026-11-27T10:00:00Z",
            None,
            None,
            Some("{\"title\":\"Lunch\",\"start\":\"2026-11-24T10:00:00Z\",\"end\":\"2026-11-24T10:30:00Z\"}"),
        );
        // Too recent (1 day old)
        seed_sent_thread(
            &db,
            "too-new",
            "2026-11-24T10:00:00Z",
            &["a@example.com"],
            &[],
            true,
        );
        // Too old (>30 day lookback)
        seed_sent_thread(
            &db,
            "too-old",
            "2026-10-15T10:00:00Z",
            &["a@example.com"],
            &[],
            true,
        );
        // Automated recipient only
        seed_sent_thread(
            &db,
            "auto",
            "2026-11-20T10:00:00Z",
            &["noreply@example.com"],
            &[],
            true,
        );
        // Self-only
        seed_sent_thread(
            &db,
            "self",
            "2026-11-20T10:00:00Z",
            &["me@example.com"],
            &[],
            true,
        );
        // Broadcast (>8 recipients)
        let many: Vec<String> = (0..9).map(|i| format!("u{i}@example.com")).collect();
        let many_refs: Vec<&str> = many.iter().map(String::as_str).collect();
        seed_sent_thread(
            &db,
            "broadcast",
            "2026-11-20T10:00:00Z",
            &many_refs,
            &[],
            true,
        );
        // Booked hold released after send
        seed_sent_thread(
            &db,
            "booked-thread",
            "2026-11-20T10:00:00Z",
            &["b@example.com"],
            &[],
            true,
        );
        seed_hold(
            &db,
            "h2",
            "booked-thread",
            "2026-11-26T10:00:00Z",
            "2026-11-26T10:30:00Z",
            "2026-11-27T10:00:00Z",
            Some("2026-11-21T12:00:00Z"),
            Some("booked"),
            None,
        );
        // Open waiting_for task excludes thread
        seed_sent_thread(
            &db,
            "tracked",
            "2026-11-20T10:00:00Z",
            &["c@example.com"],
            &[],
            true,
        );
        db.connection()
            .unwrap()
            .execute(
                "INSERT INTO tasks(id, account_id, thread_id, title, kind, due_kind, status, created_at, updated_at)
                 VALUES('task-w', 'me@example.com', 'tracked', 'Wait', 'waiting_for', 'none', 'open', '2026-11-20T11:00:00Z', '2026-11-20T11:00:00Z')",
                [],
            )
            .unwrap();
        // >3 consecutive own messages excludes thread
        seed_sent_thread(
            &db,
            "nag-cap",
            "2026-11-20T10:00:00Z",
            &["d@example.com"],
            &[],
            true,
        );
        for i in 1..=3 {
            db.connection()
                .unwrap()
                .execute(
                    "INSERT INTO messages(id, thread_id, sender, recipients_json, cc_json, sent_at, body_html, body_text, unread)
                     VALUES(?1, 'nag-cap', 'me@example.com', '[\"d@example.com\"]', '[]', ?2, '', 'Bump', 0)",
                    params![format!("nag-{i}"), format!("2026-11-1{i}T10:00:00Z")],
                )
                .unwrap();
        }
        // Attach a related inbound thread & a description-less booking event for eligible-archived
        db.connection()
            .unwrap()
            .execute(
                "INSERT INTO threads(id, provider_thread_id, subject, snippet, participants_json, last_message_at, last_received_at, labels_json, account_id, archived, trashed, starred)
                 VALUES('reply-other', 'reply-other', 'Different subject', 'Sure!', '[\"Stan <stan@example.com>\"]', '2026-11-22T10:00:00Z', '2026-11-22T10:00:00Z', '[\"INBOX\"]', 'me@example.com', 0, 0, 0)",
                [],
            )
            .unwrap();
        db.connection()
            .unwrap()
            .execute(
                "INSERT INTO messages(id, thread_id, sender, recipients_json, cc_json, sent_at, body_html, body_text, unread)
                 VALUES('m-rel-in', 'reply-other', 'stan@example.com', '[\"me@example.com\"]', '[]', '2026-11-22T10:00:00Z', '', 'Wednesday works!', 1)",
                [],
            )
            .unwrap();
        db.connection()
            .unwrap()
            .execute(
                "INSERT INTO note_event_cache VALUES('me@example.com', 'primary', 'ev-booked', '2026-11-26T15:00:00Z', '2026-11-26T15:30:00Z', '{\"summary\":\"Catch-up\",\"attendees\":[{\"email\":\"stan@example.com\"}]}')",
                [],
            )
            .unwrap();

        let cfg = db.get_inbox_agent_config(AgentId::UnansweredSent).unwrap();
        let batch = db.with_inbox_agent_candidates(&cfg, now).unwrap();
        let ids: Vec<&str> = batch
            .ai_candidates
            .iter()
            .map(|c| c.thread_id.as_str())
            .collect();
        assert_eq!(ids, vec!["held-thread", "eligible-archived"]);

        let held = &batch.ai_candidates[0];
        assert_eq!(held.offered_holds.len(), 1);
        assert!(held.offered_holds[0].passed);
        assert_eq!(
            held.offered_holds[0].conflict_title.as_deref(),
            Some("Lunch")
        );
        assert_eq!(held.related_threads.len(), 1);
        assert_eq!(held.related_events.len(), 1);

        let multi = &batch.ai_candidates[1];
        assert_eq!(
            multi.external_recipients,
            vec![
                "Stan <stan@example.com>".to_string(),
                "Ana <ana@example.com>".to_string()
            ]
        );
    }

    #[test]
    fn unanswered_sent_supersede_keeps_archived_but_clears_on_task_or_booked_hold_or_reply() {
        let db = hygiene_db();
        let now = digest_now();
        for id in ["keep-archived", "got-task", "got-booked", "got-reply"] {
            seed_sent_thread(
                &db,
                id,
                "2026-11-20T10:00:00Z",
                &["Stan <stan@example.com>"],
                &["Ana <ana@example.com>"],
                true,
            );
            db.save_inbox_agent_proposal(
                AgentId::UnansweredSent,
                "me@example.com",
                id,
                "2026-11-20T10:00:00Z",
                ProposalKind::DraftFollowUp,
                "Follow up",
                "No reply yet",
                &ProposalPayload {
                    recipients: Some(vec![
                        "Stan <stan@example.com>".into(),
                        "Ana <ana@example.com>".into(),
                    ]),
                    ..Default::default()
                },
                &[],
                now,
            )
            .unwrap();
        }
        // Add waiting task to got-task
        db.connection()
            .unwrap()
            .execute(
                "INSERT INTO tasks(id, account_id, thread_id, title, kind, due_kind, status, created_at, updated_at)
                 VALUES('t-wait', 'me@example.com', 'got-task', 'Wait', 'waiting_for', 'none', 'open', '2026-11-25T10:00:00Z', '2026-11-25T10:00:00Z')",
                [],
            )
            .unwrap();
        // Add booked hold release to got-booked
        seed_hold(
            &db,
            "h-booked",
            "got-booked",
            "2026-11-26T10:00:00Z",
            "2026-11-26T10:30:00Z",
            "2026-11-27T10:00:00Z",
            Some("2026-11-25T10:00:00Z"),
            Some("booked"),
            None,
        );
        // Advance revision on got-reply (new reply or new own message)
        db.connection()
            .unwrap()
            .execute(
                "UPDATE threads SET last_message_at = '2026-11-25T11:00:00Z' WHERE id = 'got-reply'",
                [],
            )
            .unwrap();

        let remaining = db
            .inbox_agents_snapshot_at(None, now + 60)
            .unwrap()
            .proposals;
        assert_eq!(remaining.len(), 1);
        assert_eq!(remaining[0].thread_id, "keep-archived");
        assert_eq!(remaining[0].thread_sender, "Stan <stan@example.com>");
        assert_eq!(remaining[0].thread_last_received_at, "2026-11-20T10:00:00Z");

        // Expires after 7 days.
        let expired = db
            .inbox_agents_snapshot_at(None, now + 7 * 86_400)
            .unwrap()
            .proposals;
        assert!(expired.is_empty());
    }

    fn seed_agent_proposal(db: &Database, thread_id: &str, account_id: &str, now: i64) {
        seed_thread(
            db,
            thread_id,
            "Subject",
            "sender@example.com",
            "2026-11-01T10:00:00Z",
            "Body",
            "[]",
            Some("{}"),
        );
        assert!(db
            .save_inbox_agent_proposal(
                AgentId::StaleReads,
                account_id,
                thread_id,
                "2026-11-01T10:00:00Z",
                ProposalKind::ArchiveWithSummary,
                "Headline",
                "Reason",
                &ProposalPayload::default(),
                &[],
                now,
            )
            .unwrap());
    }

    #[test]
    fn inbox_agent_proposals_for_accounts_scopes_states_and_pages() {
        let db = Database::open_memory();
        db.adopt_account("me@example.com").unwrap();
        db.adopt_account("Me@Example.com").unwrap();
        db.adopt_account("other@example.com").unwrap();
        seed_agent_proposal(&db, "t-mine-1", "Me@Example.com", 100);
        seed_agent_proposal(&db, "t-mine-2", "me@example.com", 200);
        seed_agent_proposal(&db, "t-mine-3", "me@example.com", 300);
        seed_agent_proposal(&db, "t-other", "other@example.com", 400);
        let visible = vec!["me@example.com".to_string()];

        // An empty visible set matches nothing; a bad state is refused.
        assert!(db
            .list_inbox_agent_proposals_for_accounts(&[], "all", 10, 0)
            .unwrap()
            .is_empty());
        assert!(matches!(
            db.list_inbox_agent_proposals_for_accounts(&visible, "bogus", 10, 0),
            Err(DatabaseError::Validation(_))
        ));

        // Case-insensitive scoping, newest first, exact pages.
        let page1 = db
            .list_inbox_agent_proposals_for_accounts(&visible, "pending", 2, 0)
            .unwrap();
        assert_eq!(
            page1
                .iter()
                .map(|p| p.thread_id.as_str())
                .collect::<Vec<_>>(),
            vec!["t-mine-3", "t-mine-2"]
        );
        let page2 = db
            .list_inbox_agent_proposals_for_accounts(&visible, "pending", 2, 2)
            .unwrap();
        assert_eq!(page2.len(), 1);
        assert_eq!(page2[0].thread_id, "t-mine-1");

        // Resolved is anything but pending.
        let resolved_id = page1[0].id.clone();
        db.resolve_inbox_agent_proposal(&resolved_id, ProposalState::Accepted, 500)
            .unwrap();
        let resolved = db
            .list_inbox_agent_proposals_for_accounts(&visible, "resolved", 10, 0)
            .unwrap();
        assert_eq!(resolved.len(), 1);
        assert_eq!(resolved[0].id, resolved_id);
        assert_eq!(
            db.list_inbox_agent_proposals_for_accounts(&visible, "all", 10, 0)
                .unwrap()
                .len(),
            3
        );
        assert_eq!(
            db.list_inbox_agent_proposals_for_accounts(&visible, "pending", 10, 0)
                .unwrap()
                .len(),
            2
        );

        // Another account sees only its own proposal.
        let other = db
            .list_inbox_agent_proposals_for_accounts(
                &["other@example.com".to_string()],
                "all",
                10,
                0,
            )
            .unwrap();
        assert_eq!(other.len(), 1);
        assert_eq!(other[0].thread_id, "t-other");
    }

    #[test]
    fn get_inbox_agent_proposal_for_accounts_hides_other_accounts() {
        let db = Database::open_memory();
        db.adopt_account("me@example.com").unwrap();
        seed_agent_proposal(&db, "t-get", "me@example.com", 100);
        let all = db
            .list_inbox_agent_proposals_for_accounts(&["me@example.com".to_string()], "all", 10, 0)
            .unwrap();
        assert_eq!(all.len(), 1);
        let id = all[0].id.clone();

        assert!(db
            .get_inbox_agent_proposal_for_accounts(&id, &["ME@example.com".to_string()])
            .unwrap()
            .is_some());
        assert!(db
            .get_inbox_agent_proposal_for_accounts(&id, &["other@example.com".to_string()])
            .unwrap()
            .is_none());
        assert!(db
            .get_inbox_agent_proposal_for_accounts(&id, &[])
            .unwrap()
            .is_none());
        assert!(db
            .get_inbox_agent_proposal_for_accounts("missing", &["me@example.com".to_string()])
            .unwrap()
            .is_none());
    }

    #[test]
    fn list_proposals_conn_is_read_only_and_leaves_stale_rows_untouched() {
        let db = hygiene_db();
        seed_thread(
            &db,
            "stale",
            "S",
            "a@x.example",
            "2026-11-01T10:00:00Z",
            "Body",
            "[\"INBOX\"]",
            None,
        );
        save_kind(
            &db,
            "stale",
            "2026-11-01T10:00:00Z",
            ProposalKind::DraftReply,
            0,
        );
        db.connection()
            .unwrap()
            .execute("UPDATE threads SET archived = 1 WHERE id = 'stale'", [])
            .unwrap();

        let listed = db
            .with_read_snapshot(|conn| list_proposals_conn(conn, None))
            .unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(state_of(&db, "stale"), "pending");
    }

    #[test]
    fn inbox_agents_snapshot_at_reads_without_writer_lock_when_proposals_are_fresh() {
        use crate::db::test_support::TempDbPath;
        use std::{sync::mpsc, thread, time::Duration};

        let path = TempDbPath::new();
        let db = Database::open(&path.path).unwrap();
        db.adopt_account("me@example.com").unwrap();
        seed_thread(
            &db,
            "fresh",
            "S",
            "a@x.example",
            "2026-11-01T10:00:00Z",
            "Body",
            "[\"INBOX\"]",
            None,
        );
        save_kind(
            &db,
            "fresh",
            "2026-11-01T10:00:00Z",
            ProposalKind::DraftReply,
            1_000,
        );
        let db = &db;

        thread::scope(|scope| {
            let mut writer = db.connection().unwrap();
            let transaction = writer.transaction().unwrap();
            transaction
                .execute("UPDATE threads SET archived = 1 WHERE id = 'fresh'", [])
                .unwrap();

            let (send, receive) = mpsc::channel();
            let reader = scope.spawn(move || {
                let snapshot = db.inbox_agents_snapshot_at(None, 1_060).unwrap();
                send.send(snapshot).unwrap();
            });
            let snapshot = receive
                .recv_timeout(Duration::from_secs(2))
                .expect("fresh snapshot must read via ReaderPool while writer is held");
            reader.join().unwrap();
            assert_eq!(snapshot.proposals.len(), 1);
            assert_eq!(snapshot.proposals[0].thread_id, "fresh");
            drop(transaction);
        });
    }
}
