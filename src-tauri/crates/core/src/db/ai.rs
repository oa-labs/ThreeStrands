use chrono::{Days, NaiveDate};
use rusqlite::{params, OptionalExtension};

use super::{Database, DbResult};
use crate::models::{ActionAnalysis, ActionProposal, AiActivity, AiUsageDay};

/// Daily usage rows older than this are pruned when new usage is recorded.
pub const AI_USAGE_RETENTION_DAYS: u64 = 90;

/// The most AI activity entries kept; older ones are pruned as new ones are added.
pub const MAX_AI_ACTIVITY_ENTRIES: i64 = 500;

impl Database {
    /// The saved suggestions for a thread, if they were produced for its
    /// current newest message.
    pub fn thread_analysis(
        &self,
        thread_id: &str,
        last_message_at: &str,
    ) -> DbResult<Option<ActionAnalysis>> {
        let saved: Option<String> = self.with_connection(|connection| {
            Ok(connection
                .query_row(
                    "SELECT analysis_json FROM ai_thread_analyses WHERE thread_id = ?1 AND last_message_at = ?2",
                    params![thread_id, last_message_at],
                    |row| row.get(0),
                )
                .optional()?)
        })?;
        // A row this build cannot read is treated as missing, so analysis
        // simply runs again instead of failing.
        Ok(saved.and_then(|json| serde_json::from_str(&json).ok()))
    }

