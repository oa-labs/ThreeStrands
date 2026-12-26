//! Durable background runner for standing Inbox Assistants.

use std::collections::BTreeMap;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Mutex,
};

use chrono::{DateTime, Utc};
use tokio::sync::Notify;

use super::analyzer::{analyze_candidate, analyze_digest_chunk, DigestGist};
use super::candidates::{CandidateBatch, DeterministicProposal};
use super::policy::*;
use super::{AgentId, AiRunConfig, InboxAgentRun, InboxAgentRunUsage};
use crate::ai::{get_key_for, AiProvider};
use crate::db::Database;

#[derive(Clone, Debug)]
pub(crate) struct RunExecutionReport {
    pub scanned: i64,
    pub proposed: i64,
}

#[async_trait::async_trait]
pub(crate) trait Executor: Send + Sync {
    async fn execute(
        &self,
        db: &Database,
        run: &InboxAgentRun,
        ai: Option<&AiRunConfig>,
        owner: &str,
        now: i64,
        stopped: &AtomicBool,
    ) -> Result<RunExecutionReport, String>;
}

pub(crate) struct ProductionExecutor;

#[async_trait::async_trait]
impl Executor for ProductionExecutor {
    async fn execute(
        &self,
        db: &Database,
        run: &InboxAgentRun,
        ai: Option<&AiRunConfig>,
        owner: &str,
        now: i64,
        stopped: &AtomicBool,
    ) -> Result<RunExecutionReport, String> {
        let mut config = db
            .get_inbox_agent_config(run.agent_id)
            .map_err(|e| e.to_string())?;
        if run.account_id.is_some() {
            config.account_id = run.account_id.clone();
        }
        let batch = db
            .with_inbox_agent_candidates(&config, now)
            .map_err(|e| e.to_string())?;

        if run.agent_id == AgentId::StaleReadsDigest {
            return execute_digest(db, run, batch, ai, owner, now, stopped).await;
        }

        let mut scanned = 0i64;
        let mut proposed = 0i64;

        for det in batch.deterministic {
            if stopped.load(Ordering::SeqCst) {
                return Err("Execution interrupted".into());
            }
            scanned += 1;
            if db
                .save_inbox_agent_proposal(
                    run.agent_id,
                    &det.account_id,
                    &det.thread_id,
                    &det.thread_revision,
                    det.kind,
                    &det.headline,
                    &det.reason,
                    &det.payload,
                    &det.evidence,
                    now,
                )
                .map_err(|e| e.to_string())?
            {
                proposed += 1;
            }
        }

        if batch.ai_candidates.is_empty() {
            return Ok(RunExecutionReport { scanned, proposed });
        }

        let Some(ai_cfg) = ai.filter(|cfg| {
            !matches!(cfg.provider, AiProvider::None) && !cfg.model.trim().is_empty()
        }) else {
            return Err(
                "Configure an AI provider and model in Settings → AI Provider to scan emails."
                    .into(),
            );
        };
        let api_key = get_key_for(ai_cfg.provider, ai_cfg.custom_endpoint_id.as_deref())
            .map_err(|e| format!("Could not read AI API key: {e}"))?
            .filter(|k| !k.trim().is_empty())
            .ok_or_else(|| {
                "Save an AI API key in Settings → AI → Providers before running Inbox Assistants."
                    .to_string()
            })?;

        for candidate in &batch.ai_candidates {
            if stopped.load(Ordering::SeqCst) {
                return Err("Execution interrupted".into());
            }
            let step_now = chrono::Local::now().fixed_offset();
            let still_active = db
                .renew_inbox_agent_run_lease(&run.id, owner, step_now.timestamp())
                .map_err(|e| e.to_string())?;
            if !still_active {
                return Err("Run was paused or cancelled".into());
            }
            scanned += 1;
            match analyze_candidate(run.agent_id, candidate, ai_cfg, &api_key, step_now).await {
                Ok(Some(analyzed)) => {
                    let saved = db
                        .save_inbox_agent_proposal(
                            run.agent_id,
                            &candidate.account_id,
                            &candidate.thread_id,
                            &candidate.last_message_at,
                            analyzed.kind,
                            &analyzed.headline,
                            &analyzed.reason,
                            &analyzed.payload,
                            &analyzed.evidence,
                            step_now.timestamp(),
                        )
                        .map_err(|e| e.to_string())?;
                    if saved {
                        proposed += 1;
                    }
                }
                Ok(None) => {}
                Err(error) => {
                    log::warn!(
                        target: "inbox_assistants",
                        "assistant {} failed on thread {}: {error}",
                        run.agent_id.as_str(),
                        candidate.thread_id
                    );
                    if proposed == 0 && scanned == 1 {
                        return Err(error);
                    }
                }
            }
        }

        Ok(RunExecutionReport { scanned, proposed })
    }
}

