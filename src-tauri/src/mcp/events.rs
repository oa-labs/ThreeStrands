//! Canonical event taxonomy and privacy filter for the headless
//! event stream (`docs/cli-and-events-design.md`).
//!
//! Backend `RuntimeEvent`s arrive under Tauri event names; this
//! module maps the allowlisted ones onto eleven canonical topics,
//! applying each topic's visibility, feature-gate, and account-filter
//! rule before anything reaches a subscriber. Events outside the
//! allowlist — notably approval requests, draft-server status, and
//! raw recording state — never map, whatever the filter asks for.
//! Hidden accounts stay indistinguishable from missing items: a
//! scoped event for an invisible account is dropped silently.

use serde_json::Value;

use crate::mcp::host::ToolContext;
use crate::runtime_events::RuntimeEvent;

/// The eleven canonical topics, in taxonomy order.
pub const CANONICAL_TOPICS: [&str; 11] = [
    "mail.changed",
    "snooze.woke",
    "sync.activity",
    "labels.changed",
    "recording.changed",
    "drafts.changed",
    "tasks.changed",
    "notes.changed",
    "calendar.changed",
    "proposals.changed",
    "sync.replicated",
];

/// Source events that must never reach a subscriber, even though
/// they travel the same broadcast channel.
pub const NEVER_EMITTED: [&str; 7] = [
    "mcp-approval-requested",
    "draft-server-status",
    "recording-state",
    "compose-before-exit",
    "recording-quit-requested",
    "system-contacts-changed",
    "org-clients-changed",
];

/// Whether `topic` is one of the eleven canonical topics.
pub fn is_canonical_topic(topic: &str) -> bool {
    CANONICAL_TOPICS.contains(&topic)
}

/// A subscriber's filter: the topics it wants (canonical order,
/// de-duplicated) and an optional single-account scope.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EventFilter {
    pub topics: Vec<String>,
    pub account: Option<String>,
}

impl EventFilter {
    /// Every topic, no account scope.
    pub fn all() -> Self {
        Self {
            topics: CANONICAL_TOPICS
                .iter()
                .map(|topic| topic.to_string())
                .collect(),
            account: None,
        }
    }

    fn wants(&self, topic: &str) -> bool {
        self.topics.iter().any(|wanted| wanted == topic)
    }

    fn account_matches(&self, account_id: &str) -> bool {
        match &self.account {
            None => true,
            Some(wanted) => wanted.eq_ignore_ascii_case(account_id),
        }
    }
}

/// Why a filter line was refused. Carries no subscriber data beyond
/// the offending topic name they themselves sent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FilterError {
    /// Not a JSON object (or `topics`/`account` of the wrong type).
    BadRequest(String),
    /// A topic outside the canonical eleven.
    UnknownTopic(String),
}

impl FilterError {
    pub fn message(&self) -> String {
        match self {
            FilterError::BadRequest(message) => message.clone(),
            FilterError::UnknownTopic(topic) => format!("unknown event topic: {topic}"),
        }
    }
}

/// Parses one filter value (`{"topics":[...],"account":"..."}`).
/// Missing or empty `topics` means all eleven; an unknown topic is
/// refused by name. Outside data never panics: every bad shape is
/// an `Err`.
pub fn parse_filter(value: &Value) -> Result<EventFilter, FilterError> {
    let object = value
        .as_object()
        .ok_or_else(|| FilterError::BadRequest("event filter must be a JSON object".to_string()))?;
    let topics = match object.get("topics") {
        None | Some(Value::Null) => EventFilter::all().topics,
        Some(Value::Array(items)) => {
            if items.is_empty() {
                EventFilter::all().topics
            } else {
                let mut wanted: Vec<String> = Vec::new();
                for item in items {
                    let Some(topic) = item.as_str() else {
                        return Err(FilterError::BadRequest(
                            "event topics must be strings".to_string(),
                        ));
                    };
                    if !is_canonical_topic(topic) {
                        return Err(FilterError::UnknownTopic(topic.to_string()));
                    }
                    if !wanted.iter().any(|existing| existing == topic) {
                        wanted.push(topic.to_string());
                    }
                }
                wanted
            }
        }
        Some(_) => {
            return Err(FilterError::BadRequest(
                "event topics must be an array".to_string(),
            ));
        }
    };
    let account = match object.get("account") {
        None | Some(Value::Null) => None,
        Some(Value::String(account)) => Some(account.clone()),
        Some(_) => {
            return Err(FilterError::BadRequest(
                "event account must be a string".to_string(),
            ));
        }
    };
    Ok(EventFilter { topics, account })
}

