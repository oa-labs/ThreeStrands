//! Shared async MCP proposal resolution (`docs/async-proposal-queue-design.md`).
//! Approving a staged proposal replays its recorded payload through
//! the same execution helpers as the interactive approval sheet —
//! `execute_send` for drafts, `execute_calendar_invitation` for
//! events — so the headless and desktop paths cannot drift. An
//! in-process guard plus the atomic `WHERE state = 'pending'`
//! transition keep a pending proposal from executing twice.
//!
//! The Tauri commands and MCP tools that call this land with the
//! `.2`/`.3` beads, so parts of this module are dead code until then.
#![allow(dead_code)]

use std::collections::HashSet;
use std::sync::{Arc, Mutex};

use crate::correspondence::Correspondence;
use crate::db::mcp_proposals::{McpProposal, McpProposalKind, McpProposalState};
use crate::db::Database;
use crate::mcp::approval::ApprovalDecision;
use crate::mcp::tools::calendar::{execute_calendar_invitation, CalendarDeps, CalendarExecOutcome};
use crate::mcp::tools::emit_calendar_changed;
use crate::runtime_events::{emit_event_opt, AppEventSink};
use crate::{AppError, AppResult};

/// Frontend event announced whenever the proposal queue changes.
pub const MCP_PROPOSALS_CHANGED_EVENT: &str = "mcp-proposals-changed";

pub(crate) fn emit_proposals_changed(events: &Option<Arc<dyn AppEventSink>>) {
    emit_event_opt(
        events,
        MCP_PROPOSALS_CHANGED_EVENT,
        &serde_json::json!({ "kind": "mcp_proposals" }),
    );
}

/// Proposals currently being resolved in this process. Claiming an id
/// is what stops two resolutions of the same row from both executing
/// their payloads; the database transition is the backstop.
#[derive(Default)]
pub(crate) struct ProposalExecutionGuard {
    active: Mutex<HashSet<String>>,
}

impl ProposalExecutionGuard {
    pub(crate) fn try_claim(&self, id: &str) -> Result<ProposalExecutionClaim<'_>, String> {
        let mut active = self
            .active
            .lock()
            .map_err(|_| "proposal execution guard is unavailable".to_string())?;
        if !active.insert(id.to_string()) {
            return Err(format!("proposal {id} is already being resolved"));
        }
        Ok(ProposalExecutionClaim {
            guard: self,
            id: id.to_string(),
        })
    }
}

/// One claimed proposal id. Dropping it — on return, error, or panic —
/// releases the id for the next resolution attempt.
pub(crate) struct ProposalExecutionClaim<'a> {
    guard: &'a ProposalExecutionGuard,
    id: String,
}

impl Drop for ProposalExecutionClaim<'_> {
    fn drop(&mut self) {
        if let Ok(mut active) = self.guard.active.lock() {
            active.remove(&self.id);
        }
    }
}

fn transition_or_err(
    database: &Database,
    events: &Option<Arc<dyn AppEventSink>>,
    id: &str,
    next_state: McpProposalState,
    result_json: Option<&serde_json::Value>,
    error: Option<&str>,
) -> AppResult<McpProposal> {
    match database.transition_mcp_proposal(id, next_state, result_json, error)? {
        Some(updated) => Ok(updated),
        None => match database.get_mcp_proposal(id)? {
            Some(row) if row.state == McpProposalState::Expired => {
                emit_proposals_changed(events);
                Err("this proposal has expired".into())
            }
            _ => Err("this proposal has already been resolved".into()),
        },
    }
}

/// Atomically claims a pending, non-expired row as `approved` BEFORE any
/// external side effect runs, so a concurrent `cancel_mcp_proposal` cannot
/// win mid-flight and a post-write DB error can never leave the row pending
/// for double execution.
fn claim_approved_or_err(
    database: &Database,
    events: &Option<Arc<dyn AppEventSink>>,
    id: &str,
) -> AppResult<McpProposal> {
    transition_or_err(database, events, id, McpProposalState::Approved, None, None)
}