/// Overlays a model-written gist and its verified source excerpt on a digest
/// item's deterministic preview.
fn apply_digest_gist(item: &mut DeterministicProposal, gist: &DigestGist) {
    item.payload.summary = Some(gist.gist.clone());
    item.payload.takeaways = Some(vec![gist.gist.clone()]);
    item.payload.deadline = gist.deadline.clone();
    item.payload.suggest_save_to_note = Some(gist.suggest_save_to_note);
    if let Some(first) = item.evidence.first_mut() {
        first.excerpt = Some(gist.excerpt.clone());
    }
}

/// The Stale Reads Digest always produces its items from local data (the
/// preview text as gist). When an AI provider is configured, batched requests
/// replace the gists they answer validly; a failed request or an omitted item
/// keeps the deterministic gist and never fails the run.
async fn execute_digest(
    db: &Database,
    run: &InboxAgentRun,
    batch: CandidateBatch,
    ai: Option<&AiRunConfig>,
    owner: &str,
    now: i64,
    stopped: &AtomicBool,
) -> Result<RunExecutionReport, String> {
    let mut items = batch.deterministic;
    let mut gists: std::collections::HashMap<String, DigestGist> = Default::default();

    let ai_cfg =
        ai.filter(|cfg| !matches!(cfg.provider, AiProvider::None) && !cfg.model.trim().is_empty());
    if let (Some(ai_cfg), false) = (ai_cfg, batch.ai_candidates.is_empty()) {
        match get_key_for(ai_cfg.provider, ai_cfg.custom_endpoint_id.as_deref()) {
            Ok(Some(api_key)) if !api_key.trim().is_empty() => {
                let current_date = DateTime::<Utc>::from_timestamp(now, 0)
                    .unwrap_or_else(Utc::now)
                    .format("%Y-%m-%d")
                    .to_string();
                let refs: Vec<_> = batch.ai_candidates.iter().collect();
                for chunk in refs.chunks(DIGEST_ITEMS_PER_REQUEST) {
                    if stopped.load(Ordering::SeqCst) {
                        return Err("Execution interrupted".into());
                    }
                    let still_active = db
                        .renew_inbox_agent_run_lease(&run.id, owner, Utc::now().timestamp())
                        .map_err(|e| e.to_string())?;
                    if !still_active {
                        return Err("Run was paused or cancelled".into());
                    }
                    match analyze_digest_chunk(chunk, ai_cfg, &api_key, &current_date).await {
                        Ok(found) => gists.extend(found),
                        Err(error) => log::warn!(
                            target: "inbox_assistants",
                            "stale reads digest gists failed, using preview text: {error}"
                        ),
                    }
                }
            }
            Ok(_) => log::warn!(
                target: "inbox_assistants",
                "stale reads digest has no AI API key saved, using preview text"
            ),
            Err(error) => log::warn!(
                target: "inbox_assistants",
                "stale reads digest could not read the AI API key, using preview text: {error}"
            ),
        }
    }

    let mut scanned = 0i64;
    let mut proposed = 0i64;
    for item in &mut items {
        if stopped.load(Ordering::SeqCst) {
            return Err("Execution interrupted".into());
        }
        scanned += 1;
        if let Some(gist) = gists.get(&item.thread_id) {
            apply_digest_gist(item, gist);
        }
        if db
            .save_inbox_agent_proposal(
                run.agent_id,
                &item.account_id,
                &item.thread_id,
                &item.thread_revision,
                item.kind,
                &item.headline,
                &item.reason,
                &item.payload,
                &item.evidence,
                now,
            )
            .map_err(|e| e.to_string())?
        {
            proposed += 1;
        }
    }
    Ok(RunExecutionReport { scanned, proposed })
}