/// One mapped, privacy-checked event ready for the wire.
#[derive(Debug, Clone, PartialEq)]
pub struct MappedEvent {
    pub topic: &'static str,
    pub account_id: Option<String>,
    pub data: Value,
}

fn payload_account_id(payload: &Value) -> Option<String> {
    payload.get("accountId")?.as_str().map(str::to_string)
}

fn payload_bool(payload: &Value, key: &str) -> bool {
    payload.get(key).and_then(Value::as_bool).unwrap_or(false)
}

/// Maps one source event onto its canonical topic if — and only if —
/// the subscriber may see it: topic selected, account visible (and
/// matching the account filter), and the topic's feature gate open.
/// `recording.changed` additionally resolves the recording through
/// the `db/` helper and checks its event account; a missing
/// recording or account drops the event.
pub async fn map_event(
    context: &ToolContext,
    filter: &EventFilter,
    event: &RuntimeEvent,
) -> Option<MappedEvent> {
    let payload = &event.payload;
    match event.event {
        "unread-counts-changed" => {
            let account_id = payload_account_id(payload)?;
            if !filter.wants("mail.changed") {
                return None;
            }
            if !context.is_account_visible(&account_id).await {
                return None;
            }
            if !filter.account_matches(&account_id) {
                return None;
            }
            Some(MappedEvent {
                topic: "mail.changed",
                account_id: Some(account_id.clone()),
                data: serde_json::json!({
                    "accountId": account_id,
                    "inbox": payload_bool(payload, "inbox"),
                    "sent": payload_bool(payload, "sent"),
                    "trash": payload_bool(payload, "trash"),
                    "allMail": payload_bool(payload, "allMail"),
                    "snoozed": payload_bool(payload, "snoozed"),
                }),
            })
        }
        "snooze-woke" => {
            let account_id = payload_account_id(payload)?;
            if !filter.wants("snooze.woke") {
                return None;
            }
            if !context.is_account_visible(&account_id).await {
                return None;
            }
            if !filter.account_matches(&account_id) {
                return None;
            }
            let count = payload.get("count").and_then(Value::as_u64).unwrap_or(0);
            Some(MappedEvent {
                topic: "snooze.woke",
                account_id: Some(account_id.clone()),
                data: serde_json::json!({
                    "accountId": account_id,
                    "count": count,
                }),
            })
        }
        "mail-sync-activity" => {
            let account_id = payload_account_id(payload)?;
            if !filter.wants("sync.activity") {
                return None;
            }
            if !context.is_account_visible(&account_id).await {
                return None;
            }
            if !filter.account_matches(&account_id) {
                return None;
            }
            Some(MappedEvent {
                topic: "sync.activity",
                account_id: Some(account_id.clone()),
                data: serde_json::json!({
                    "accountId": account_id,
                    "active": payload_bool(payload, "active"),
                }),
            })
        }
        "labels-changed" => {
            // The payload is the account id itself (a JSON string);
            // an `{accountId}` object is accepted defensively.
            let account_id = payload
                .as_str()
                .map(str::to_string)
                .or_else(|| payload_account_id(payload))?;
            if !filter.wants("labels.changed") {
                return None;
            }
            if !context.is_account_visible(&account_id).await {
                return None;
            }
            if !filter.account_matches(&account_id) {
                return None;
            }
            Some(MappedEvent {
                topic: "labels.changed",
                account_id: Some(account_id.clone()),
                data: serde_json::json!({ "accountId": account_id }),
            })
        }
        "recordings-changed" => {
            if !filter.wants("recording.changed") {
                return None;
            }
            if !context.settings_snapshot().calendar_enabled {
                return None;
            }
            let recording_id = payload
                .get("recordingId")
                .and_then(Value::as_str)
                .map(str::to_string)
                .or_else(|| payload.as_str().map(str::to_string))?;
            let database = context.database.clone();
            let lookup_id = recording_id.clone();
            let recording =
                match crate::run_database_task(move || database.recording(&lookup_id)).await {
                    Ok(Some(recording)) => recording,
                    _ => return None,
                };
            let account_id = recording
                .event_ref
                .and_then(|reference| reference.account)?;
            if !context.is_task_owner_visible(&account_id).await {
                return None;
            }
            if !filter.account_matches(&account_id) {
                return None;
            }
            Some(MappedEvent {
                topic: "recording.changed",
                account_id: Some(account_id),
                data: serde_json::json!({ "recordingId": recording_id }),
            })
        }
        _ => map_unscoped(context, filter, event).await,
    }
}