fn finalize_claimed_or_err(
    database: &Database,
    id: &str,
    final_state: McpProposalState,
    result_json: Option<&serde_json::Value>,
    error: Option<&str>,
) -> AppResult<McpProposal> {
    match database.finalize_approved_mcp_proposal(id, final_state, result_json, error)? {
        Some(updated) => Ok(updated),
        None => Err("this proposal could not be finalized".into()),
    }
}

/// Carries out one human decision on a staged proposal. Declines and
/// edits only move the row; approvals execute the payload once and
/// record the outcome, voiding when the underlying draft or event
/// changed underneath the proposal.
pub(crate) async fn resolve_mcp_proposal(
    database: Arc<Database>,
    correspondence: &Correspondence,
    calendar_deps: &CalendarDeps,
    guard: &ProposalExecutionGuard,
    events: &Option<Arc<dyn AppEventSink>>,
    id: &str,
    decision: ApprovalDecision,
) -> AppResult<McpProposal> {
    let _claim = guard.try_claim(id)?;
    let proposal = database
        .get_mcp_proposal(id)?
        .ok_or_else(|| AppError::from("proposal not found"))?;
    match proposal.state {
        McpProposalState::Expired => {
            emit_proposals_changed(events);
            return Err("this proposal has expired".into());
        }
        McpProposalState::Pending => {}
        _ => return Err("this proposal has already been resolved".into()),
    }

    match decision {
        ApprovalDecision::Declined => {
            let updated = transition_or_err(
                &database,
                events,
                id,
                McpProposalState::Declined,
                None,
                None,
            )?;
            emit_proposals_changed(events);
            Ok(updated)
        }
        ApprovalDecision::EditInComposer => {
            if proposal.kind != McpProposalKind::SendDraft {
                return Err("only send proposals can be edited in the composer".into());
            }
            let updated = transition_or_err(
                &database,
                events,
                id,
                McpProposalState::EditedByUser,
                None,
                None,
            )?;
            emit_proposals_changed(events);
            Ok(updated)
        }
        ApprovalDecision::Approved => match proposal.kind {
            McpProposalKind::SendDraft => {
                resolve_send_proposal(&database, correspondence, events, id, &proposal).await
            }
            McpProposalKind::CalendarCreate | McpProposalKind::CalendarUpdate => {
                resolve_calendar_proposal(&database, calendar_deps, events, id, &proposal).await
            }
        },
    }
}

/// Approval of a staged send replays the recorded intent through
/// the shared `execute_send`, which re-checks the draft revision and
/// recipients: a draft that changed or vanished voids the proposal
/// instead of sending a stale revision.
async fn resolve_send_proposal(
    database: &Database,
    correspondence: &Correspondence,
    events: &Option<Arc<dyn AppEventSink>>,
    id: &str,
    proposal: &McpProposal,
) -> AppResult<McpProposal> {
    use crate::mcp::tools::send::{execute_send, send_intent_from_metadata, SendError};

    let Some(intent) = send_intent_from_metadata(&proposal.payload_json) else {
        let message = "This approval is incomplete; nothing was queued.".to_string();
        transition_or_err(
            database,
            events,
            id,
            McpProposalState::Voided,
            None,
            Some(&message),
        )?;
        emit_proposals_changed(events);
        return Err(message.into());
    };
    // Claim out of `pending` BEFORE running any external side effect.
    claim_approved_or_err(database, events, id)?;
    match execute_send(correspondence, &intent).await {
        Ok(outbox) => {
            let result = serde_json::json!({
                "outboxId": outbox.id,
                "status": crate::mcp::tools::send::send_status_for_outbox(&outbox.state),
            });
            let updated = finalize_claimed_or_err(
                database,
                id,
                McpProposalState::Approved,
                Some(&result),
                None,
            )?;
            emit_proposals_changed(events);
            Ok(updated)
        }
        Err(SendError::Voided(message)) => {
            finalize_claimed_or_err(database, id, McpProposalState::Voided, None, Some(&message))?;
            emit_proposals_changed(events);
            Err(message.into())
        }
        Err(SendError::Failed(message)) => {
            finalize_claimed_or_err(database, id, McpProposalState::Failed, None, Some(&message))?;
            emit_proposals_changed(events);
            Err(message.into())
        }
    }
}