#[derive(Clone)]
pub(crate) struct Runner {
    database: Arc<Database>,
    owner: String,
    stopped: Arc<AtomicBool>,
    wake: Arc<Notify>,
}

impl Runner {
    pub(crate) fn new(database: Arc<Database>) -> Self {
        Self {
            database,
            owner: uuid::Uuid::new_v4().to_string(),
            stopped: Arc::new(AtomicBool::new(false)),
            wake: Arc::new(Notify::new()),
        }
    }

    pub(crate) fn wake(&self) {
        self.wake.notify_one();
    }

    pub(crate) fn start(&self) {
        for _ in 0..CONCURRENT_JOBS {
            let worker = self.clone();
            tauri::async_runtime::spawn(async move {
                while !worker.stopped.load(Ordering::SeqCst) {
                    match worker
                        .tick(&ProductionExecutor, || Utc::now().timestamp())
                        .await
                    {
                        Ok(true) => continue,
                        Ok(false) => {}
                        Err(error) => log::warn!("Inbox assistant runner step error: {error}"),
                    }
                    tokio::select! {
                        _ = worker.wake.notified() => {},
                        _ = tokio::time::sleep(std::time::Duration::from_millis(POLL_MILLIS)) => {}
                    }
                }
            });
        }
    }

    pub(crate) fn request_stop(&self) {
        self.stopped.store(true, Ordering::SeqCst);
        self.wake.notify_waiters();
    }