    /// The newest message time and focus start of the thread's saved
    /// suggestions, if any; see `ai::PriorCoverage`.
    pub fn thread_analysis_coverage(
        &self,
        thread_id: &str,
    ) -> DbResult<Option<(String, Option<String>)>> {
        self.with_connection(|connection| {
            Ok(connection
                .query_row(
                    "SELECT last_message_at, focus_from FROM ai_thread_analyses WHERE thread_id = ?1",
                    [thread_id],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .optional()?)
        })
    }

    /// Saves the thread's suggestions for the newest message time
    /// `last_message_at`, focused on messages from `focus_from`. Suggestions saved for a newer message are never
    /// replaced by a slower request for an older one; suggestions saved for
    /// the same message are replaced only when `replace_same_revision` is
    /// set. Returns whether this set was saved.
    #[cfg(test)]
    pub fn save_thread_analysis(
        &self,
        thread_id: &str,
        last_message_at: &str,
        analysis: &ActionAnalysis,
        generated_at: &str,
        replace_same_revision: bool,
        focus_from: Option<&str>,
    ) -> DbResult<bool> {
        self.save_thread_analysis_with_provenance(
            thread_id,
            last_message_at,
            analysis,
            generated_at,
            replace_same_revision,
            focus_from,
            None,
        )
    }
    /// Results retain their own provenance after the short-lived request journal expires.
    #[cfg(test)]
    pub fn ai_result_provenance(
        &self,
        thread_id: &str,
    ) -> DbResult<(
        Option<crate::ai::requests::RequestRecord>,
        Option<crate::ai::requests::RequestRecord>,
    )> {
        self.with_connection(|connection| {
            let row: Option<(Option<String>,Option<String>)> = connection.query_row("SELECT summary_json,analysis_json FROM ai_result_provenance WHERE thread_id=?1", [thread_id], |row| Ok((row.get(0)?,row.get(1)?))).optional()?;
            let (summary,analysis) = row.unwrap_or_default();
            Ok((summary.and_then(|json| serde_json::from_str(&json).ok()), analysis.and_then(|json| serde_json::from_str(&json).ok())))
        })
    }
    pub fn save_thread_analysis_with_provenance(
        &self,
        thread_id: &str,
        last_message_at: &str,
        analysis: &ActionAnalysis,
        generated_at: &str,
        replace_same_revision: bool,
        focus_from: Option<&str>,
        provenance: Option<&crate::ai::requests::RequestRecord>,
    ) -> DbResult<bool> {
        let json = serde_json::to_string(analysis).map_err(super::serialization_error)?;
        let provenance_json = provenance
            .map(serde_json::to_string)
            .transpose()
            .map_err(super::serialization_error)?;
        self.with_transaction(|connection| {
            let changed = connection.execute(
                "INSERT INTO ai_thread_analyses(thread_id, last_message_at, analysis_json, generated_at, focus_from)
                 VALUES (?1, ?2, ?3, ?4, ?6)
                 ON CONFLICT(thread_id) DO UPDATE SET
                    last_message_at = excluded.last_message_at,
                    analysis_json = excluded.analysis_json,
                    generated_at = excluded.generated_at,
                    focus_from = excluded.focus_from
                 WHERE excluded.last_message_at > ai_thread_analyses.last_message_at
                    OR (?5 AND excluded.last_message_at = ai_thread_analyses.last_message_at)",
                params![thread_id, last_message_at, json, generated_at, replace_same_revision, focus_from],
            )? > 0;
            if changed {
                connection.execute("INSERT INTO ai_result_provenance(thread_id,analysis_json) VALUES(?1,?2) ON CONFLICT(thread_id) DO UPDATE SET analysis_json=excluded.analysis_json", params![thread_id,provenance_json])?;
            }
            Ok(changed)
        })
    }

    /// Removes one handled suggestion (discarded, or turned into a task or
    /// event) from the thread's saved suggestions, so reopening the thread
    /// doesn't offer it again. Only the saved set for `last_message_at` is
    /// changed. Returns false when nothing matched, as for a suggestion that
    /// came from chat and was never saved.
    pub fn remove_thread_suggestion(
        &self,
        thread_id: &str,
        last_message_at: &str,
        proposal: &ActionProposal,
    ) -> DbResult<bool> {
        let target = serde_json::to_value(proposal).map_err(super::serialization_error)?;
        self.with_transaction(|transaction| {
            let saved: Option<String> = transaction
                .query_row(
                    "SELECT analysis_json FROM ai_thread_analyses WHERE thread_id = ?1 AND last_message_at = ?2",
                    params![thread_id, last_message_at],
                    |row| row.get(0),
                )
                .optional()?;
            let Some(mut analysis) = saved.and_then(|json| serde_json::from_str::<ActionAnalysis>(&json).ok()) else {
                return Ok(false);
            };
            // Compare normalized JSON so defaults filled in on either side still match.
            let Some(position) = analysis
                .proposals
                .iter()
                .position(|candidate| serde_json::to_value(candidate).ok().as_ref() == Some(&target))
            else {
                return Ok(false);
            };
            analysis.proposals.remove(position);
            let json = serde_json::to_string(&analysis).map_err(super::serialization_error)?;
            transaction.execute(
                "UPDATE ai_thread_analyses SET analysis_json = ?3 WHERE thread_id = ?1 AND last_message_at = ?2",
                params![thread_id, last_message_at, json],
            )?;
            Ok(true)
        })
    }

    /// Adds one completed provider request to the day's usage and prunes
    /// rows older than the retention window. `day` is a local `YYYY-MM-DD`.
    pub fn record_ai_usage(
        &self,
        day: &str,
        provider: &str,
        model: &str,
        input_tokens: u64,
        output_tokens: u64,
        cache_read_input_tokens: u64,
        cache_creation_input_tokens: u64,
        cost_usd: Option<f64>,
    ) -> DbResult<()> {
        let date = NaiveDate::parse_from_str(day, "%Y-%m-%d").map_err(super::display_error)?;
        let cutoff = date
            .checked_sub_days(Days::new(AI_USAGE_RETENTION_DAYS))
            .unwrap_or(date)
            .format("%Y-%m-%d")
            .to_string();
        let cost = cost_usd.filter(|cost| cost.is_finite() && *cost >= 0.0);
        let to_i64 = |value: u64| i64::try_from(value).unwrap_or(i64::MAX);
        self.with_transaction(|transaction| {
            transaction.execute(
                "INSERT INTO ai_usage(day, provider, model, requests, input_tokens, output_tokens, cache_read_input_tokens, cache_creation_input_tokens, reported_cost_requests, reported_cost_usd)
                 VALUES (?1, ?2, ?3, 1, ?4, ?5, ?6, ?7, ?8, ?9)
                 ON CONFLICT(day, provider, model) DO UPDATE SET
                    requests = requests + 1,
                    input_tokens = input_tokens + excluded.input_tokens,
                    output_tokens = output_tokens + excluded.output_tokens,
                    cache_read_input_tokens = cache_read_input_tokens + excluded.cache_read_input_tokens,
                    cache_creation_input_tokens = cache_creation_input_tokens + excluded.cache_creation_input_tokens,
                    reported_cost_requests = reported_cost_requests + excluded.reported_cost_requests,
                    reported_cost_usd = reported_cost_usd + excluded.reported_cost_usd",
                params![
                    day,
                    provider,
                    model,
                    to_i64(input_tokens),
                    to_i64(output_tokens),
                    to_i64(cache_read_input_tokens),
                    to_i64(cache_creation_input_tokens),
                    i64::from(cost.is_some()),
                    cost.unwrap_or(0.0),
                ],
            )?;
            transaction.execute("DELETE FROM ai_usage WHERE day <= ?1", [cutoff])?;
            Ok(())
        })
    }

    /// Logs one completed provider request for Settings → AI and prunes
    /// entries past the usage retention window or the entry limit. `at` is
    /// an RFC 3339 time.
    pub fn record_ai_activity(&self, entry: &AiActivity) -> DbResult<()> {
        let cutoff = chrono::DateTime::parse_from_rfc3339(&entry.at)
            .map_err(super::display_error)?
            .checked_sub_days(Days::new(AI_USAGE_RETENTION_DAYS))
            .map(|cutoff| cutoff.to_rfc3339())
            .unwrap_or_default();
        self.with_transaction(|transaction| {
            transaction.execute(
                "INSERT INTO ai_activity(at, feature, provider, model, subject, message_count, input_tokens, output_tokens)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![
                    entry.at,
                    entry.feature,
                    entry.provider,
                    entry.model,
                    entry.subject,
                    entry.message_count,
                    entry.input_tokens,
                    entry.output_tokens,
                ],
            )?;
            transaction.execute(
                "DELETE FROM ai_activity WHERE at < ?1 OR id NOT IN
                    (SELECT id FROM ai_activity ORDER BY at DESC, id DESC LIMIT ?2)",
                params![cutoff, MAX_AI_ACTIVITY_ENTRIES],
            )?;
            Ok(())
        })
    }