/// Approval of a staged invitation replays the recorded metadata
/// through the shared `execute_calendar_invitation`, which re-checks
/// the event snapshot before updating.
async fn resolve_calendar_proposal(
    database: &Database,
    calendar_deps: &CalendarDeps,
    events: &Option<Arc<dyn AppEventSink>>,
    id: &str,
    proposal: &McpProposal,
) -> AppResult<McpProposal> {
    // Claim out of `pending` BEFORE running any external side effect.
    claim_approved_or_err(database, events, id)?;
    match execute_calendar_invitation(calendar_deps, &proposal.payload_json).await {
        CalendarExecOutcome::Executed { status, event } => {
            let event_value = serde_json::to_value(&event).map_err(|error| {
                AppError::from(format!("could not record the calendar result: {error}"))
            })?;
            let result = serde_json::json!({ "status": status, "event": event_value });
            let updated = finalize_claimed_or_err(
                database,
                id,
                McpProposalState::Approved,
                Some(&result),
                None,
            )?;
            emit_calendar_changed(events);
            emit_proposals_changed(events);
            Ok(updated)
        }
        CalendarExecOutcome::Voided(message) => {
            finalize_claimed_or_err(database, id, McpProposalState::Voided, None, Some(&message))?;
            emit_proposals_changed(events);
            Err(message.into())
        }
        CalendarExecOutcome::Failed(message) => {
            finalize_claimed_or_err(database, id, McpProposalState::Failed, None, Some(&message))?;
            emit_proposals_changed(events);
            Err(message.into())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::mcp_proposals::NewMcpProposal;
    use crate::runtime_events::BroadcastEventSink;

    fn test_correspondence(database: Arc<Database>) -> Correspondence {
        Correspondence {
            sending_identity: Arc::new(|_| Ok("test@example.com".to_string())),
            database,
            accounts: Arc::new(tokio::sync::Mutex::new(std::collections::HashMap::new())),
            root: std::env::temp_dir(),
            gate: Arc::new(tokio::sync::RwLock::new(())),
            edits: Arc::new(tokio::sync::Mutex::new(())),
            scheduling: Arc::new(tokio::sync::Mutex::new(())),
            draft_pushes: Arc::new(tokio::sync::Mutex::new(())),
            draft_events: Arc::new(|_| {}),
            draft_pull_requested: Arc::new(std::sync::atomic::AtomicBool::new(false)),
        }
    }

    struct Harness {
        database: Arc<Database>,
        correspondence: Correspondence,
        calendar_deps: CalendarDeps,
        guard: ProposalExecutionGuard,
        events: Option<Arc<dyn AppEventSink>>,
        receiver: tokio::sync::broadcast::Receiver<crate::runtime_events::RuntimeEvent>,
    }

    fn harness() -> Harness {
        let database = Arc::new(Database::open_memory());
        let sink = Arc::new(BroadcastEventSink::new());
        let receiver = sink.subscribe();
        Harness {
            correspondence: test_correspondence(database.clone()),
            calendar_deps: CalendarDeps {
                auth_config: crate::auth::AuthConfig::default(),
                database: database.clone(),
                recording: None,
                events: None,
            },
            guard: ProposalExecutionGuard::default(),
            events: Some(sink),
            database,
            receiver,
        }
    }

    fn stage(harness: &Harness, kind: McpProposalKind, payload: serde_json::Value) -> McpProposal {
        harness
            .database
            .create_mcp_proposal(&NewMcpProposal {
                kind,
                account_id: "you@example.com".into(),
                client_name: "Test Client".into(),
                client_version: "1.0".into(),
                token_id: None,
                token_label: None,
                title: "Staged".into(),
                summary: "A staged proposal".into(),
                reason: None,
                payload_json: payload,
            })
            .unwrap()
    }

    async fn resolve(
        harness: &Harness,
        id: &str,
        decision: ApprovalDecision,
    ) -> AppResult<McpProposal> {
        resolve_mcp_proposal(
            harness.database.clone(),
            &harness.correspondence,
            &harness.calendar_deps,
            &harness.guard,
            &harness.events,
            id,
            decision,
        )
        .await
    }

    fn assert_proposals_changed(harness: &mut Harness) {
        match harness.receiver.try_recv() {
            Ok(event) => assert_eq!(event.event, MCP_PROPOSALS_CHANGED_EVENT),
            Err(error) => panic!("expected a proposals-changed event: {error}"),
        }
    }

    fn send_payload() -> serde_json::Value {
        serde_json::json!({ "draftId": "d1", "revision": 1 })
    }

    #[test]
    fn guard_refuses_double_claim_and_releases_on_drop() {
        let guard = ProposalExecutionGuard::default();
        let claim = guard.try_claim("p1").unwrap();
        assert!(guard.try_claim("p1").is_err());
        assert!(guard.try_claim("p2").is_ok());
        drop(claim);
        assert!(guard.try_claim("p1").is_ok());
    }

    #[tokio::test]
    async fn decline_transitions_and_emits() {
        let mut harness = harness();
        let proposal = stage(&harness, McpProposalKind::SendDraft, send_payload());
        let updated = resolve(&harness, &proposal.id, ApprovalDecision::Declined)
            .await
            .unwrap();
        assert_eq!(updated.state, McpProposalState::Declined);
        assert!(updated.resolved_at.is_some());
        assert_proposals_changed(&mut harness);

        let again = resolve(&harness, &proposal.id, ApprovalDecision::Declined)
            .await
            .unwrap_err();
        assert!(
            again.to_string().contains("already been resolved"),
            "{again}"
        );
    }

    #[tokio::test]
    async fn edit_in_composer_only_applies_to_sends() {
        let mut harness = harness();
        let send = stage(&harness, McpProposalKind::SendDraft, send_payload());
        let updated = resolve(&harness, &send.id, ApprovalDecision::EditInComposer)
            .await
            .unwrap();
        assert_eq!(updated.state, McpProposalState::EditedByUser);
        assert_proposals_changed(&mut harness);

        let calendar = stage(
            &harness,
            McpProposalKind::CalendarCreate,
            serde_json::json!({ "tool": "create_event" }),
        );
        let error = resolve(&harness, &calendar.id, ApprovalDecision::EditInComposer)
            .await
            .unwrap_err();
        assert!(error.to_string().contains("composer"), "{error}");
        assert_eq!(
            harness
                .database
                .get_mcp_proposal(&calendar.id)
                .unwrap()
                .unwrap()
                .state,
            McpProposalState::Pending
        );
    }

    #[tokio::test]
    async fn expired_proposal_refuses_and_emits() {
        let mut harness = harness();
        let proposal = stage(&harness, McpProposalKind::SendDraft, send_payload());
        harness
            .database
            .test_connection()
            .unwrap()
            .execute(
                "UPDATE mcp_proposals SET expires_at = '2000-01-01T00:00:00+00:00' WHERE id = ?1",
                [&proposal.id],
            )
            .unwrap();
        let error = resolve(&harness, &proposal.id, ApprovalDecision::Approved)
            .await
            .unwrap_err();
        assert!(error.to_string().contains("expired"), "{error}");
        assert_proposals_changed(&mut harness);
    }

    #[tokio::test]
    async fn approved_send_with_stale_draft_voids_and_emits() {
        let mut harness = harness();
        let draft = harness
            .database
            .create_draft("new", None, "you@example.com", &[])
            .unwrap();
        let payload = serde_json::json!({
            "draftId": draft.id,
            "revision": draft.revision + 1,
        });
        let proposal = stage(&harness, McpProposalKind::SendDraft, payload);
        let error = resolve(&harness, &proposal.id, ApprovalDecision::Approved)
            .await
            .unwrap_err();
        assert!(error.to_string().contains("changed"), "{error}");

        let reloaded = harness
            .database
            .get_mcp_proposal(&proposal.id)
            .unwrap()
            .unwrap();
        assert_eq!(reloaded.state, McpProposalState::Voided);
        assert!(reloaded.error.is_some());
        assert_proposals_changed(&mut harness);
    }

    #[tokio::test]
    async fn missing_proposal_is_not_found() {
        let harness = harness();
        let error = resolve(&harness, "missing", ApprovalDecision::Declined)
            .await
            .unwrap_err();
        assert!(error.to_string().contains("not found"), "{error}");
    }

    #[tokio::test]
    async fn already_claimed_proposal_is_refused_without_changing_state() {
        let harness = harness();
        let proposal = stage(&harness, McpProposalKind::SendDraft, send_payload());
        let _held = harness.guard.try_claim(&proposal.id).unwrap();
        let error = resolve(&harness, &proposal.id, ApprovalDecision::Declined)
            .await
            .unwrap_err();
        assert!(
            error.to_string().contains("already being resolved"),
            "{error}"
        );
        assert_eq!(
            harness
                .database
                .get_mcp_proposal(&proposal.id)
                .unwrap()
                .unwrap()
                .state,
            McpProposalState::Pending
        );
    }

    #[tokio::test]
    async fn malformed_send_and_calendar_payloads_void_and_emit() {
        let mut harness = harness();
        let bad_send = stage(
            &harness,
            McpProposalKind::SendDraft,
            serde_json::json!({ "wrong": true }),
        );
        let err = resolve(&harness, &bad_send.id, ApprovalDecision::Approved)
            .await
            .unwrap_err();
        assert!(err.to_string().contains("incomplete"), "{err}");
        assert_eq!(
            harness
                .database
                .get_mcp_proposal(&bad_send.id)
                .unwrap()
                .unwrap()
                .state,
            McpProposalState::Voided
        );
        assert_proposals_changed(&mut harness);

        let bad_cal = stage(
            &harness,
            McpProposalKind::CalendarCreate,
            serde_json::json!({ "incomplete": true }),
        );
        let err = resolve(&harness, &bad_cal.id, ApprovalDecision::Approved)
            .await
            .unwrap_err();
        assert!(err.to_string().contains("incomplete"), "{err}");
        assert_eq!(
            harness
                .database
                .get_mcp_proposal(&bad_cal.id)
                .unwrap()
                .unwrap()
                .state,
            McpProposalState::Voided
        );
        assert_proposals_changed(&mut harness);
    }

    #[tokio::test]
    async fn calendar_create_without_credentials_fails_and_emits() {
        let mut harness = harness();
        let payload = serde_json::json!({
            "tool": "create_event",
            "accountId": "you@example.com",
            "calendarId": "primary",
            "title": "Coffee",
            "start": "2026-12-28T10:00:00Z",
            "end": "2026-12-28T10:30:00Z",
            "allDay": false,
            "location": "",
            "descriptionText": "",
            "descriptionTruncated": false,
            "attendees": ["friend@example.com"]
        });
        let proposal = stage(&harness, McpProposalKind::CalendarCreate, payload);
        let _err = resolve(&harness, &proposal.id, ApprovalDecision::Approved)
            .await
            .unwrap_err();
        assert_eq!(
            harness
                .database
                .get_mcp_proposal(&proposal.id)
                .unwrap()
                .unwrap()
                .state,
            McpProposalState::Failed
        );
        assert_proposals_changed(&mut harness);
    }
}