    pub(crate) async fn shutdown(&self) -> Result<(), String> {
        self.request_stop();
        let db = self.database.clone();
        let owner = self.owner.clone();
        tokio::task::spawn_blocking(move || {
            db.release_inbox_agent_owner(&owner, Utc::now().timestamp())
        })
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())
    }

    pub(crate) async fn tick(
        &self,
        executor: &dyn Executor,
        clock: impl Fn() -> i64,
    ) -> Result<bool, String> {
        if self.stopped.load(Ordering::SeqCst) {
            return Ok(false);
        }
        let now = clock();
        let db = self.database.clone();
        tokio::task::spawn_blocking(move || db.enqueue_due_scheduled_inbox_agents(now))
            .await
            .map_err(|e| e.to_string())?
            .map_err(|e| e.to_string())?;

        let db = self.database.clone();
        let owner = self.owner.clone();
        let claimed = tokio::task::spawn_blocking(move || db.claim_inbox_agent_run(&owner, now))
            .await
            .map_err(|e| e.to_string())?
            .map_err(|e| e.to_string())?;

        let Some((run, ai)) = claimed else {
            return Ok(false);
        };

        if self.stopped.load(Ordering::SeqCst) {
            self.shutdown().await?;
            return Ok(false);
        }

        // Sum what this run asked of each model. The tap also forwards every
        // event, so the AI activity log and daily usage still count them.
        let totals: Arc<Mutex<BTreeMap<(String, String), InboxAgentRunUsage>>> = Arc::default();
        let tap_totals = Arc::clone(&totals);
        let tap: crate::ai::usage::UsageRecorder = Arc::new(move |event| {
            let mut totals = tap_totals.lock().unwrap_or_else(|e| e.into_inner());
            let provider = event.provider.id().to_string();
            let row = totals
                .entry((provider.clone(), event.model.clone()))
                .or_insert_with(|| InboxAgentRunUsage {
                    provider,
                    model: event.model.clone(),
                    ..Default::default()
                });
            row.requests += 1;
            row.input_tokens = row
                .input_tokens
                .saturating_add(i64::try_from(event.total_input_tokens()).unwrap_or(i64::MAX));
            row.output_tokens = row.output_tokens.saturating_add(event.output_tokens as i64);
            if let Some(cost) = event.cost_usd {
                row.reported_cost_requests += 1;
                row.reported_cost_usd += cost;
            }
        });
        let exec_result = crate::ai::with_usage_tap(
            tap,
            executor.execute(
                &self.database,
                &run,
                ai.as_ref(),
                &self.owner,
                now,
                &self.stopped,
            ),
        )
        .await;
        let usage: Vec<InboxAgentRunUsage> = totals
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .values()
            .cloned()
            .collect();

        let db = self.database.clone();
        let owner = self.owner.clone();
        let finish_now = clock();
        let run_id = run.id.clone();
        tokio::task::spawn_blocking(move || {
            db.finish_inbox_agent_run(&run_id, &owner, exec_result, &usage, finish_now)
        })
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())?;

        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agents::{AgentId, ProposalKind, ProposalPayload, RunState};
    use crate::models::MailProviderKind;

    struct MockExecutor;

    #[async_trait::async_trait]
    impl Executor for MockExecutor {
        async fn execute(
            &self,
            db: &Database,
            run: &InboxAgentRun,
            _ai: Option<&AiRunConfig>,
            _owner: &str,
            now: i64,
            _stopped: &AtomicBool,
        ) -> Result<RunExecutionReport, String> {
            db.save_inbox_agent_proposal(
                run.agent_id,
                "me@example.com",
                "t1",
                "2026-11-01T00:00:00Z",
                ProposalKind::ArchiveAsExpired,
                "Expired offer",
                "Expired Nov 5",
                &ProposalPayload {
                    expired_date: Some("2026-11-05".into()),
                    ..Default::default()
                },
                &[],
                now,
            )
            .unwrap();
            Ok(RunExecutionReport {
                scanned: 1,
                proposed: 1,
            })
        }
    }

    /// Makes the given AI requests, then succeeds or fails.
    struct UsageExecutor {
        events: Vec<(&'static str, u64, u64, u64, u64, Option<f64>)>,
        fail: bool,
    }

    #[async_trait::async_trait]
    impl Executor for UsageExecutor {
        async fn execute(
            &self,
            _db: &Database,
            _run: &InboxAgentRun,
            _ai: Option<&AiRunConfig>,
            _owner: &str,
            _now: i64,
            _stopped: &AtomicBool,
        ) -> Result<RunExecutionReport, String> {
            for (model, input, output, cache_read, cache_write, cost) in &self.events {
                crate::ai::usage::record_event(crate::ai::usage::UsageEvent {
                    provider: AiProvider::Custom,
                    model: model.to_string(),
                    input_tokens: *input,
                    output_tokens: *output,
                    cache_read_input_tokens: *cache_read,
                    cache_creation_input_tokens: *cache_write,
                    cost_usd: *cost,
                    purpose: None,
                });
            }
            if self.fail {
                Err("Provider timeout".into())
            } else {
                Ok(RunExecutionReport {
                    scanned: 2,
                    proposed: 0,
                })
            }
        }
    }

    fn run_with(executor: UsageExecutor) -> (Arc<Database>, super::super::InboxAgentConfig) {
        let db = Arc::new(Database::open_memory());
        db.enqueue_inbox_agent_run(AgentId::StaleReads, None, None, 1000)
            .unwrap();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let runner = Runner::new(db.clone());
        assert!(runtime.block_on(runner.tick(&executor, || 1001)).unwrap());
        let config = db.get_inbox_agent_config(AgentId::StaleReads).unwrap();
        (db, config)
    }

    #[test]
    fn a_run_stores_its_ai_usage_summed_per_model() {
        let (_db, config) = run_with(UsageExecutor {
            events: vec![
                ("model-a", 100, 10, 40, 10, Some(0.01)),
                ("model-b", 50, 5, 0, 0, None),
                ("model-a", 200, 20, 0, 0, Some(0.02)),
            ],
            fail: false,
        });
        let last = config.last_run.unwrap();
        assert!(last.usage_recorded);
        assert_eq!(last.usage.len(), 2);
        let a = &last.usage[0];
        assert_eq!(
            (
                a.model.as_str(),
                a.requests,
                a.input_tokens,
                a.output_tokens
            ),
            ("model-a", 2, 350, 30)
        );
        assert_eq!(a.reported_cost_requests, 2);
        assert!((a.reported_cost_usd - 0.03).abs() < 1e-9);
        let b = &last.usage[1];
        assert_eq!(
            (b.model.as_str(), b.requests, b.reported_cost_requests),
            ("model-b", 1, 0)
        );
        assert_eq!(config.recent_runs.len(), 1);
        assert_eq!(config.recent_runs[0].usage, last.usage);
    }

    #[test]
    fn a_failed_run_keeps_the_usage_it_incurred() {
        let (_db, config) = run_with(UsageExecutor {
            events: vec![("model-a", 10, 1, 0, 0, None)],
            fail: true,
        });
        let last = config.last_run.unwrap();
        assert_eq!(last.state, RunState::Failed);
        assert!(last.usage_recorded);
        assert_eq!(last.usage.len(), 1);
        assert_eq!(last.usage[0].requests, 1);
        // Projections only use completed runs.
        assert!(config.recent_runs.is_empty());
    }

    #[test]
    fn a_run_without_ai_requests_is_recorded_as_costing_nothing() {
        let (_db, config) = run_with(UsageExecutor {
            events: vec![],
            fail: false,
        });
        let last = config.last_run.unwrap();
        assert!(last.usage_recorded);
        assert!(last.usage.is_empty());
        assert_eq!(config.recent_runs.len(), 1);
        assert!(config.recent_runs[0].usage.is_empty());
    }

    #[tokio::test]
    async fn runner_claims_executes_and_completes_queued_runs() {
        let db = Arc::new(Database::open_memory());
        db.adopt_mail_account("me@example.com", MailProviderKind::Gmail)
            .unwrap();
        db.test_connection()
            .unwrap()
            .execute(
                "INSERT INTO threads(id, provider_thread_id, subject, snippet, participants_json, last_message_at, labels_json, account_id, last_received_at)
                 VALUES ('t1', 'pt1', 'Promo', 'Ends Nov 5', '[\"news@shop.example\"]', '2026-11-01T00:00:00Z', '[]', 'me@example.com', '2026-11-01T00:00:00Z')",
                [],
            )
            .unwrap();
        db.enqueue_inbox_agent_run(AgentId::ResolvedAndExpired, None, None, 1000)
            .unwrap();

        let runner = Runner::new(db.clone());
        let worked = runner.tick(&MockExecutor, || 1001).await.unwrap();
        assert!(worked);

        let snapshot = db.inbox_agents_snapshot_at(None, 1002).unwrap();
        assert!(snapshot.active_runs.is_empty());
        assert_eq!(snapshot.proposals.len(), 1);
        assert_eq!(snapshot.proposals[0].headline, "Expired offer");
        let cfg = snapshot
            .agents
            .iter()
            .find(|a| a.agent_id == AgentId::ResolvedAndExpired)
            .unwrap();
        let last_run = cfg.last_run.as_ref().unwrap();
        assert_eq!(last_run.state, RunState::Completed);
        assert_eq!(last_run.proposed, 1);
    }

    #[tokio::test]
    async fn sender_hygiene_runs_and_saves_proposals_without_an_ai_provider() {
        let db = Arc::new(Database::open_memory());
        db.adopt_mail_account("me@example.com", MailProviderKind::Gmail)
            .unwrap();
        let conn = db.test_connection().unwrap();
        for index in 0..3 {
            conn.execute(
                "INSERT INTO threads(id, provider_thread_id, subject, snippet, participants_json, last_message_at, labels_json, account_id, last_received_at, unread)
                 VALUES (?1, ?1, 'Deals', 'Sale', '[\"deals@shop.example\"]', '2026-11-01T00:00:00Z', '[\"INBOX\"]', 'me@example.com', '2026-11-01T00:00:00Z', 1)",
                [format!("h{index}")],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO messages(id, thread_id, sender, recipients_json, sent_at, body_html, body_text, unread)
                 VALUES (?1, ?2, 'deals@shop.example', '[\"me@example.com\"]', '2026-11-01T00:00:00Z', '', 'Sale', 1)",
                [format!("hm{index}"), format!("h{index}")],
            )
            .unwrap();
        }
        drop(conn);
        let now = chrono::DateTime::parse_from_rfc3339("2026-11-25T10:00:00Z")
            .unwrap()
            .timestamp();
        // No AI configuration is passed or saved.
        db.enqueue_inbox_agent_run(AgentId::SenderHygiene, None, None, now)
            .unwrap();
        let runner = Runner::new(db.clone());
        assert!(runner.tick(&ProductionExecutor, || now).await.unwrap());

        let snapshot = db.inbox_agents_snapshot_at(None, now).unwrap();
        assert_eq!(snapshot.proposals.len(), 1);
        assert_eq!(snapshot.proposals[0].kind, ProposalKind::SenderHygiene);
        let cfg = snapshot
            .agents
            .iter()
            .find(|a| a.agent_id == AgentId::SenderHygiene)
            .unwrap();
        let last_run = cfg.last_run.as_ref().unwrap();
        assert_eq!(last_run.state, RunState::Completed);
        assert_eq!(last_run.proposed, 1);
    }

    fn digest_db() -> Arc<Database> {
        let db = Arc::new(Database::open_memory());
        db.adopt_mail_account("me@example.com", MailProviderKind::Gmail)
            .unwrap();
        let conn = db.test_connection().unwrap();
        conn.execute("DELETE FROM threads WHERE id = 'welcome'", [])
            .unwrap();
        for (index, day) in ["01", "02"].iter().enumerate() {
            conn.execute(
                "INSERT INTO threads(id, provider_thread_id, subject, snippet, participants_json, last_message_at, labels_json, account_id, last_received_at, unread)
                 VALUES (?1, ?1, ?2, 'Preview text of the issue', '[\"news@letters.example\"]', ?3, '[\"INBOX\",\"CATEGORY_UPDATES\"]', 'me@example.com', ?3, 1)",
                rusqlite::params![format!("d{index}"), format!("Issue {index}"), format!("2026-11-{day}T00:00:00Z")],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO messages(id, thread_id, sender, recipients_json, sent_at, body_html, body_text, unread)
                 VALUES (?1, ?2, 'news@letters.example', '[\"me@example.com\"]', ?3, '', 'Body', 1)",
                rusqlite::params![format!("dm{index}"), format!("d{index}"), format!("2026-11-{day}T00:00:00Z")],
            )
            .unwrap();
        }
        drop(conn);
        db
    }

    #[tokio::test]
    async fn stale_reads_digest_runs_without_an_ai_provider_using_preview_text() {
        let db = digest_db();
        let now = chrono::DateTime::parse_from_rfc3339("2026-11-25T10:00:00Z")
            .unwrap()
            .timestamp();
        db.enqueue_inbox_agent_run(AgentId::StaleReadsDigest, None, None, now)
            .unwrap();
        let runner = Runner::new(db.clone());
        assert!(runner.tick(&ProductionExecutor, || now).await.unwrap());

        let snapshot = db.inbox_agents_snapshot_at(None, now).unwrap();
        assert_eq!(snapshot.proposals.len(), 2);
        for proposal in &snapshot.proposals {
            assert_eq!(proposal.kind, ProposalKind::DigestItem);
            assert_eq!(
                proposal.payload.summary.as_deref(),
                Some("Preview text of the issue")
            );
            assert_eq!(proposal.payload.suggest_save_to_note, Some(false));
        }
        let cfg = snapshot
            .agents
            .iter()
            .find(|a| a.agent_id == AgentId::StaleReadsDigest)
            .unwrap();
        let last_run = cfg.last_run.as_ref().unwrap();
        assert_eq!(last_run.state, RunState::Completed);
        assert_eq!(last_run.proposed, 2);
    }

    #[test]
    fn model_gists_replace_the_deterministic_gist_on_a_digest_item() {
        let db = digest_db();
        let cfg = db
            .get_inbox_agent_config(AgentId::StaleReadsDigest)
            .unwrap();
        let now = chrono::DateTime::parse_from_rfc3339("2026-11-25T10:00:00Z")
            .unwrap()
            .timestamp();
        let mut batch = db.with_inbox_agent_candidates(&cfg, now).unwrap();
        let mut item = batch.deterministic.remove(0);
        apply_digest_gist(
            &mut item,
            &DigestGist {
                gist: "Model gist.".into(),
                suggest_save_to_note: true,
                deadline: Some("Dec 1".into()),
                excerpt: "Preview text".into(),
            },
        );
        assert_eq!(item.payload.summary.as_deref(), Some("Model gist."));
        assert_eq!(
            item.payload.takeaways.as_deref(),
            Some(["Model gist.".to_string()].as_slice())
        );
        assert_eq!(item.payload.deadline.as_deref(), Some("Dec 1"));
        assert_eq!(item.payload.suggest_save_to_note, Some(true));
        assert_eq!(
            item.evidence.first().and_then(|e| e.excerpt.as_deref()),
            Some("Preview text")
        );
    }
}