    /// The most recent AI activity, newest first.
    pub fn ai_activity(&self, limit: usize) -> DbResult<Vec<AiActivity>> {
        self.with_connection(|connection| {
            let mut statement = connection.prepare(
                "SELECT at, feature, provider, model, subject, message_count, input_tokens, output_tokens
                 FROM ai_activity ORDER BY at DESC, id DESC LIMIT ?1",
            )?;
            let rows = statement.query_map([i64::try_from(limit).unwrap_or(i64::MAX)], |row| {
                Ok(AiActivity {
                    at: row.get(0)?,
                    feature: row.get(1)?,
                    provider: row.get(2)?,
                    model: row.get(3)?,
                    subject: row.get(4)?,
                    message_count: row.get(5)?,
                    input_tokens: row.get(6)?,
                    output_tokens: row.get(7)?,
                })
            })?;
            Ok(rows.collect::<Result<Vec<_>, _>>()?)
        })
    }

    /// The conversations that best match any of the search words, most
    /// relevant first, excluding the open conversation and trashed mail.
    /// Terms must already be plain words (see `ai::chat_search_terms`).
    pub fn chat_search_thread_ids(
        &self,
        terms: &[String],
        exclude_thread_id: &str,
        limit: usize,
        account_id: Option<&str>,
    ) -> DbResult<Vec<String>> {
        let words: Vec<&String> = terms
            .iter()
            .filter(|term| !term.is_empty() && term.chars().all(char::is_alphanumeric))
            .collect();
        if words.is_empty() || limit == 0 {
            return Ok(Vec::new());
        }
        let query = words
            .iter()
            .map(|word| format!("\"{word}\"*"))
            .collect::<Vec<_>>()
            .join(" OR ");
        self.with_connection(|connection| {
            let mut statement = connection.prepare(
                "SELECT t.id FROM thread_search s JOIN threads t ON t.id = s.thread_id
                 WHERE thread_search MATCH ?1 AND t.trashed = 0 AND t.id <> ?2
                   AND (?4 IS NULL OR t.account_id = ?4)
                   AND NOT EXISTS (SELECT 1 FROM json_each(t.labels_json) WHERE value = 'SPAM')
                 ORDER BY rank, t.last_received_at DESC
                 LIMIT ?3",
            )?;
            let rows = statement.query_map(
                params![
                    query,
                    exclude_thread_id,
                    i64::try_from(limit).unwrap_or(i64::MAX),
                    account_id,
                ],
                |row| row.get(0),
            )?;
            Ok(rows.collect::<Result<Vec<_>, _>>()?)
        })
    }

    /// Usage rows from `since_day` (inclusive), newest first.
    pub fn ai_usage_since(&self, since_day: &str) -> DbResult<Vec<AiUsageDay>> {
        self.with_connection(|connection| {
            let mut statement = connection.prepare(
                "SELECT day, provider, model, requests, input_tokens, output_tokens, cache_read_input_tokens, cache_creation_input_tokens, reported_cost_requests, reported_cost_usd
                 FROM ai_usage WHERE day >= ?1 ORDER BY day DESC, provider, model",
            )?;
            let rows = statement.query_map([since_day], |row| {
                Ok(AiUsageDay {
                    day: row.get(0)?,
                    provider: row.get(1)?,
                    model: row.get(2)?,
                    requests: row.get(3)?,
                    input_tokens: row.get(4)?,
                    output_tokens: row.get(5)?,
                    cache_read_input_tokens: row.get(6)?,
                    cache_creation_input_tokens: row.get(7)?,
                    reported_cost_requests: row.get(8)?,
                    reported_cost_usd: row.get(9)?,
                })
            })?;
            Ok(rows.collect::<Result<Vec<_>, _>>()?)
        })
    }
}