/// The metadata-only topics: a ping with empty data, suppressed
/// whenever the subscriber scoped to one account (the ping carries
/// no account to scope by), and behind its feature gate where it
/// has one. Never-emitted and unknown sources fall through to
/// `None`.
async fn map_unscoped(
    context: &ToolContext,
    filter: &EventFilter,
    event: &RuntimeEvent,
) -> Option<MappedEvent> {
    if NEVER_EMITTED.contains(&event.event) {
        return None;
    }
    if filter.account.is_some() {
        return None;
    }
    let settings = context.settings_snapshot();
    let (topic, gated) = match event.event {
        "drafts-changed" => ("drafts.changed", true),
        "workspace-data-changed" => match event.payload.get("kind").and_then(Value::as_str) {
            Some("tasks") => ("tasks.changed", settings.tasks_enabled),
            Some("notes") => ("notes.changed", settings.notes_enabled),
            _ => return None,
        },
        "calendar-schedule-changed" => ("calendar.changed", settings.calendar_enabled),
        "mcp-proposals-changed" => ("proposals.changed", true),
        "replicated-sync-status" => ("sync.replicated", true),
        _ => return None,
    };
    if !gated || !filter.wants(topic) {
        return None;
    }
    Some(MappedEvent {
        topic,
        account_id: None,
        data: serde_json::json!({}),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::mcp::{McpAccessLevel, McpSettings};
    use crate::db::recordings::{NewRecording, TrackState};
    use crate::note_entities::NoteReference;
    use crate::recording::capture::Track;
    use std::collections::BTreeSet;
    use std::sync::{Arc, RwLock};

    const VISIBLE: &str = "you@example.com";
    const OTHER: &str = "other@example.com";
    const HIDDEN: &str = "hidden@example.com";

    fn context(settings: McpSettings) -> (Arc<crate::db::Database>, ToolContext) {
        let database = Arc::new(crate::db::Database::open_memory());
        for account in [VISIBLE, OTHER, HIDDEN] {
            database.adopt_account(account).unwrap();
        }
        let correspondence = crate::correspondence::Correspondence {
            sending_identity: Arc::new(crate::scheduled_send::keychain_identity),
            accounts: Arc::new(tokio::sync::Mutex::new(std::collections::HashMap::new())),
            database: database.clone(),
            root: std::env::temp_dir(),
            gate: Arc::new(tokio::sync::RwLock::new(())),
            edits: Arc::new(tokio::sync::Mutex::new(())),
            scheduling: Arc::new(tokio::sync::Mutex::new(())),
            draft_pushes: Arc::new(tokio::sync::Mutex::new(())),
            draft_events: Arc::new(|_| {}),
            draft_pull_requested: Arc::default(),
        };
        let context = ToolContext {
            database: database.clone(),
            correspondence,
            auth_config: crate::auth::AuthConfig::default(),
            recording: None,
            events: None,
            replicated_sync: None,
            settings: Arc::new(RwLock::new(settings)),
            client_name: Arc::new(RwLock::new("test".to_string())),
            client_version: Arc::new(RwLock::new("test".to_string())),
            session_id: "events-test".to_string(),
            approvals: Arc::new(crate::mcp::approval::ApprovalRegistry::new()),
            tool_call_permits: Arc::new(tokio::sync::Semaphore::new(
                crate::mcp::policy::MAX_CONCURRENT_TOOL_CALLS,
            )),
            session_auth: Arc::new(RwLock::new(crate::mcp::host::SessionAuth::Interactive)),
        };
        (database, context)
    }

    fn settings(visible: &[&str]) -> McpSettings {
        McpSettings {
            enabled: true,
            access_level: McpAccessLevel::ReadOrganize,
            visible_accounts: Some(
                visible
                    .iter()
                    .map(|account| account.to_string())
                    .collect::<BTreeSet<String>>(),
            ),
            ..Default::default()
        }
    }

    fn event(name: &'static str, payload: Value) -> RuntimeEvent {
        RuntimeEvent {
            event: name,
            payload,
        }
    }

    fn seed_recording(database: &crate::db::Database, id: &str, account: Option<&str>) {
        let tracks = [(Track::Mic, TrackState::Active)];
        let reference = account.map(|account| NoteReference {
            version: 1,
            kind: "event".to_string(),
            id: format!("event-{id}"),
            account: Some(account.to_string()),
            calendar: Some("cal".to_string()),
            note: None,
            contact: None,
            series: None,
        });
        database
            .create_recording(&NewRecording {
                id,
                event_ref: reference.as_ref(),
                title: "Meeting",
                attendees: &[],
                started_at: "2026-01-01T00:00:00Z",
                audio_dir: "/tmp/audio",
                tracks: &tracks,
            })
            .unwrap();
    }

    #[test]
    fn filter_defaults_to_all_topics() {
        let filter = parse_filter(&serde_json::json!({})).unwrap();
        assert_eq!(filter.topics.len(), 11);
        assert_eq!(filter.account, None);
        let empty = parse_filter(&serde_json::json!({ "topics": [] })).unwrap();
        assert_eq!(empty.topics.len(), 11);
    }

    #[test]
    fn filter_keeps_requested_topics_and_account() {
        let filter = parse_filter(&serde_json::json!({
            "topics": ["mail.changed", "mail.changed", "snooze.woke"],
            "account": VISIBLE,
        }))
        .unwrap();
        assert_eq!(filter.topics, ["mail.changed", "snooze.woke"]);
        assert_eq!(filter.account.as_deref(), Some(VISIBLE));
    }

    #[test]
    fn filter_rejects_unknown_topics_and_bad_shapes() {
        let unknown = parse_filter(&serde_json::json!({ "topics": ["mail.changed", "bogus"] }));
        assert_eq!(unknown, Err(FilterError::UnknownTopic("bogus".to_string())));
        assert_eq!(
            parse_filter(&serde_json::json!({ "topics": [42] })),
            Err(FilterError::BadRequest(
                "event topics must be strings".to_string()
            ))
        );
        assert!(matches!(
            parse_filter(&serde_json::json!({ "topics": "mail.changed" })),
            Err(FilterError::BadRequest(_))
        ));
        assert!(matches!(
            parse_filter(&serde_json::json!({ "account": 7 })),
            Err(FilterError::BadRequest(_))
        ));
        assert!(matches!(
            parse_filter(&serde_json::json!(["mail.changed"])),
            Err(FilterError::BadRequest(_))
        ));
    }

    #[tokio::test]
    async fn every_topic_maps_from_its_source_event() {
        let (database, context) = context(settings(&[VISIBLE]));
        seed_recording(&database, "rec-1", Some(VISIBLE));
        let filter = EventFilter::all();
        let cases: Vec<(RuntimeEvent, &str)> = vec![
            (
                event(
                    "unread-counts-changed",
                    serde_json::json!({
                        "accountId": VISIBLE, "inbox": true, "sent": false,
                        "trash": false, "allMail": true, "snoozed": true,
                    }),
                ),
                "mail.changed",
            ),
            (
                event(
                    "snooze-woke",
                    serde_json::json!({ "accountId": VISIBLE, "count": 3 }),
                ),
                "snooze.woke",
            ),
            (
                event(
                    "mail-sync-activity",
                    serde_json::json!({ "accountId": VISIBLE, "active": true }),
                ),
                "sync.activity",
            ),
            (
                event("labels-changed", serde_json::json!(VISIBLE)),
                "labels.changed",
            ),
            (
                event(
                    "recordings-changed",
                    serde_json::json!({ "recordingId": "rec-1" }),
                ),
                "recording.changed",
            ),
            (event("drafts-changed", Value::Null), "drafts.changed"),
            (
                event(
                    "workspace-data-changed",
                    serde_json::json!({ "kind": "tasks" }),
                ),
                "tasks.changed",
            ),
            (
                event(
                    "workspace-data-changed",
                    serde_json::json!({ "kind": "notes" }),
                ),
                "notes.changed",
            ),
            (
                event(
                    "calendar-schedule-changed",
                    serde_json::json!({ "kind": "calendar" }),
                ),
                "calendar.changed",
            ),
            (
                event(
                    "mcp-proposals-changed",
                    serde_json::json!({ "kind": "mcp_proposals" }),
                ),
                "proposals.changed",
            ),
            (
                event("replicated-sync-status", Value::Null),
                "sync.replicated",
            ),
        ];
        assert_eq!(cases.len(), 11);
        for (source, topic) in cases {
            let mapped = map_event(&context, &filter, &source)
                .await
                .unwrap_or_else(|| panic!("{} should map to {topic}", source.event));
            assert_eq!(mapped.topic, topic, "source {}", source.event);
        }
    }

    #[tokio::test]
    async fn scoped_payloads_carry_the_account_fields() {
        let (_database, context) = context(settings(&[VISIBLE]));
        let filter = EventFilter::all();
        let mail = map_event(
            &context,
            &filter,
            &event(
                "unread-counts-changed",
                serde_json::json!({
                    "accountId": VISIBLE, "inbox": true, "sent": true,
                    "trash": false, "allMail": false, "snoozed": true,
                }),
            ),
        )
        .await
        .unwrap();
        assert_eq!(mail.account_id.as_deref(), Some(VISIBLE));
        assert_eq!(mail.data["inbox"], Value::Bool(true));
        assert_eq!(mail.data["snoozed"], Value::Bool(true));

        let snooze = map_event(
            &context,
            &filter,
            &event(
                "snooze-woke",
                serde_json::json!({ "accountId": VISIBLE, "count": 2 }),
            ),
        )
        .await
        .unwrap();
        assert_eq!(snooze.data["count"], serde_json::json!(2));

        let labels = map_event(
            &context,
            &filter,
            &event("labels-changed", serde_json::json!(VISIBLE)),
        )
        .await
        .unwrap();
        assert_eq!(labels.data, serde_json::json!({ "accountId": VISIBLE }));

        let ping = map_event(&context, &filter, &event("drafts-changed", Value::Null))
            .await
            .unwrap();
        assert_eq!(ping.account_id, None);
        assert_eq!(ping.data, serde_json::json!({}));
    }

    #[tokio::test]
    async fn hidden_accounts_are_dropped_for_scoped_topics() {
        let (_database, context) = context(settings(&[VISIBLE]));
        let filter = EventFilter::all();
        for source in [
            event(
                "unread-counts-changed",
                serde_json::json!({ "accountId": HIDDEN, "inbox": true }),
            ),
            event(
                "snooze-woke",
                serde_json::json!({ "accountId": HIDDEN, "count": 1 }),
            ),
            event(
                "mail-sync-activity",
                serde_json::json!({ "accountId": HIDDEN, "active": true }),
            ),
            event("labels-changed", serde_json::json!(HIDDEN)),
        ] {
            assert!(
                map_event(&context, &filter, &source).await.is_none(),
                "{} for a hidden account must drop",
                source.event
            );
        }
    }

    #[tokio::test]
    async fn account_filter_suppresses_other_accounts_and_unscoped_pings() {
        let (_database, context) = context(settings(&[VISIBLE, OTHER]));
        let filter = EventFilter {
            topics: EventFilter::all().topics,
            account: Some(VISIBLE.to_string()),
        };
        // Another visible account's scoped event is out of scope.
        assert!(map_event(
            &context,
            &filter,
            &event(
                "unread-counts-changed",
                serde_json::json!({ "accountId": OTHER, "inbox": true }),
            ),
        )
        .await
        .is_none());
        // The filtered account's own event still arrives.
        assert!(map_event(
            &context,
            &filter,
            &event(
                "snooze-woke",
                serde_json::json!({ "accountId": VISIBLE, "count": 1 })
            ),
        )
        .await
        .is_some());
        // Metadata-only pings carry no account, so a scoped filter
        // suppresses every one of them.
        for source in [
            event("drafts-changed", Value::Null),
            event(
                "workspace-data-changed",
                serde_json::json!({ "kind": "tasks" }),
            ),
            event(
                "workspace-data-changed",
                serde_json::json!({ "kind": "notes" }),
            ),
            event(
                "calendar-schedule-changed",
                serde_json::json!({ "kind": "calendar" }),
            ),
            event(
                "mcp-proposals-changed",
                serde_json::json!({ "kind": "mcp_proposals" }),
            ),
            event("replicated-sync-status", Value::Null),
        ] {
            assert!(
                map_event(&context, &filter, &source).await.is_none(),
                "{} must be suppressed by an account filter",
                source.event
            );
        }
    }

    #[tokio::test]
    async fn feature_gates_suppress_their_topics() {
        let mut gated = settings(&[VISIBLE]);
        gated.tasks_enabled = false;
        gated.notes_enabled = false;
        gated.calendar_enabled = false;
        let (_database, context) = context(gated);
        let filter = EventFilter::all();
        for source in [
            event(
                "workspace-data-changed",
                serde_json::json!({ "kind": "tasks" }),
            ),
            event(
                "workspace-data-changed",
                serde_json::json!({ "kind": "notes" }),
            ),
            event(
                "calendar-schedule-changed",
                serde_json::json!({ "kind": "calendar" }),
            ),
        ] {
            assert!(
                map_event(&context, &filter, &source).await.is_none(),
                "{} must be feature-gated off",
                source.event
            );
        }
        // Ungated pings still arrive.
        assert!(
            map_event(&context, &filter, &event("drafts-changed", Value::Null))
                .await
                .is_some()
        );
    }

    #[tokio::test]
    async fn unselected_topics_and_unknown_kinds_do_not_map() {
        let (_database, context) = context(settings(&[VISIBLE]));
        let mail_only = parse_filter(&serde_json::json!({ "topics": ["mail.changed"] })).unwrap();
        assert!(
            map_event(&context, &mail_only, &event("drafts-changed", Value::Null))
                .await
                .is_none()
        );
        let filter = EventFilter::all();
        assert!(map_event(
            &context,
            &filter,
            &event(
                "workspace-data-changed",
                serde_json::json!({ "kind": "other" })
            ),
        )
        .await
        .is_none());
        assert!(map_event(
            &context,
            &filter,
            &event("something-else", serde_json::json!({}))
        )
        .await
        .is_none());
    }

    #[tokio::test]
    async fn never_emitted_sources_always_drop() {
        let (_database, context) = context(settings(&[VISIBLE]));
        let filter = EventFilter::all();
        for source_name in NEVER_EMITTED {
            let source = event(
                source_name,
                serde_json::json!({ "accountId": VISIBLE, "kind": "tasks" }),
            );
            assert!(
                map_event(&context, &filter, &source).await.is_none(),
                "{source_name} must never be emitted"
            );
        }
    }

    #[tokio::test]
    async fn recording_changed_checks_owner_visibility() {
        let (database, context) = context(settings(&[VISIBLE]));
        seed_recording(&database, "rec-visible", Some(VISIBLE));
        seed_recording(&database, "rec-hidden", Some(HIDDEN));
        seed_recording(&database, "rec-adhoc", None);
        let filter = EventFilter::all();

        let visible = map_event(
            &context,
            &filter,
            &event(
                "recordings-changed",
                serde_json::json!({ "recordingId": "rec-visible" }),
            ),
        )
        .await
        .unwrap();
        assert_eq!(visible.topic, "recording.changed");
        assert_eq!(
            visible.data,
            serde_json::json!({ "recordingId": "rec-visible" })
        );

        for missing in ["rec-hidden", "rec-adhoc", "rec-does-not-exist"] {
            assert!(
                map_event(
                    &context,
                    &filter,
                    &event(
                        "recordings-changed",
                        serde_json::json!({ "recordingId": missing }),
                    ),
                )
                .await
                .is_none(),
                "recording {missing} must drop (hidden, ad-hoc, or missing)"
            );
        }

        // An account filter for another account drops it too.
        let scoped = EventFilter {
            topics: EventFilter::all().topics,
            account: Some(OTHER.to_string()),
        };
        assert!(map_event(
            &context,
            &scoped,
            &event(
                "recordings-changed",
                serde_json::json!({ "recordingId": "rec-visible" })
            ),
        )
        .await
        .is_none());
    }

    #[tokio::test]
    async fn recording_changed_is_calendar_gated() {
        let (database, context) = {
            let mut gated = settings(&[VISIBLE]);
            gated.calendar_enabled = false;
            context(gated)
        };
        seed_recording(&database, "rec-gated", Some(VISIBLE));
        let filter = EventFilter::all();
        assert!(map_event(
            &context,
            &filter,
            &event(
                "recordings-changed",
                serde_json::json!({ "recordingId": "rec-gated" })
            ),
        )
        .await
        .is_none());
    }
}