#[cfg(test)]
mod tests {
    use crate::db::Database;
    use crate::models::{ActionAnalysis, ActionProposal};
    use rusqlite::params;

    fn database_with_thread() -> Database {
        let database = Database::open_memory();
        database
            .connection()
            .unwrap()
            .execute(
                "INSERT INTO threads(
                    id, provider_thread_id, subject, snippet, participants_json,
                    last_message_at, unread, starred, archived, labels_json,
                    trashed, account_id, summary, summary_generated_at,
                    has_attachments, last_received_at
                 ) VALUES ('account:thread', 'thread', 'Planning', 'Please reply', '[]',
                           '2026-09-19T10:00:00Z', 0, 0, 0, '[]', 0, 'account@example.com',
                           NULL, NULL, 0, '2026-09-19T10:00:00Z')",
                [],
            )
            .unwrap();
        database
    }

    fn analysis(hidden_count: usize) -> ActionAnalysis {
        let proposal: ActionProposal = serde_json::from_value(serde_json::json!({
            "type": "task", "kind": "action", "title": "Send the deck", "notes": null,
            "dueKind": "none", "dueValue": null, "timeZone": null, "repeatIntervalDays": null,
            "confidence": 0.9, "evidence": {"sourceMessageId": "m1", "excerpt": "Send the deck"},
        }))
        .unwrap();
        ActionAnalysis {
            proposals: vec![proposal],
            hidden_count,
            extra_count: 0,
        }
    }

    #[test]
    fn cached_result_provenance_is_atomic_revision_guarded_and_deleted_with_mail() {
        let database = database_with_thread();
        let context = crate::ai::manifest::PreparedContext::new(
            r#"{"messages":[{"sourceMessageId":"m1","bodyText":"Private source"}]}"#,
            Default::default(),
        )
        .unwrap();
        let provenance = crate::ai::requests::RequestRecord {
            attempt_id: "attempt".into(),
            request_id: "request".into(),
            at: "2026-09-20T10:00:00Z".into(),
            feature: "brief".into(),
            provider: "custom".into(),
            model: "model".into(),
            endpoint_revision: "endpoint-hash".into(),
            prompt_version: 1,
            schema_version: 1,
            prompt_revision: "prompt-hash".into(),
            schema_revision: Some("schema-hash".into()),
            context: context.manifest,
            response_revision: Some("response-hash".into()),
            outcome: "received".into(),
            request_outcome: "succeeded".into(),
            charged_usd: 0.1,
            price: None,
        };
        let revision = "2026-09-20T10:00:00Z";
        assert!(database
            .set_thread_summary_with_provenance(
                "account:thread",
                "Summary",
                revision,
                revision,
                None,
                Some(&provenance),
                &[crate::models::BriefEvidence {
                    claim: "Waiting for the final figures".into(),
                    source: crate::models::ProposalEvidence {
                        source_message_id: "message-1".into(),
                        excerpt: "I will send the figures".into(),
                    },
                }],
            )
            .unwrap());
        assert!(database
            .save_thread_analysis_with_provenance(
                "account:thread",
                revision,
                &analysis(0),
                revision,
                true,
                None,
                Some(&provenance)
            )
            .unwrap());
        let (summary, suggestions) = database.ai_result_provenance("account:thread").unwrap();
        assert_eq!(summary.unwrap().prompt_revision, "prompt-hash");
        assert_eq!(suggestions.unwrap().request_id, "request");
        assert_eq!(
            database
                .get_thread("account:thread")
                .unwrap()
                .thread
                .summary_evidence[0]
                .source
                .source_message_id,
            "message-1"
        );
        // A late result must not detach the metadata from the winning result.
        assert!(!database
            .set_thread_summary_with_provenance(
                "account:thread",
                "Old",
                revision,
                "2026-09-19T10:00:00Z",
                None,
                None,
                &[],
            )
            .unwrap());
        assert!(!database
            .save_thread_analysis_with_provenance(
                "account:thread",
                "2026-09-19T10:00:00Z",
                &analysis(0),
                revision,
                false,
                None,
                None
            )
            .unwrap());
        assert!(database
            .ai_result_provenance("account:thread")
            .unwrap()
            .0
            .is_some());
        // Legacy/unversioned writers must not retain metadata for different text.
        database
            .set_thread_summary("account:thread", "Replacement", revision, revision, None)
            .unwrap();
        assert!(database
            .ai_result_provenance("account:thread")
            .unwrap()
            .0
            .is_none());
        assert!(database
            .ai_result_provenance("account:thread")
            .unwrap()
            .1
            .is_some());
        database
            .connection()
            .unwrap()
            .execute("DELETE FROM threads WHERE id='account:thread'", [])
            .unwrap();
        let result = database.ai_result_provenance("account:thread").unwrap();
        assert!(result.0.is_none() && result.1.is_none());
    }

    #[test]
    fn thread_analysis_is_reused_only_for_the_same_newest_message() {
        let database = database_with_thread();
        assert!(database
            .thread_analysis("account:thread", "2026-09-19T10:00:00Z")
            .unwrap()
            .is_none());

        database
            .save_thread_analysis(
                "account:thread",
                "2026-09-19T10:00:00Z",
                &analysis(1),
                "2026-09-19T11:00:00Z",
                true,
                None,
            )
            .unwrap();
        let saved = database
            .thread_analysis("account:thread", "2026-09-19T10:00:00Z")
            .unwrap()
            .unwrap();
        assert_eq!((saved.proposals.len(), saved.hidden_count), (1, 1));
        assert!(database
            .thread_analysis("account:thread", "2026-09-20T10:00:00Z")
            .unwrap()
            .is_none());

        database
            .save_thread_analysis(
                "account:thread",
                "2026-09-20T10:00:00Z",
                &analysis(0),
                "2026-09-20T11:00:00Z",
                true,
                None,
            )
            .unwrap();
        assert!(database
            .thread_analysis("account:thread", "2026-09-19T10:00:00Z")
            .unwrap()
            .is_none());
        assert_eq!(
            database
                .thread_analysis("account:thread", "2026-09-20T10:00:00Z")
                .unwrap()
                .unwrap()
                .hidden_count,
            0
        );
    }

    fn task(title: &str) -> ActionProposal {
        serde_json::from_value(serde_json::json!({
            "type": "task", "kind": "action", "title": title, "notes": null,
            "dueKind": "none", "dueValue": null, "timeZone": null, "repeatIntervalDays": null,
            "confidence": 0.9, "evidence": {"sourceMessageId": "m1", "excerpt": title},
        }))
        .unwrap()
    }

    fn saved_titles(database: &Database, revision: &str) -> Option<Vec<String>> {
        database
            .thread_analysis("account:thread", revision)
            .unwrap()
            .map(|analysis| {
                analysis
                    .proposals
                    .into_iter()
                    .map(|proposal| match proposal {
                        ActionProposal::Task(task) => task.title,
                        ActionProposal::Meeting(meeting) => meeting.title,
                    })
                    .collect()
            })
    }

    #[test]
    fn removing_a_handled_suggestion_keeps_the_rest_for_the_same_revision() {
        let database = database_with_thread();
        let revision = "2026-09-19T10:00:00Z";
        database
            .save_thread_analysis(
                "account:thread",
                revision,
                &ActionAnalysis {
                    proposals: vec![task("Send the deck"), task("Book the room")],
                    hidden_count: 2,
                    extra_count: 0,
                },
                "2026-09-19T11:00:00Z",
                true,
                None,
            )
            .unwrap();

        assert!(database
            .remove_thread_suggestion("account:thread", revision, &task("Send the deck"))
            .unwrap());
        assert_eq!(
            saved_titles(&database, revision),
            Some(vec!["Book the room".to_string()])
        );
        assert_eq!(
            database
                .thread_analysis("account:thread", revision)
                .unwrap()
                .unwrap()
                .hidden_count,
            2
        );

        // A suggestion that was never saved, such as one from chat, changes nothing.
        assert!(!database
            .remove_thread_suggestion("account:thread", revision, &task("From chat"))
            .unwrap());
        assert_eq!(
            saved_titles(&database, revision),
            Some(vec!["Book the room".to_string()])
        );
    }

    #[test]
    fn a_slower_request_never_replaces_suggestions_saved_for_a_newer_message() {
        let database = database_with_thread();
        let (older, newer) = ("2026-09-19T10:00:00Z", "2026-09-20T10:00:00Z");
        assert!(database
            .save_thread_analysis(
                "account:thread",
                newer,
                &analysis(0),
                "2026-09-20T11:00:00Z",
                true,
                None
            )
            .unwrap());
        assert!(!database
            .save_thread_analysis(
                "account:thread",
                older,
                &analysis(1),
                "2026-09-20T12:00:00Z",
                true,
                None
            )
            .unwrap());
        assert!(database
            .thread_analysis("account:thread", older)
            .unwrap()
            .is_none());
        assert_eq!(
            database
                .thread_analysis("account:thread", newer)
                .unwrap()
                .unwrap()
                .hidden_count,
            0
        );
    }

    #[test]
    fn a_cache_fill_keeps_the_saved_set_for_the_same_message_but_a_brief_replaces_it() {
        let database = database_with_thread();
        let revision = "2026-09-19T10:00:00Z";
        let both = ActionAnalysis {
            proposals: vec![task("Send the deck"), task("Book the room")],
            hidden_count: 0,
            extra_count: 0,
        };
        assert!(database
            .save_thread_analysis(
                "account:thread",
                revision,
                &both,
                "2026-09-19T11:00:00Z",
                false,
                None
            )
            .unwrap());
        // The user handles one suggestion; a concurrent analysis of the same
        // message then finishes and must not bring it back.
        assert!(database
            .remove_thread_suggestion("account:thread", revision, &task("Send the deck"))
            .unwrap());
        assert!(!database
            .save_thread_analysis(
                "account:thread",
                revision,
                &both,
                "2026-09-19T11:01:00Z",
                false,
                None
            )
            .unwrap());
        assert_eq!(
            saved_titles(&database, revision),
            Some(vec!["Book the room".to_string()])
        );
        // An explicit brief of the same message replaces the saved set.
        assert!(database
            .save_thread_analysis(
                "account:thread",
                revision,
                &both,
                "2026-09-19T11:02:00Z",
                true,
                None
            )
            .unwrap());
        assert_eq!(
            saved_titles(&database, revision).map(|titles| titles.len()),
            Some(2)
        );
    }

    #[test]
    fn removing_a_suggestion_ignores_other_revisions_and_missing_rows() {
        let database = database_with_thread();
        assert!(!database
            .remove_thread_suggestion(
                "account:thread",
                "2026-09-19T10:00:00Z",
                &task("Send the deck")
            )
            .unwrap());

        database
            .save_thread_analysis(
                "account:thread",
                "2026-09-20T10:00:00Z",
                &analysis(0),
                "2026-09-20T11:00:00Z",
                true,
                None,
            )
            .unwrap();
        // A removal for the older revision leaves the newer saved set alone.
        assert!(!database
            .remove_thread_suggestion(
                "account:thread",
                "2026-09-19T10:00:00Z",
                &task("Send the deck")
            )
            .unwrap());
        assert_eq!(
            saved_titles(&database, "2026-09-20T10:00:00Z"),
            Some(vec!["Send the deck".to_string()])
        );
    }

    #[test]
    fn suggestions_saved_before_date_only_events_still_load_and_can_be_removed() {
        let database = database_with_thread();
        database
            .save_thread_analysis(
                "account:thread",
                "2026-09-19T10:00:00Z",
                &analysis(0),
                "2026-09-19T11:00:00Z",
                true,
                None,
            )
            .unwrap();
        // The saved shape before `eventDate` and `extraCount` existed.
        let earlier = serde_json::json!({
            "proposals": [{
                "type": "meeting", "intent": "schedule", "title": "Planning", "participants": [],
                "location": null, "rawTimeLanguage": "next Friday", "normalizedStart": null,
                "normalizedEnd": null, "searchRangeStart": null, "searchRangeEnd": null,
                "durationMinutes": 30, "timeZone": null, "confidence": 0.5,
                "evidence": {"sourceMessageId": "m1", "excerpt": "Can we meet next Friday?"},
            }],
            "hiddenCount": 1,
        });
        database
            .connection()
            .unwrap()
            .execute(
                "UPDATE ai_thread_analyses SET analysis_json = ?1",
                params![earlier.to_string()],
            )
            .unwrap();
        let loaded = database
            .thread_analysis("account:thread", "2026-09-19T10:00:00Z")
            .unwrap()
            .expect("an earlier saved analysis still loads");
        assert_eq!(loaded.hidden_count, 1);
        assert_eq!(loaded.extra_count, 0);
        let ActionProposal::Meeting(meeting) = &loaded.proposals[0] else {
            panic!("expected the saved meeting");
        };
        assert!(meeting.event_date.is_none());
        assert!(database
            .remove_thread_suggestion(
                "account:thread",
                "2026-09-19T10:00:00Z",
                &loaded.proposals[0]
            )
            .unwrap());
    }

    #[test]
    fn thread_analysis_is_removed_with_its_thread_and_ignores_unreadable_rows() {
        let database = database_with_thread();
        database
            .save_thread_analysis(
                "account:thread",
                "2026-09-19T10:00:00Z",
                &analysis(0),
                "2026-09-19T11:00:00Z",
                true,
                None,
            )
            .unwrap();
        let connection = database.connection().unwrap();
        connection
            .execute(
                "UPDATE ai_thread_analyses SET analysis_json = '{\"proposals\":[],\"tool\":1}'",
                [],
            )
            .unwrap();
        drop(connection);
        assert!(database
            .thread_analysis("account:thread", "2026-09-19T10:00:00Z")
            .unwrap()
            .is_none());

        database
            .connection()
            .unwrap()
            .execute("DELETE FROM threads WHERE id = 'account:thread'", [])
            .unwrap();
        let remaining: i64 = database
            .connection()
            .unwrap()
            .query_row("SELECT COUNT(*) FROM ai_thread_analyses", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(remaining, 0);
    }

    #[test]
    fn usage_accumulates_per_day_and_model_and_keeps_reported_cost_separate() {
        let database = Database::open_memory();
        database
            .record_ai_usage("2026-09-29", "openai", "gpt-4o", 1_000, 200, 40, 10, None)
            .unwrap();
        database
            .record_ai_usage("2026-09-29", "openai", "gpt-4o", 500, 100, 2, 3, None)
            .unwrap();
        database
            .record_ai_usage(
                "2026-09-29",
                "openrouter",
                "openai/gpt-4o",
                300,
                50,
                0,
                0,
                Some(0.0125),
            )
            .unwrap();
        database
            .record_ai_usage(
                "2026-09-29",
                "openrouter",
                "openai/gpt-4o",
                10,
                5,
                0,
                0,
                Some(f64::NAN),
            )
            .unwrap();
        database
            .record_ai_usage("2026-09-28", "openai", "gpt-4o", 10, 1, 0, 0, None)
            .unwrap();

        let today = database.ai_usage_since("2026-09-29").unwrap();
        assert_eq!(today.len(), 2);
        let openai = today.iter().find(|row| row.provider == "openai").unwrap();
        assert_eq!(
            (
                openai.requests,
                openai.input_tokens,
                openai.output_tokens,
                openai.cache_read_input_tokens,
                openai.cache_creation_input_tokens,
                openai.reported_cost_requests
            ),
            (2, 1_500, 300, 42, 13, 0)
        );
        let openrouter = today
            .iter()
            .find(|row| row.provider == "openrouter")
            .unwrap();
        assert_eq!(
            (openrouter.requests, openrouter.reported_cost_requests),
            (2, 1)
        );
        assert!((openrouter.reported_cost_usd - 0.0125).abs() < 1e-9);
        assert_eq!(database.ai_usage_since("2026-09-28").unwrap().len(), 3);
    }

    #[test]
    fn usage_older_than_the_retention_window_is_pruned() {
        let database = Database::open_memory();
        let day = |offset: u64| {
            chrono::NaiveDate::from_ymd_opt(2026, 9, 29)
                .unwrap()
                .checked_sub_days(chrono::Days::new(offset))
                .unwrap()
                .format("%Y-%m-%d")
                .to_string()
        };
        for offset in [
            super::AI_USAGE_RETENTION_DAYS - 1,
            super::AI_USAGE_RETENTION_DAYS,
            super::AI_USAGE_RETENTION_DAYS + 1,
        ] {
            database
                .record_ai_usage(&day(offset), "openai", "gpt-4o", 1, 1, 0, 0, None)
                .unwrap();
        }
        database
            .record_ai_usage(&day(0), "openai", "gpt-4o", 1, 1, 0, 0, None)
            .unwrap();
        let days = database
            .ai_usage_since("2000-01-01")
            .unwrap()
            .into_iter()
            .map(|row| row.day)
            .collect::<Vec<_>>();
        assert_eq!(days, vec![day(0), day(super::AI_USAGE_RETENTION_DAYS - 1)]);
        assert!(database
            .record_ai_usage("not-a-day", "openai", "gpt-4o", 1, 1, 0, 0, None)
            .is_err());
    }

    #[test]
    fn ai_usage_rolls_back_when_pruning_fails() {
        let database = Database::open_memory();
        let day = "2026-10-01";
        let record =
            || database.record_ai_usage(day, "provider", "model", 10, 2, 3, 4, Some(0.125));
        record().unwrap();
        let older = "2026-01-01";
        database
            .record_ai_usage(older, "provider", "model", 1, 1, 0, 0, None)
            .unwrap();
        let before = database.ai_usage_since(older).unwrap();
        assert_eq!(before.len(), 2);
        database
            .connection()
            .unwrap()
            .execute_batch(
                "CREATE TRIGGER fail_usage_pruning BEFORE DELETE ON ai_usage
                 BEGIN SELECT RAISE(ABORT, 'usage pruning failed'); END;",
            )
            .unwrap();

        assert!(record()
            .unwrap_err()
            .to_string()
            .contains("usage pruning failed"));
        assert_eq!(database.ai_usage_since(older).unwrap(), before);

        database
            .connection()
            .unwrap()
            .execute_batch("DROP TRIGGER fail_usage_pruning")
            .unwrap();
        record().unwrap();
        let rows = database.ai_usage_since(older).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].requests, 2);
        assert_eq!(rows[0].reported_cost_usd, 0.25);
    }

    fn activity(at: &str, feature: &str) -> crate::models::AiActivity {
        crate::models::AiActivity {
            at: at.into(),
            feature: feature.into(),
            provider: "anthropic".into(),
            model: "claude".into(),
            subject: Some("Lunch".into()),
            message_count: Some(2),
            input_tokens: 1_200,
            output_tokens: 80,
        }
    }

    #[test]
    fn ai_activity_rolls_back_when_pruning_fails() {
        let database = Database::open_memory();
        let older = activity("2026-01-01T09:00:00+00:00", "brief");
        let current = activity("2026-10-01T09:00:00+00:00", "chat");
        database.record_ai_activity(&older).unwrap();
        database
            .connection()
            .unwrap()
            .execute_batch(
                "CREATE TRIGGER fail_activity_pruning BEFORE DELETE ON ai_activity
                 BEGIN SELECT RAISE(ABORT, 'activity pruning failed'); END;",
            )
            .unwrap();

        assert!(database
            .record_ai_activity(&current)
            .unwrap_err()
            .to_string()
            .contains("activity pruning failed"));
        assert_eq!(database.ai_activity(10).unwrap(), vec![older]);

        database
            .connection()
            .unwrap()
            .execute_batch("DROP TRIGGER fail_activity_pruning")
            .unwrap();
        database.record_ai_activity(&current).unwrap();
        assert_eq!(database.ai_activity(10).unwrap(), vec![current]);
    }

    #[test]
    fn ai_activity_lists_newest_first_and_prunes_by_age_and_count() {
        let database = Database::open_memory();
        database
            .record_ai_activity(&activity("2026-06-01T09:00:00+00:00", "brief"))
            .unwrap();
        database
            .record_ai_activity(&activity("2026-10-01T09:00:00+00:00", "chat"))
            .unwrap();
        database
            .record_ai_activity(&activity("2026-10-02T09:00:00+00:00", "brief"))
            .unwrap();
        // The June entry is past the retention window of the newest one.
        let listed = database.ai_activity(10).unwrap();
        assert_eq!(
            listed
                .iter()
                .map(|entry| entry.feature.as_str())
                .collect::<Vec<_>>(),
            vec!["brief", "chat"]
        );
        assert_eq!(listed[0], activity("2026-10-02T09:00:00+00:00", "brief"));
        assert_eq!(database.ai_activity(1).unwrap().len(), 1);

        for minute in 0..super::MAX_AI_ACTIVITY_ENTRIES + 5 {
            let at = format!("2026-10-03T{:02}:{:02}:00+00:00", minute / 60, minute % 60);
            database
                .record_ai_activity(&activity(&at, "summary"))
                .unwrap();
        }
        let kept = database.ai_activity(10_000).unwrap();
        assert_eq!(kept.len() as i64, super::MAX_AI_ACTIVITY_ENTRIES);
        assert!(kept.iter().all(|entry| entry.feature == "summary"));
        assert!(database
            .record_ai_activity(&activity("not a time", "brief"))
            .is_err());
    }

    #[test]
    fn saved_suggestions_remember_where_their_new_messages_started() {
        let database = database_with_thread();
        assert_eq!(
            database.thread_analysis_coverage("account:thread").unwrap(),
            None
        );
        database
            .save_thread_analysis(
                "account:thread",
                "2026-09-20T10:00:00Z",
                &analysis(0),
                "2026-09-20T11:00:00Z",
                true,
                Some("2026-09-19T10:00:00Z"),
            )
            .unwrap();
        assert_eq!(
            database.thread_analysis_coverage("account:thread").unwrap(),
            Some((
                "2026-09-20T10:00:00Z".to_string(),
                Some("2026-09-19T10:00:00Z".to_string())
            ))
        );
    }
}
