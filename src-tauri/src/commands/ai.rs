//! AI features: summaries, analysis, thread chat, briefs, and reply help.

use std::collections::HashSet;

use crate::models::{
    ActionAnalysis, ActionProposal, AiActivity, AiUsageDay, ChatAttachmentRef,
    ChatAttachmentSource, ChatSource, OpenPromise, ReplyAssistContext, ReplyAssistResult,
    SummaryResult, ThreadBriefResult, ThreadChatReply, ThreadChatRequest, ThreadTask,
};
use chrono::Utc;
use tauri::State;

use super::attachments::load_attachment;
use crate::{ai, attachment_text, db, pdf_worker};
use crate::{database_result, run_database_task, AppError, AppResult, AppState};

/// Shared command input. Connection testing permits an omitted model, while
/// email note drafting and note layout require an explicit reasoning choice.
#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct AiInvocationConfig<Model = String, Reasoning = Option<ai::Reasoning>> {
    pub(crate) provider: ai::AiProvider,
    pub(crate) model: Model,
    pub(crate) endpoint: Option<String>,
    pub(crate) custom_endpoint_id: Option<String>,
    pub(crate) reasoning: Reasoning,
    pub(crate) control: Option<ai::requests::RequestControl>,
}

impl<Model, Reasoning> AiInvocationConfig<Model, Reasoning> {
    pub(crate) fn required_api_key(&self) -> AppResult<String> {
        ai::get_key_for(self.provider, self.custom_endpoint_id.as_deref())?
            .ok_or_else(|| AppError::message("No AI API key configured"))
    }
}

#[tauri::command]
pub(crate) fn ai_api_key_configured(
    provider: Option<ai::AiProvider>,
    custom_endpoint_id: Option<String>,
) -> AppResult<bool> {
    match provider {
        Some(provider) => ai::configured_for(provider, custom_endpoint_id.as_deref()),
        None => ai::configured(),
    }
    .map_err(AppError::from)
}

#[tauri::command]
pub(crate) fn set_ai_api_key(
    key: String,
    provider: Option<ai::AiProvider>,
    custom_endpoint_id: Option<String>,
) -> AppResult<()> {
    match provider {
        Some(provider) => ai::set_for(provider, custom_endpoint_id.as_deref(), &key),
        None => ai::set(&key),
    }
    .map_err(AppError::from)
}

#[tauri::command]
pub(crate) async fn ai_migrate_legacy_api_key(
    provider: ai::AiProvider,
    custom_endpoint_id: Option<String>,
) -> AppResult<bool> {
    tokio::task::spawn_blocking(move || {
        ai::migrate_legacy_key(provider, custom_endpoint_id.as_deref())
    })
    .await
    .map_err(|error| AppError::from(error.to_string()))?
    .map_err(AppError::from)
}

#[tauri::command]
pub(crate) async fn ai_configured_providers(
    custom_endpoint_ids: Option<Vec<String>>,
) -> AppResult<Vec<String>> {
    tokio::task::spawn_blocking(move || -> Result<Vec<String>, String> {
        let mut found = Vec::new();
        for provider in [
            ai::AiProvider::OpenAi,
            ai::AiProvider::Anthropic,
            ai::AiProvider::OpenRouter,
            ai::AiProvider::Fireworks,
            ai::AiProvider::Straitly,
        ] {
            if ai::configured_for(provider, None)? {
                found.push(provider.id().to_string());
            }
        }
        if ai::configured_for(ai::AiProvider::Custom, None)? {
            found.push("custom".to_string());
        }
        if let Some(ids) = custom_endpoint_ids {
            for id in ids {
                if ai::configured_for(ai::AiProvider::Custom, Some(&id))? {
                    found.push(format!("custom:{id}"));
                }
            }
        }
        Ok(found)
    })
    .await
    .map_err(|error| AppError::from(error.to_string()))?
    .map_err(AppError::from)
}

#[tauri::command]
pub(crate) async fn ai_test_connection(
    config: AiInvocationConfig<Option<String>>,
) -> AppResult<()> {
    let api_key = config.required_api_key()?;
    let mut purpose = ai::RequestPurpose::new("connection");
    purpose.control = config.control;
    ai::with_purpose(
        purpose,
        ai::test_provider_connection(
            config.provider,
            config.model.as_deref(),
            config.endpoint.as_deref(),
            &api_key,
        ),
    )
    .await
    .map_err(AppError::from)
}

#[tauri::command]
pub(crate) async fn ai_list_models(
    provider: ai::AiProvider,
    endpoint: Option<String>,
    custom_endpoint_id: Option<String>,
) -> AppResult<Vec<ai::ModelInfo>> {
    // `list_models` decides per provider whether the key is sent: never to
    // OpenRouter or Straitly, whose catalogs are public, required by the other
    // built-ins, and best-effort for a custom endpoint. A missing key is passed
    // through rather than rejected here.
    let api_key = ai::get_key_for(provider, custom_endpoint_id.as_deref())?;
    let models = ai::list_models(provider, endpoint.as_deref(), api_key.as_deref())
        .await
        .map_err(AppError::from)?;
    // Persist the catalog prices this list carried so request reservations
    // resolve them natively; a storage failure never fails the listing.
    let prices = models
        .iter()
        .filter_map(|model| {
            model.price.map(|price| {
                (
                    ai::requests::price_key(
                        provider.id(),
                        custom_endpoint_id.as_deref(),
                        &model.id,
                    ),
                    ai::requests::ModelPrice {
                        input_per_million: price.input_per_million,
                        output_per_million: price.output_per_million,
                        cache_read_per_million: price.cache_read_per_million,
                        cache_write_per_million: price.cache_write_per_million,
                    },
                )
            })
        })
        .collect();
    if let Err(error) = ai::requests::RUNTIME.set_catalog_prices(
        provider.id(),
        custom_endpoint_id.as_deref(),
        prices,
    ) {
        log::warn!(target: "ai_provider", "could not store catalog prices: {error}");
    }
    Ok(models)
}

/// The native user and catalog price tables, for the settings price editors.
#[tauri::command(async)]
pub(crate) fn ai_model_prices_snapshot() -> AppResult<ai::requests::AiModelPricesSnapshot> {
    ai::requests::RUNTIME
        .prices_snapshot()
        .map_err(AppError::from)
}

/// Saves (or with `price: null`, clears) the user's own price for one model.
/// Returns the updated price tables.
#[tauri::command]
pub(crate) async fn set_ai_model_price(
    provider: ai::AiProvider,
    custom_endpoint_id: Option<String>,
    model: String,
    price: Option<ai::requests::ModelPrice>,
) -> AppResult<ai::requests::AiModelPricesSnapshot> {
    tokio::task::spawn_blocking(move || {
        ai::requests::RUNTIME
            .set_user_price(provider.id(), custom_endpoint_id.as_deref(), &model, price)
            .and_then(|()| ai::requests::RUNTIME.prices_snapshot())
    })
    .await
    .map_err(|error| AppError::message(error.to_string()))?
    .map_err(AppError::from)
}

/// Replaces one provider slot's catalog prices (keyed by price key) with a
/// fresh listing. Returns the updated price tables.
#[tauri::command]
pub(crate) async fn set_ai_catalog_prices(
    provider: ai::AiProvider,
    custom_endpoint_id: Option<String>,
    prices: std::collections::HashMap<String, ai::requests::ModelPrice>,
) -> AppResult<ai::requests::AiModelPricesSnapshot> {
    tokio::task::spawn_blocking(move || {
        ai::requests::RUNTIME
            .set_catalog_prices(provider.id(), custom_endpoint_id.as_deref(), prices)
            .and_then(|()| ai::requests::RUNTIME.prices_snapshot())
    })
    .await
    .map_err(|error| AppError::message(error.to_string()))?
    .map_err(AppError::from)
}

/// Imports price entries a legacy webview store still holds, without
/// clobbering native entries. Returns the updated price tables.
#[tauri::command]
pub(crate) async fn sync_ai_model_prices(
    user_prices: std::collections::HashMap<String, ai::requests::ModelPrice>,
    catalog_prices: std::collections::HashMap<String, ai::requests::ModelPrice>,
) -> AppResult<ai::requests::AiModelPricesSnapshot> {
    tokio::task::spawn_blocking(move || {
        ai::requests::RUNTIME
            .sync_prices(user_prices, catalog_prices)
            .and_then(|()| ai::requests::RUNTIME.prices_snapshot())
    })
    .await
    .map_err(|error| AppError::message(error.to_string()))?
    .map_err(AppError::from)
}

#[tauri::command]
pub(crate) async fn ai_summarize_thread(
    thread_id: String,
    config: AiInvocationConfig,
    state: State<'_, AppState>,
) -> AppResult<SummaryResult> {
    let api_key = config.required_api_key()?;
    let detail = thread_detail(&state, &thread_id).await?;
    let revision = detail.thread.last_message_at.clone();
    let database = state.database.clone();
    let account_id = detail.thread.account_id.clone();
    let summary_revision = detail.thread.summary_revision.clone();
    let summary_focus_from = detail.thread.summary_focus_from.clone();
    let last_message_at = detail.thread.last_message_at.clone();
    let times_senders: Vec<(String, String)> = detail
        .messages
        .iter()
        .map(|message| (message.sent_at.clone(), message.sender.clone()))
        .collect();
    let thread_id_for_focus = thread_id.clone();
    let focus_from = run_database_task(move || -> AppResult<_> {
        let user_addresses = account_addresses(&database, &account_id)?;
        let focus_from = brief_focus(
            &database,
            &thread_id_for_focus,
            summary_revision.as_deref(),
            summary_focus_from.as_deref(),
            &last_message_at,
            &times_senders,
            &user_addresses,
        )?;
        Ok(focus_from)
    })
    .await?;
    let mut purpose = ai::RequestPurpose::about(
        "summary",
        &detail.thread.subject,
        Some(ai::sent_message_count(detail.messages.len())),
    );
    purpose.control = config.control;
    purpose.scope = ai::manifest::SourceScope {
        account_ids: vec![detail.thread.account_id.clone()],
        record_id: Some(thread_id.clone()),
        revision: Some(revision.clone()),
    };
    let request = ai::SummarizeRequest {
        provider: config.provider,
        model: config.model,
        endpoint: config.endpoint,
        reasoning: config.reasoning.unwrap_or_default(),
        subject: detail.thread.subject,
        messages: detail
            .messages
            .into_iter()
            .map(|message| ai::ThreadMessageInput {
                id: message.id,
                sender: message.sender,
                sent_at: message.sent_at,
                body_text: message.body_text,
            })
            .collect(),
        focus_from: focus_from.clone(),
    };
    let (summary, provenance) =
        ai::with_purpose_recorded(purpose, ai::summarize(request, &api_key)).await?;
    let database = state.database.clone();
    run_database_task(move || {
        save_thread_summary(
            &database,
            &thread_id,
            summary,
            &revision,
            focus_from.as_deref(),
            provenance.as_ref(),
            Vec::new(),
        )
    })
    .await
}

/// The account's own sending addresses, bounded for a prompt.
fn account_addresses(database: &crate::db::Database, account_id: &str) -> AppResult<Vec<String>> {
    Ok(database
        .account_sending_identities(account_id)?
        .into_iter()
        .take(ai::MAX_PROMPT_USER_ADDRESSES)
        .map(|identity| identity.address)
        .collect())
}

/// The names the user goes by in this thread's account, so a brief can tell
/// when a message names the reader; see `ai::user_names`.
fn account_names(
    database: &crate::db::Database,
    account_id: &str,
    senders: &[String],
    user_addresses: &[String],
) -> AppResult<Vec<String>> {
    let account = database.get_account(account_id)?;
    let identities = database.account_sending_identities(account_id)?;
    let known = account
        .iter()
        .filter_map(|account| account.display_name.as_deref())
        .chain(
            identities
                .iter()
                .filter_map(|identity| identity.display_name.as_deref()),
        );
    Ok(ai::user_names(
        known,
        senders.iter().map(String::as_str),
        user_addresses,
    ))
}

/// Where the messages a brief, summary, or suggestions should focus on
/// start; see `ai::brief_focus_start`.
fn brief_focus(
    database: &crate::db::Database,
    thread_id: &str,
    summary_revision: Option<&str>,
    summary_focus_from: Option<&str>,
    last_message_at: &str,
    message_times_senders: &[(String, String)],
    user_addresses: &[String],
) -> AppResult<Option<String>> {
    let analysis = database.thread_analysis_coverage(thread_id)?;
    let mut prior = Vec::new();
    if let Some(revision) = summary_revision {
        prior.push(ai::PriorCoverage {
            revision,
            focus_from: summary_focus_from,
        });
    }
    if let Some((revision, focus_from)) = &analysis {
        prior.push(ai::PriorCoverage {
            revision,
            focus_from: focus_from.as_deref(),
        });
    }
    let messages: Vec<(&str, &str)> = message_times_senders
        .iter()
        .map(|(sent_at, sender)| (sent_at.as_str(), sender.as_str()))
        .collect();
    Ok(ai::brief_focus_start(
        &messages,
        user_addresses,
        last_message_at,
        &prior,
    ))
}

/// Saves a summary written from the thread as of `revision`. When a request
/// for a newer revision already saved its summary, that one stays and is
/// returned instead, so the caller shows what is stored.
fn save_thread_summary(
    database: &crate::db::Database,
    thread_id: &str,
    summary: String,
    revision: &str,
    focus_from: Option<&str>,
    provenance: Option<&ai::requests::RequestRecord>,
    evidence: Vec<crate::models::BriefEvidence>,
) -> AppResult<SummaryResult> {
    let generated_at = Utc::now().to_rfc3339();
    if !database.set_thread_summary_with_provenance(
        thread_id,
        &summary,
        &generated_at,
        revision,
        focus_from,
        provenance,
        &evidence,
    )? {
        if let Ok(detail) = database.get_thread(thread_id) {
            let thread = detail.thread;
            if let (Some(summary), Some(generated_at), Some(revision)) = (
                thread.summary,
                thread.summary_generated_at,
                thread.summary_revision,
            ) {
                return Ok(SummaryResult {
                    summary,
                    generated_at,
                    revision,
                    focus_from: thread.summary_focus_from,
                    evidence: thread.summary_evidence,
                });
            }
        }
    }
    Ok(SummaryResult {
        summary,
        generated_at,
        revision: revision.to_string(),
        focus_from: focus_from.map(str::to_string),
        evidence,
    })
}

/// Validates the timezone and loads the bounded analysis input shared by
/// thread analysis and the combined brief. Returns the thread's current
/// revision (its newest message time), which keys saved suggestions.
struct ThreadAnalysisRequest {
    revision: String,
    account_id: String,
    request: ai::AnalyzeRequest,
}

async fn thread_analysis_request(
    thread_id: &str,
    user_time_zone: String,
    config: &AiInvocationConfig,
    state: &AppState,
) -> AppResult<ThreadAnalysisRequest> {
    if user_time_zone.parse::<chrono_tz::Tz>().is_err() {
        return Err(format!("Unknown IANA timezone: {user_time_zone}").into());
    }
    if user_time_zone.chars().count() > 100 {
        return Err("Timezone value is too long".into());
    }
    let database = state.database.clone();
    let database_thread_id = thread_id.to_string();
    let detail = run_database_task(move || database.get_thread(&database_thread_id)).await?;
    let revision = detail.thread.last_message_at.clone();
    let database = state.database.clone();
    let goal_account = detail.thread.account_id.clone();
    let goals = run_database_task(move || database.list_goals(Some(&goal_account)))
        .await?
        .into_iter()
        .filter(|goal| goal.status == "active")
        .take(ai::MAX_PROMPT_GOALS)
        .map(|goal| ai::GoalPromptInput {
            id: goal.id,
            title: goal.title,
            horizon: goal.horizon,
            period: goal.period,
        })
        .collect();
    let database = state.database.clone();
    let account_id = detail.thread.account_id.clone();
    let summary_revision = detail.thread.summary_revision.clone();
    let summary_focus_from = detail.thread.summary_focus_from.clone();
    let last_message_at = detail.thread.last_message_at.clone();
    let times_senders: Vec<(String, String)> = detail
        .messages
        .iter()
        .map(|message| (message.sent_at.clone(), message.sender.clone()))
        .collect();
    let thread_id_owned = thread_id.to_string();
    let (user_addresses, focus_from, user_names) = run_database_task(move || -> AppResult<_> {
        let user_addresses = account_addresses(&database, &account_id)?;
        let focus_from = brief_focus(
            &database,
            &thread_id_owned,
            summary_revision.as_deref(),
            summary_focus_from.as_deref(),
            &last_message_at,
            &times_senders,
            &user_addresses,
        )?;
        let senders: Vec<String> = times_senders
            .iter()
            .map(|(_, sender)| sender.clone())
            .collect();
        let user_names = account_names(&database, &account_id, &senders, &user_addresses)?;
        Ok((user_addresses, focus_from, user_names))
    })
    .await?;
    let request = ai::AnalyzeRequest {
        provider: config.provider,
        model: config.model.clone(),
        endpoint: config.endpoint.clone(),
        subject: detail.thread.subject,
        messages: detail
            .messages
            .into_iter()
            .map(|message| ai::ActionMessageInput {
                id: message.id,
                sender: message.sender,
                recipients: message.recipients,
                sent_at: message.sent_at,
                body_text: message.body_text,
            })
            .collect(),
        current_time: Utc::now().to_rfc3339(),
        user_time_zone,
        user_addresses,
        user_names,
        goals,
        focus_from,
    };
    Ok(ThreadAnalysisRequest {
        revision,
        account_id: detail.thread.account_id,
        request,
    })
}

/// Saves the suggestions for `revision`, replacing any saved for an older
/// one, and returns the suggestions now saved for the thread. Suggestions
/// already saved for a newer revision are kept. `replace_same_revision` is
/// false for a cache fill: a concurrent request for the same revision has
/// already saved its result, possibly with suggestions the user has since
/// handled, and that saved set is returned instead.
fn cache_thread_analysis(
    database: &crate::db::Database,
    thread_id: &str,
    revision: &str,
    analysis: ActionAnalysis,
    replace_same_revision: bool,
    focus_from: Option<&str>,
    provenance: Option<&ai::requests::RequestRecord>,
) -> AppResult<ActionAnalysis> {
    let messages = database.get_thread(thread_id)?.messages;
    let tasks = database.list_tasks_for_thread(thread_id)?;
    let analysis = without_tracked_tasks(without_invitation_meetings(analysis, &messages), &tasks);
    let saved = database_result(database.save_thread_analysis_with_provenance(
        thread_id,
        revision,
        &analysis,
        &Utc::now().to_rfc3339(),
        replace_same_revision,
        focus_from,
        provenance,
    ))?;
    if saved {
        return Ok(analysis);
    }
    let saved = database
        .thread_analysis(thread_id, revision)?
        .unwrap_or(analysis);
    Ok(without_tracked_tasks(
        without_invitation_meetings(saved, &messages),
        &tasks,
    ))
}

fn without_tracked_tasks(mut analysis: ActionAnalysis, tasks: &[ThreadTask]) -> ActionAnalysis {
    let normalized = |title: &str| {
        title
            .trim_end_matches(['.', '!', '?'])
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .to_lowercase()
    };
    analysis.proposals.retain(|proposal| {
        let crate::models::ActionProposal::Task(proposal) = proposal else {
            return true;
        };
        let title = normalized(proposal.title.trim());
        !tasks.iter().any(|task| {
            task.kind == proposal.kind
                && task.source_message_id.as_deref() == Some(&proposal.evidence.source_message_id)
                && normalized(task.title.trim()) == title
        })
    });
    analysis
}

/// A calendar invitation already defines its event. This applies to fresh
/// briefs, saved analyses from older builds, and chat, independently of what
/// the model calls the event. Tasks and meetings from other messages remain.
fn without_invitation_meetings(
    mut analysis: ActionAnalysis,
    messages: &[crate::models::Message],
) -> ActionAnalysis {
    let invitations: HashSet<&str> = messages
        .iter()
        .filter(|message| {
            message.attachments.iter().any(|attachment| {
                attachment
                    .mime_type
                    .split(';')
                    .next()
                    .unwrap_or("")
                    .trim()
                    .eq_ignore_ascii_case("text/calendar")
                    || attachment.filename.to_ascii_lowercase().ends_with(".ics")
            })
        })
        .map(|message| message.id.as_str())
        .collect();
    analysis.proposals.retain(|proposal| match proposal {
        ActionProposal::Meeting(meeting) => {
            !invitations.contains(meeting.evidence.source_message_id.as_str())
        }
        ActionProposal::Task(_) => true,
    });
    analysis
}

async fn thread_detail(
    state: &State<'_, AppState>,
    thread_id: &str,
) -> AppResult<crate::models::ThreadDetail> {
    let database = state.database.clone();
    let thread_id = thread_id.to_owned();
    run_database_task(move || database.get_thread(&thread_id)).await
}

#[tauri::command]
pub(crate) async fn ai_analyze_thread(
    thread_id: String,
    user_time_zone: String,
    config: AiInvocationConfig,
    state: State<'_, AppState>,
) -> AppResult<ActionAnalysis> {
    let ThreadAnalysisRequest {
        revision, request, ..
    } = thread_analysis_request(&thread_id, user_time_zone, &config, &state).await?;
    let database = state.database.clone();
    let (lookup_id, lookup_revision) = (thread_id.clone(), revision.clone());
    let saved = run_database_task(move || {
        let Some(saved) = database.thread_analysis(&lookup_id, &lookup_revision)? else {
            return Ok(None);
        };
        let detail = database.get_thread(&lookup_id)?;
        let tasks = database.list_tasks_for_thread(&lookup_id)?;
        Ok::<_, crate::db::DatabaseError>(Some((saved, detail, tasks)))
    })
    .await?;
    if let Some((saved, detail, tasks)) = saved {
        return Ok(without_tracked_tasks(
            without_invitation_meetings(saved, &detail.messages),
            &tasks,
        ));
    }
    let api_key = config.required_api_key()?;
    let (provider, model) = (config.provider, config.model.as_str());
    log::info!(
        target: "ai_analyze_thread",
        "starting analysis for thread {thread_id} with provider {provider:?} model {model}"
    );
    let focus_from = request.focus_from.clone();
    let mut purpose = ai::RequestPurpose::about(
        "suggestions",
        &request.subject,
        Some(ai::sent_message_count(request.messages.len())),
    );
    purpose.control = config.control;
    purpose.scope = ai::manifest::SourceScope {
        account_ids: vec![thread_detail(&state, &thread_id).await?.thread.account_id],
        record_id: Some(thread_id.clone()),
        revision: Some(revision.clone()),
    };
    let (analysis, provenance) = match ai::diagnostics::with_request(
        "suggestions",
        &thread_id,
        provider,
        model,
        ai::with_purpose_recorded(purpose, ai::analyze(request, &api_key)),
    )
    .await
    {
        Ok(analysis) => analysis,
        Err(error) => {
            log::error!(target: "ai_analyze_thread", "analysis failed for thread {thread_id}: {error}");
            return Err(error.into());
        }
    };
    log::info!(
        target: "ai_analyze_thread",
        "analysis succeeded for thread {thread_id} with {} proposal(s), {} withheld",
        analysis.proposals.len(),
        analysis.hidden_count
    );
    let database = state.database.clone();
    run_database_task(move || {
        cache_thread_analysis(
            &database,
            &thread_id,
            &revision,
            analysis,
            false,
            focus_from.as_deref(),
            provenance.as_ref(),
        )
    })
    .await
}

/// Drops a handled suggestion from the thread's saved suggestions for
/// `revision` (the thread's newest message time when it was shown).
#[tauri::command]
pub(crate) async fn remove_thread_suggestion(
    thread_id: String,
    revision: String,
    proposal: ActionProposal,
    state: State<'_, AppState>,
) -> AppResult<bool> {
    let database = state.database.clone();
    run_database_task(move || database.remove_thread_suggestion(&thread_id, &revision, &proposal))
        .await
}

/// One line per open task for chat context: its title and due value.
fn chat_task_line(task: &ThreadTask) -> String {
    match &task.due_value {
        Some(due) => format!("{} (due {due})", task.title),
        None => task.title.clone(),
    }
}

/// The attachments a question shares, once each, after checking each belongs
/// to a message in the open conversation.
fn chat_attachment_refs(
    requested: &[ChatAttachmentRef],
    thread_message_ids: &[&str],
) -> AppResult<Vec<ChatAttachmentRef>> {
    let mut unique: Vec<ChatAttachmentRef> = Vec::new();
    for reference in requested {
        if !unique.contains(reference) {
            unique.push(reference.clone());
        }
    }
    if unique.len() > attachment_text::MAX_CHAT_ATTACHMENTS {
        return Err(format!(
            "Share up to {} attachments at a time",
            attachment_text::MAX_CHAT_ATTACHMENTS
        )
        .into());
    }
    if unique
        .iter()
        .any(|reference| !thread_message_ids.contains(&reference.message_id.as_str()))
    {
        return Err("That attachment isn't in this conversation".into());
    }
    Ok(unique)
}

/// Extracts an attachment's text off the async runtime, failing if the
/// parser runs past the timeout or panics on a hostile file. PDFs are parsed
/// by `pdf_command` (a killable worker process on desktop).
async fn extract_chat_attachment(
    filename: &str,
    mime_type: &str,
    bytes: Vec<u8>,
    timeout: std::time::Duration,
    pdf_command: &pdf_worker::WorkerCommand,
) -> AppResult<attachment_text::ExtractedText> {
    let kind = attachment_text::kind_for(filename, mime_type).ok_or_else(|| {
        format!("Thread Chat can't read {filename}; it reads text, PDF, Word, Excel, and PowerPoint files")
    })?;
    crate::services::extract_attachment_text(kind, filename, bytes, timeout, pdf_command)
        .await
        .map_err(Into::into)
}

/// Loads and extracts the shared attachments, reusing recent extractions.
async fn chat_attachments(
    references: Vec<ChatAttachmentRef>,
    state: &AppState,
) -> AppResult<(Vec<ChatAttachmentSource>, Vec<ai::ChatAttachmentInput>)> {
    let mut sources = Vec::new();
    let mut inputs = Vec::new();
    let pdf_command = pdf_worker::WorkerCommand::current_exe()
        .map_err(|_| "Thread Chat couldn't start its document reader")?;
    for reference in references {
        // A file that already failed or timed out is not run again.
        if let Some(error) = state
            .attachment_text
            .failure(&reference.message_id, &reference.attachment_id)
        {
            return Err(error.into());
        }
        let (filename, mime_type, extracted) = match state
            .attachment_text
            .get(&reference.message_id, &reference.attachment_id)
        {
            Some(cached) => cached,
            None => {
                let (filename, mime_type, bytes) =
                    load_attachment(&reference.message_id, &reference.attachment_id, state).await?;
                let text = match extract_chat_attachment(
                    &filename,
                    &mime_type,
                    bytes,
                    attachment_text::ATTACHMENT_EXTRACT_TIMEOUT,
                    &pdf_command,
                )
                .await
                {
                    Ok(text) => text,
                    Err(error) => {
                        state.attachment_text.insert_failure(
                            &reference.message_id,
                            &reference.attachment_id,
                            error.to_string(),
                        );
                        return Err(error);
                    }
                };
                let entry = (filename, mime_type, text);
                state.attachment_text.insert(
                    &reference.message_id,
                    &reference.attachment_id,
                    entry.clone(),
                );
                entry
            }
        };
        sources.push(ChatAttachmentSource {
            message_id: reference.message_id.clone(),
            attachment_id: reference.attachment_id,
            filename: filename.clone(),
            truncated: extracted.truncated,
        });
        inputs.push(ai::ChatAttachmentInput {
            message_id: reference.message_id,
            filename,
            mime_type,
            text: extracted.text,
            truncated: extracted.truncated,
        });
    }
    Ok((sources, inputs))
}

#[cfg(test)]
mod chat_attachment_tests {
    use super::*;
    use std::time::Duration;

    fn reference(message_id: &str, attachment_id: &str) -> ChatAttachmentRef {
        ChatAttachmentRef {
            message_id: message_id.into(),
            attachment_id: attachment_id.into(),
        }
    }

    #[test]
    fn shares_each_attachment_once_and_only_from_the_open_conversation() {
        let ids = ["m1", "m2"];
        let shared = chat_attachment_refs(
            &[
                reference("m1", "a"),
                reference("m2", "b"),
                reference("m1", "a"),
            ],
            &ids,
        )
        .unwrap();
        assert_eq!(shared, vec![reference("m1", "a"), reference("m2", "b")]);
        assert_eq!(
            chat_attachment_refs(&[reference("m1", "a"), reference("elsewhere", "a")], &ids)
                .unwrap_err()
                .to_string(),
            "That attachment isn't in this conversation"
        );
        assert!(chat_attachment_refs(&[], &ids).unwrap().is_empty());
    }

    #[test]
    fn limits_how_many_attachments_one_question_shares() {
        let ids = ["m1"];
        let refs: Vec<ChatAttachmentRef> = (0..=attachment_text::MAX_CHAT_ATTACHMENTS)
            .map(|index| reference("m1", &index.to_string()))
            .collect();
        assert_eq!(
            chat_attachment_refs(&refs[..attachment_text::MAX_CHAT_ATTACHMENTS - 1], &ids)
                .unwrap()
                .len(),
            attachment_text::MAX_CHAT_ATTACHMENTS - 1
        );
        assert_eq!(
            chat_attachment_refs(&refs[..attachment_text::MAX_CHAT_ATTACHMENTS], &ids)
                .unwrap()
                .len(),
            attachment_text::MAX_CHAT_ATTACHMENTS
        );
        assert_eq!(
            chat_attachment_refs(&refs, &ids).unwrap_err().to_string(),
            format!(
                "Share up to {} attachments at a time",
                attachment_text::MAX_CHAT_ATTACHMENTS
            )
        );
    }

    #[tokio::test]
    async fn names_the_file_when_it_cannot_be_read() {
        let text = extract_chat_attachment(
            "notes.txt",
            "text/plain",
            b"Ship Friday".to_vec(),
            Duration::from_secs(5),
            &pdf_worker::WorkerCommand::current_exe().unwrap(),
        )
        .await
        .unwrap();
        assert_eq!(text.text, "Ship Friday");
        assert_eq!(
            extract_chat_attachment("photo.jpg", "image/jpeg", vec![1, 2, 3], Duration::from_secs(5), &pdf_worker::WorkerCommand::current_exe().unwrap()).await.unwrap_err().to_string(),
            "Thread Chat can't read photo.jpg; it reads text, PDF, Word, Excel, and PowerPoint files"
        );
        assert_eq!(
            extract_chat_attachment(
                "contract.docx",
                "",
                b"not a zip".to_vec(),
                Duration::from_secs(5),
                &pdf_worker::WorkerCommand::current_exe().unwrap()
            )
            .await
            .unwrap_err()
            .to_string(),
            "Couldn't read contract.docx: it isn't a readable Office file"
        );
    }

    #[tokio::test]
    async fn a_parser_that_hangs_or_panics_fails_only_the_question() {
        let slow = crate::services::run_attachment_extraction(
            "slow.pdf",
            Duration::from_millis(10),
            || {
                std::thread::sleep(Duration::from_millis(300));
                Ok(attachment_text::ExtractedText {
                    text: "late".into(),
                    truncated: false,
                })
            },
        )
        .await;
        assert_eq!(
            slow.unwrap_err().to_string(),
            "Couldn't read slow.pdf: it took too long to read"
        );

        let panicked =
            crate::services::run_attachment_extraction("bad.pdf", Duration::from_secs(5), || {
                panic!("hostile file")
            })
            .await;
        assert_eq!(
            panicked.unwrap_err().to_string(),
            "Couldn't read bad.pdf: it isn't a readable file"
        );
    }

    /// A stand-in worker: `/bin/sh -c script`, run like the real worker.
    #[cfg(unix)]
    fn shell_worker(script: &str) -> pdf_worker::WorkerCommand {
        pdf_worker::WorkerCommand {
            program: "/bin/sh".into(),
            args: vec!["-c".into(), script.into()],
            env: Vec::new(),
        }
    }

    #[cfg(unix)]
    async fn read_pdf(
        script: &str,
        timeout: Duration,
    ) -> Result<attachment_text::ExtractedText, String> {
        extract_chat_attachment(
            "a.pdf",
            "",
            b"%PDF-1.4".to_vec(),
            timeout,
            &shell_worker(script),
        )
        .await
        .map_err(|error| error.to_string())
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn pdfs_are_read_from_the_worker_with_the_same_messages() {
        // One page "Hello" as the worker frames it.
        let text = read_pdf(
            "cat >/dev/null; printf '\\0\\0\\0\\5Hello'",
            Duration::from_secs(5),
        )
        .await
        .unwrap();
        assert_eq!(text.text, "Hello");
        assert_eq!(
            read_pdf("exit 10", Duration::from_secs(5))
                .await
                .unwrap_err(),
            "Couldn't read a.pdf: it is password protected"
        );
        assert_eq!(
            read_pdf("exit 11", Duration::from_secs(5))
                .await
                .unwrap_err(),
            "Couldn't read a.pdf: it isn't a readable PDF"
        );
        // A worker with only blank pages is the scanned-image message.
        assert_eq!(
            read_pdf("printf '\\0\\0\\0\\0'", Duration::from_secs(5))
                .await
                .unwrap_err(),
            "Couldn't read a.pdf: it has no readable text (it may be a scanned image)"
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_pdf_worker_that_hangs_is_killed_at_the_timeout() {
        let started = std::time::Instant::now();
        assert_eq!(
            read_pdf("exec sleep 30", Duration::from_millis(200))
                .await
                .unwrap_err(),
            "Couldn't read a.pdf: it took too long to read"
        );
        assert!(started.elapsed() < Duration::from_secs(10));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_pdf_worker_that_crashes_fails_cleanly() {
        assert_eq!(
            read_pdf("kill -SEGV $$", Duration::from_secs(5))
                .await
                .unwrap_err(),
            "Couldn't read a.pdf: it isn't a readable PDF"
        );
    }

    #[test]
    fn failed_attachments_are_remembered_for_the_session() {
        let cache = attachment_text::ExtractCache::default();
        assert_eq!(cache.failure("m", "a"), None);
        cache.insert_failure(
            "m",
            "a",
            "Couldn't read a.pdf: it took too long to read".into(),
        );
        assert_eq!(
            cache.failure("m", "a").as_deref(),
            Some("Couldn't read a.pdf: it took too long to read")
        );
        assert_eq!(cache.failure("m", "b"), None);
        assert_eq!(cache.failure("n", "a"), None);
    }
}

#[cfg(test)]
mod invitation_proposal_tests {
    use super::*;
    use crate::models::{Message, MessageAttachment};
    use serde_json::json;

    fn message(id: &str, filename: &str, mime_type: &str) -> Message {
        Message {
            body_pending: false,
            reader_preview: None,
            sent_by_account: None,
            id: id.into(),
            thread_id: "thread".into(),
            sender: "organizer@example.com".into(),
            recipients: vec!["you@example.com".into()],
            cc: vec![],
            sent_at: "2026-10-23T12:00:00Z".into(),
            body_html: String::new(),
            body_text: "You are invited".into(),
            unread: false,
            unsubscribe: None,
            attachments: vec![MessageAttachment {
                id: "attachment".into(),
                filename: filename.into(),
                mime_type: mime_type.into(),
                size: 100,
                content_id: None,
                inline: false,
            }],
        }
    }

    fn analysis() -> ActionAnalysis {
        serde_json::from_value(json!({
            "proposals": [
                {"type": "meeting", "intent": "attend", "title": "Invitation", "participants": [],
                 "rawTimeLanguage": "Tuesday at 1pm", "confidence": 1,
                 "evidence": {"sourceMessageId": "invite", "excerpt": "You are invited"}},
                {"type": "task", "kind": "action", "title": "Prepare agenda", "confidence": 1,
                 "evidence": {"sourceMessageId": "invite", "excerpt": "Prepare agenda"}},
                {"type": "meeting", "intent": "schedule", "title": "Separate follow-up", "participants": [],
                 "rawTimeLanguage": "Next week", "confidence": 1,
                 "evidence": {"sourceMessageId": "follow-up", "excerpt": "Next week"}}
            ], "hiddenCount": 2, "extraCount": 1
        })).unwrap()
    }

    #[test]
    fn invitations_never_produce_ai_events_but_tasks_and_other_messages_remain() {
        for (filename, mime_type) in [
            ("INVITE.ICS", "application/octet-stream"),
            ("", " TEXT/CALENDAR ; method=REQUEST"),
        ] {
            let messages = [
                message("invite", filename, mime_type),
                message("follow-up", "notes.txt", "text/plain"),
            ];
            let filtered = without_invitation_meetings(analysis(), &messages);
            assert_eq!(filtered.proposals.len(), 2);
            assert!(
                matches!(&filtered.proposals[0], ActionProposal::Task(task) if task.title == "Prepare agenda")
            );
            assert!(
                matches!(&filtered.proposals[1], ActionProposal::Meeting(meeting) if meeting.title == "Separate follow-up")
            );
            assert_eq!(filtered.hidden_count, 2);
            assert_eq!(filtered.extra_count, 1);
            // The same rule applies when an old cached analysis is filtered again.
            assert_eq!(
                without_invitation_meetings(filtered, &messages)
                    .proposals
                    .len(),
                2
            );
        }
    }

    #[test]
    fn ordinary_email_keeps_its_meeting_suggestions() {
        let filtered = without_invitation_meetings(
            analysis(),
            &[message("invite", "invite.txt", "text/plain")],
        );
        assert_eq!(filtered.proposals.len(), 3);
    }
}

/// Answers a question about the open conversation. The context is the
/// conversation itself, open tasks linked to it or to the selected person,
/// the text of any attachments the user shared for the question, and, only
/// when `search_mailbox` is set, the best-matching other conversations from
/// local search.
#[tauri::command]
pub(crate) async fn ai_thread_chat(
    request: ThreadChatRequest,
    config: AiInvocationConfig,
    state: State<'_, AppState>,
) -> AppResult<ThreadChatReply> {
    let question = request.question.trim().to_string();
    if question.is_empty() {
        return Err("Ask a question first".into());
    }
    if question.chars().count() > ai::MAX_CHAT_TURN_CHARS {
        return Err(format!(
            "Questions can be up to {} characters",
            ai::MAX_CHAT_TURN_CHARS
        )
        .into());
    }
    let thread_id = request.thread_id.clone();
    let ThreadAnalysisRequest {
        revision,
        account_id,
        request: analysis_request,
    } = thread_analysis_request(&thread_id, request.user_time_zone.clone(), &config, &state)
        .await?;
    let message_ids: Vec<&str> = analysis_request
        .messages
        .iter()
        .map(|message| message.id.as_str())
        .collect();
    let attachment_refs = chat_attachment_refs(&request.attachments, &message_ids)?;
    let (shared_attachments, attachment_inputs) = chat_attachments(attachment_refs, &state).await?;

    let database = state.database.clone();
    let contact_id = request.contact_id.clone();
    let search_terms = request
        .search_mailbox
        .then(|| ai::chat_search_terms(&question));
    let lookup_thread_id = thread_id.clone();
    let task_account = account_id.clone();
    let scoped_account = request
        .search_current_account_only
        .then(|| account_id.clone());
    let (open_tasks, other_threads) = run_database_task(move || {
        let mut tasks: Vec<ThreadTask> = database
            .list_tasks_for_thread(&lookup_thread_id)?
            .into_iter()
            .filter(|task| matches!(task.status.as_str(), "open" | "in_progress"))
            .collect();
        if let Some(contact_id) = contact_id {
            for task in database.list_contact_tasks(&contact_id)? {
                if task.account_id == task_account
                    && !tasks.iter().any(|existing| existing.id == task.id)
                {
                    tasks.push(task);
                }
            }
        }
        let mut others = Vec::new();
        if let Some(terms) = search_terms {
            for id in database.chat_search_thread_ids(
                &terms,
                &lookup_thread_id,
                ai::MAX_MAILBOX_CHAT_THREADS,
                scoped_account.as_deref(),
            )? {
                others.push(database.get_thread(&id)?);
            }
        }
        Ok::<_, db::DatabaseError>((tasks, others))
    })
    .await?;

    let searched: Vec<ChatSource> = other_threads
        .iter()
        .map(|detail| ChatSource {
            thread_id: detail.thread.id.clone(),
            account_id: detail.thread.account_id.clone(),
            subject: detail.thread.subject.clone(),
            last_message_at: detail.thread.last_message_at.clone(),
        })
        .collect();
    let chat_request = ai::ChatRequest {
        provider: config.provider,
        model: analysis_request.model,
        endpoint: analysis_request.endpoint,
        question,
        history: request.history,
        subject: analysis_request.subject,
        messages: analysis_request.messages,
        open_tasks: open_tasks.iter().map(chat_task_line).collect(),
        other_threads: other_threads
            .into_iter()
            .map(|detail| ai::ChatThreadInput {
                thread_id: detail.thread.id,
                subject: detail.thread.subject,
                messages: detail
                    .messages
                    .into_iter()
                    .map(|message| ai::ActionMessageInput {
                        id: message.id,
                        recipients: Vec::new(),
                        sender: message.sender,
                        sent_at: message.sent_at,
                        body_text: message.body_text,
                    })
                    .collect(),
            })
            .collect(),
        attachments: attachment_inputs,
        proposals_allowed: request.include_proposals,
        current_time: analysis_request.current_time,
        user_time_zone: analysis_request.user_time_zone,
    };
    let api_key = config.required_api_key()?;
    let (provider, model) = (config.provider, config.model.as_str());
    log::info!(
        target: "ai_thread_chat",
        "asking about thread {thread_id} with provider {provider:?} model {model}, {} other thread(s), {} attachment(s)",
        searched.len(),
        shared_attachments.len()
    );
    let mut purpose = ai::RequestPurpose::about(
        "chat",
        &chat_request.subject,
        Some(ai::sent_message_count(chat_request.messages.len())),
    );
    purpose.control = config.control;
    purpose.scope = ai::manifest::SourceScope {
        account_ids: std::iter::once(account_id)
            .chain(searched.iter().map(|source| source.account_id.clone()))
            .collect(),
        record_id: Some(thread_id.clone()),
        revision: Some(revision.clone()),
    };
    let answer = match ai::diagnostics::with_request(
        "chat",
        &thread_id,
        provider,
        model,
        ai::with_purpose(purpose, ai::chat(chat_request, &api_key)),
    )
    .await
    {
        Ok(answer) => answer,
        Err(error) => {
            log::error!(target: "ai_thread_chat", "chat failed for thread {thread_id}: {error}");
            return Err(error.into());
        }
    };
    let sources = answer
        .source_thread_ids
        .iter()
        .filter_map(|id| {
            searched
                .iter()
                .find(|source| &source.thread_id == id)
                .cloned()
        })
        .collect();
    Ok(ThreadChatReply {
        answer: answer.answer,
        analysis: without_invitation_meetings(
            answer.analysis,
            &thread_detail(&state, &thread_id).await?.messages,
        ),
        reply_draft: answer.reply_draft,
        sources,
        evidence: answer.evidence,
        searched,
        attachments: shared_attachments,
        availability: answer.availability,
    })
}

/// Most recent days of AI usage the settings screen may request.
const MAX_AI_USAGE_SUMMARY_DAYS: u32 = 31;

/// AI provider usage for the last `days` local days, including today.
#[tauri::command]
pub(crate) async fn ai_usage_summary(
    days: u32,
    state: State<'_, AppState>,
) -> AppResult<Vec<AiUsageDay>> {
    if days == 0 || days > MAX_AI_USAGE_SUMMARY_DAYS {
        return Err(format!("Usage can be shown for 1 to {MAX_AI_USAGE_SUMMARY_DAYS} days").into());
    }
    let since = chrono::Local::now().date_naive() - chrono::Days::new(u64::from(days - 1));
    let since = since.format("%Y-%m-%d").to_string();
    let database = state.database.clone();
    let rows = run_database_task(move || database.ai_usage_since(&since)).await?;
    Ok(rows)
}

/// Summarizes the thread and extracts proposals in one provider call. Always
/// calls the provider; the summary is persisted like `ai_summarize_thread`
/// and the proposals replace the thread's cached analysis.
#[tauri::command]
pub(crate) async fn ai_brief_thread(
    thread_id: String,
    user_time_zone: String,
    config: AiInvocationConfig,
    state: State<'_, AppState>,
) -> AppResult<ThreadBriefResult> {
    let ThreadAnalysisRequest {
        revision, request, ..
    } = thread_analysis_request(&thread_id, user_time_zone, &config, &state).await?;
    let api_key = config.required_api_key()?;
    let (provider, model) = (config.provider, config.model.as_str());
    log::info!(
        target: "ai_analyze_thread",
        "starting brief for thread {thread_id} with provider {provider:?} model {model}"
    );
    let focus_from = request.focus_from.clone();
    let mut purpose = ai::RequestPurpose::about(
        "brief",
        &request.subject,
        Some(ai::sent_message_count(request.messages.len())),
    );
    purpose.control = config.control;
    purpose.scope = ai::manifest::SourceScope {
        account_ids: vec![thread_detail(&state, &thread_id).await?.thread.account_id],
        record_id: Some(thread_id.clone()),
        revision: Some(revision.clone()),
    };
    let (brief, provenance) = match ai::diagnostics::with_request(
        "brief",
        &thread_id,
        provider,
        model,
        ai::with_purpose_recorded(purpose, ai::brief(request, &api_key)),
    )
    .await
    {
        Ok(brief) => brief,
        Err(error) => {
            log::error!(target: "ai_analyze_thread", "brief failed for thread {thread_id}: {error}");
            return Err(error.into());
        }
    };
    log::info!(
        target: "ai_analyze_thread",
        "brief succeeded for thread {thread_id} with {} proposal(s), {} withheld",
        brief.analysis.proposals.len(),
        brief.analysis.hidden_count
    );
    let database = state.database.clone();
    let summary = run_database_task({
        let database = database.clone();
        let thread_id = thread_id.clone();
        let revision = revision.clone();
        let focus_from = focus_from.clone();
        let provenance = provenance.clone();
        move || {
            save_thread_summary(
                &database,
                &thread_id,
                brief.summary,
                &revision,
                focus_from.as_deref(),
                provenance.as_ref(),
                brief.evidence,
            )
        }
    })
    .await?;
    let analysis = run_database_task(move || {
        cache_thread_analysis(
            &database,
            &thread_id,
            &revision,
            brief.analysis,
            true,
            focus_from.as_deref(),
            provenance.as_ref(),
        )
    })
    .await?;
    Ok(ThreadBriefResult {
        summary,
        analysis,
        offered_times: brief.offered_times,
        offered_times_error: brief.offered_times_error,
    })
}

#[tauri::command]
pub(crate) async fn ai_enrich_contact(
    id: String,
    config: AiInvocationConfig,
    empty_fields: Option<Vec<String>>,
    search_more: Option<bool>,
    account_id: Option<String>,
    state: State<'_, AppState>,
) -> AppResult<ai::ContactEnrichmentResult> {
    let database = state.database.clone();
    let account_for_reads = account_id.clone();
    let id_for_reads = id.clone();
    let (profile, timeline) = run_database_task(move || -> AppResult<_> {
        // Inspect more conversations locally so the first provider batch can
        // favor messages that the contact opened, even if those are less recent.
        let profile = database
            .get_contact_profile(&id_for_reads)?
            .ok_or_else(|| "Contact could not be found".to_string())?;
        let timeline = database.contact_timeline_for_account(
            &id_for_reads,
            0,
            30,
            account_for_reads.as_deref(),
        )?;
        Ok((profile, timeline))
    })
    .await?;
    // Fetch every timeline thread in one blocking section; the address
    // matching below is pure and stays on the async worker.
    let thread_ids: Vec<String> = timeline.iter().map(|item| item.thread_id.clone()).collect();
    let database = state.database.clone();
    let details = run_database_task(move || {
        thread_ids
            .iter()
            .map(|thread_id| database.get_thread(thread_id))
            .collect::<crate::db::DbResult<Vec<_>>>()
    })
    .await?;
    let addresses = profile
        .addresses
        .iter()
        .map(|value| value.to_ascii_lowercase())
        .collect::<HashSet<_>>();
    let mut messages = Vec::new();
    let mut source_accounts = HashSet::new();
    for (item, detail) in timeline.into_iter().zip(details) {
        for (index, message) in detail.messages.into_iter().enumerate() {
            let sender_matches = crate::correspondence::stored_addresses(&message.sender)
                .iter()
                .any(|(_, email)| addresses.contains(&email.to_ascii_lowercase()));
            let recipient_matches = message.recipients.iter().any(|raw| {
                crate::correspondence::stored_addresses(raw)
                    .iter()
                    .any(|(_, email)| addresses.contains(&email.to_ascii_lowercase()))
            });
            if sender_matches || recipient_matches {
                source_accounts.insert(detail.thread.account_id.clone());
                messages.push(ai::ContactMessageInput {
                    id: message.id,
                    thread_id: item.thread_id.clone(),
                    sender: message.sender,
                    sent_at: message.sent_at,
                    subject: detail.thread.subject.clone(),
                    body_text: message.body_text,
                    from_contact: sender_matches,
                    is_thread_starter: index == 0,
                });
            }
        }
    }
    let api_key = config.required_api_key()?;
    let mut purpose = ai::RequestPurpose {
        message_count: Some(messages.len()),
        ..ai::RequestPurpose::new("contact")
    };
    purpose.control = config.control;
    purpose.scope.account_ids = source_accounts.into_iter().collect();
    purpose.scope.record_id = Some(id);
    ai::with_purpose(
        purpose,
        ai::enrich_contact(
            ai::ContactEnrichmentRequest {
                provider: config.provider,
                model: config.model,
                endpoint: config.endpoint,
                reasoning: config.reasoning.unwrap_or_default(),
                profile,
                messages,
                search_more: search_more.unwrap_or(false),
                empty_fields,
            },
            &api_key,
        ),
    )
    .await
    .map_err(AppError::from)
}

#[tauri::command]
pub(crate) async fn ai_reply_assist_context(
    draft_id: String,
    state: State<'_, AppState>,
) -> AppResult<ReplyAssistContext> {
    let database = state.correspondence.database.clone();
    let draft_id_for_read = draft_id.clone();
    let (draft, detail) = run_database_task(move || -> AppResult<_> {
        let draft = database.draft(&draft_id_for_read)?;
        if !matches!(draft.mode.as_str(), "reply" | "replyAll") {
            return Err("Reply Assist is only available for reply drafts".into());
        }
        let source_id = draft
            .source_id
            .clone()
            .ok_or_else(|| "Reply draft has no source message".to_string())?;
        Ok((draft, database.get_thread_for_message(&source_id)?))
    })
    .await?;
    let source_id = draft
        .source_id
        .clone()
        .ok_or_else(|| "Reply draft has no source message".to_string())?;
    Ok(ai::reply_context_for_message(
        detail.thread.subject,
        detail
            .messages
            .into_iter()
            .map(|message| ai::ThreadMessageInput {
                id: message.id,
                sender: message.sender,
                sent_at: message.sent_at,
                body_text: message.body_text,
            })
            .collect(),
        Some(&source_id),
    )?)
}

#[derive(Debug, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct FindTimesInput {
    /// The message the draft replies to or forwards; its conversation is read for timing.
    source_message_id: Option<String>,
    draft_subject: String,
    draft_text: String,
    /// The user's adjustment to `current`, such as "afternoons only".
    instruction: Option<String>,
    current: Option<ai::find_times::TimeSearch>,
    user_time_zone: String,
}

/// Reads when a meeting should happen from the draft's conversation and the
/// draft itself, and returns the days and hours to search. The calendar is
/// searched by the app afterwards; the provider never sees it.
#[tauri::command]
pub(crate) async fn ai_find_times(
    request: FindTimesInput,
    config: AiInvocationConfig,
    state: State<'_, AppState>,
) -> AppResult<ai::find_times::TimeSearch> {
    let zone = (request.user_time_zone.chars().count() <= 100)
        .then(|| request.user_time_zone.parse::<chrono_tz::Tz>().ok())
        .flatten()
        .ok_or_else(|| format!("Unknown IANA timezone: {}", request.user_time_zone))?;
    let instruction = ai::find_times::validate_instruction(request.instruction.as_deref())?;
    if instruction.is_some() != request.current.is_some() {
        return Err("An adjustment needs the search it changes".into());
    }
    let (subject, messages, user_addresses) = match request.source_message_id {
        Some(source_id) => {
            let database = state.database.clone();
            let detail =
                run_database_task(move || database.get_thread_for_message(&source_id)).await?;
            let account_id = detail.thread.account_id.clone();
            let database = state.database.clone();
            let user_addresses =
                run_database_task(move || account_addresses(&database, &account_id)).await?;
            let messages = detail
                .messages
                .into_iter()
                .map(|message| ai::ActionMessageInput {
                    id: message.id,
                    sender: message.sender,
                    recipients: message.recipients,
                    sent_at: message.sent_at,
                    body_text: message.body_text,
                })
                .collect();
            (detail.thread.subject, messages, user_addresses)
        }
        None => (request.draft_subject, Vec::new(), Vec::new()),
    };
    let api_key = config.required_api_key()?;
    let (provider, model) = (config.provider, config.model.as_str());
    log::info!(target: "ai_find_times", "finding times with provider {provider:?} model {model}, {} message(s)", messages.len());
    let mut purpose = ai::RequestPurpose::about("find_times", &subject, Some(messages.len()));
    purpose.control = config.control;
    ai::with_purpose(
        purpose,
        ai::find_times::find_times(
            ai::find_times::FindTimesRequest {
                provider,
                model: config.model,
                endpoint: config.endpoint,
                subject,
                messages,
                draft_text: request.draft_text,
                instruction,
                current: request.current,
                current_time: Utc::now().with_timezone(&zone).to_rfc3339(),
                user_time_zone: request.user_time_zone,
                user_addresses,
            },
            &api_key,
        ),
    )
    .await
    .inspect_err(|error| log::error!(target: "ai_find_times", "find times failed: {error}"))
    .map_err(AppError::from)
}

#[tauri::command]
pub(crate) async fn ai_review_draft(
    request: ai::DraftReviewRequest,
    config: AiInvocationConfig,
) -> AppResult<ai::DraftReviewResult> {
    let api_key = config.required_api_key()?;
    let mut purpose = ai::RequestPurpose::about("draft_review", &request.subject, None);
    purpose.control = config.control;
    ai::with_purpose(
        purpose,
        ai::review_draft(
            request,
            config.provider,
            &config.model,
            config.endpoint.as_deref(),
            &api_key,
        ),
    )
    .await
    .map_err(AppError::from)
}

#[tauri::command]
pub(crate) async fn ai_draft_email_note(
    request: ai::email_note::EmailNoteInput,
    config: AiInvocationConfig<String, ai::Reasoning>,
    state: State<'_, AppState>,
) -> AppResult<ai::email_note::EmailNoteDraft> {
    let detail = thread_detail(&state, &request.thread_id).await?;
    let message = detail
        .messages
        .iter()
        .find(|message| message.id == request.message_id)
        .ok_or_else(|| AppError::message("That message isn't in this conversation."))?;
    let api_key = config.required_api_key()?;
    let mut purpose = ai::RequestPurpose::new("email_note");
    purpose.control = config.control;
    purpose.scope = ai::manifest::SourceScope {
        account_ids: vec![detail.thread.account_id],
        record_id: Some(message.id.clone()),
        revision: None,
    };
    ai::with_purpose(
        purpose,
        ai::email_note::draft(
            request,
            &detail.thread.subject,
            &message.body_text,
            &message.sent_at,
            config.provider,
            &config.model,
            config.endpoint.as_deref(),
            config.reasoning,
            &api_key,
        ),
    )
    .await
    .map_err(AppError::from)
}

#[tauri::command]
pub(crate) async fn ai_suggest_note_layout(
    note_id: String,
    request: ai::note_cleanup::NoteCleanupRequest,
    config: AiInvocationConfig<String, ai::Reasoning>,
    state: State<'_, AppState>,
) -> AppResult<Vec<ai::note_cleanup::NoteLayoutEdit>> {
    let database = state.database.clone();
    let note = run_database_task(move || database.get_note(&note_id))
        .await?
        .ok_or_else(|| "This note no longer exists.".to_string())?;
    if note.exclude_from_ai || note.trashed {
        return Err(AppError::from(
            "This note is unavailable for AI formatting.".to_string(),
        ));
    }
    let api_key = config.required_api_key()?;
    let mut purpose = ai::RequestPurpose::new("note_cleanup");
    purpose.control = config.control;
    ai::with_purpose(
        purpose,
        ai::note_cleanup::suggest(
            request,
            config.provider,
            &config.model,
            config.endpoint.as_deref(),
            config.reasoning,
            &api_key,
        ),
    )
    .await
    .map_err(AppError::from)
}

/// Recent AI provider requests, newest first, for Settings → AI.
#[tauri::command]
pub(crate) async fn ai_activity(
    limit: Option<u32>,
    state: State<'_, AppState>,
) -> AppResult<Vec<AiActivity>> {
    let limit = limit.unwrap_or(100).min(500) as usize;
    let database = state.database.clone();
    run_database_task(move || database.ai_activity(limit)).await
}

#[tauri::command]
pub(crate) async fn ai_generate_reply(
    context: ReplyAssistContext,
    instruction: String,
    config: AiInvocationConfig,
    profile: Option<ai::ReplyWritingProfile>,
) -> AppResult<ReplyAssistResult> {
    let api_key = config.required_api_key()?;
    // Re-apply the native bounds even though normal callers received this
    // context from `ai_reply_assist_context`; the webview is not trusted to
    // enforce request size or cost limits.
    let bounded = ai::reply_context_for_message(
        context.subject,
        context
            .messages
            .into_iter()
            .map(|message| ai::ThreadMessageInput {
                id: message.id,
                sender: message.sender,
                sent_at: message.sent_at,
                body_text: message.body_text,
            })
            .collect(),
        context.source_message_id.as_deref(),
    )?;
    let mut purpose =
        ai::RequestPurpose::about("reply", &bounded.subject, Some(bounded.messages.len()));
    purpose.control = config.control;
    let body = ai::with_purpose(
        purpose,
        ai::generate_reply(
            &bounded,
            &instruction,
            &profile.unwrap_or_default(),
            config.provider,
            &config.model,
            config.endpoint.as_deref(),
            config.reasoning.unwrap_or_default(),
            &api_key,
        ),
    )
    .await?;
    Ok(ReplyAssistResult { body })
}

#[tauri::command(async)]
pub(crate) fn ai_diagnostics() -> ai::diagnostics::Snapshot {
    ai::diagnostics::snapshot()
}

#[tauri::command(async)]
pub(crate) fn set_ai_diagnostic_capture(enabled: bool) -> ai::diagnostics::Snapshot {
    ai::diagnostics::set_capture(enabled)
}

#[tauri::command]
pub(crate) async fn clear_ai_diagnostics() -> AppResult<ai::diagnostics::Snapshot> {
    tokio::task::spawn_blocking(ai::diagnostics::clear)
        .await
        .map_err(|error| AppError::message(error.to_string()))?
        .map_err(AppError::from)
}

#[tauri::command]
pub(crate) async fn open_logs_folder(app: tauri::AppHandle) -> AppResult<()> {
    use tauri::Manager;
    let path = app.path().app_log_dir().map_err(|e| e.to_string())?;
    tokio::task::spawn_blocking(move || {
        std::fs::create_dir_all(&path)?;
        crate::open_external::open_path_detached(&path, None)
    })
    .await
    .map_err(|error| AppError::message(error.to_string()))?
    .map_err(|error| AppError::message(error.to_string()))
}

#[tauri::command(async)]
pub(crate) fn ai_request_snapshot(
    include_history: Option<bool>,
) -> AppResult<ai::requests::RequestSnapshot> {
    ai::requests::RUNTIME
        .snapshot_limit(if include_history.unwrap_or(false) {
            20
        } else {
            0
        })
        .map_err(AppError::from)
}
#[tauri::command]
pub(crate) async fn set_ai_request_policy(policy: ai::requests::RequestPolicy) -> AppResult<()> {
    tokio::task::spawn_blocking(move || ai::requests::RUNTIME.configure(policy))
        .await
        .map_err(|error| AppError::message(error.to_string()))?
        .map_err(AppError::from)
}
#[tauri::command(async)]
pub(crate) fn cancel_ai_request(request_id: String) -> AppResult<()> {
    ai::requests::RUNTIME
        .cancel(&request_id)
        .map_err(AppError::from)
}

#[tauri::command]
pub(crate) async fn recover_ai_requests() -> AppResult<()> {
    tokio::task::spawn_blocking(|| ai::requests::RUNTIME.recover())
        .await
        .map_err(|error| AppError::message(error.to_string()))?
        .map_err(AppError::from)
}

#[tauri::command]
pub(crate) async fn ai_verify_commitments(
    account_id: Option<String>,
    config: AiInvocationConfig,
    state: State<'_, AppState>,
) -> AppResult<Vec<OpenPromise>> {
    let since =
        (Utc::now() - chrono::Duration::days(crate::db::PROMISE_LOOKBACK_DAYS)).to_rfc3339();
    let prompt_version = ai::manifest::Feature::CommitmentVerification.prompt_version();

    let database = state.database.clone();
    let account_for_candidates = account_id.clone();
    let since_for_candidates = since.clone();
    let unverified = run_database_task(move || {
        database.list_unverified_promise_candidates(
            account_for_candidates.as_deref(),
            &since_for_candidates,
            prompt_version,
            ai::commitment::MAX_BATCH_CANDIDATES,
        )
    })
    .await?;

    if !unverified.is_empty() {
        let api_key = config.required_api_key()?;
        let mut account_ids: Vec<String> = Vec::new();
        for candidate in &unverified {
            if !account_ids.contains(&candidate.account_id) {
                account_ids.push(candidate.account_id.clone());
            }
        }
        let inputs: Vec<ai::commitment::CommitmentCandidateInput> = unverified
            .iter()
            .map(|candidate| ai::commitment::CommitmentCandidateInput {
                message_id: candidate.message_id.clone(),
                subject: candidate.subject.clone(),
                candidate_sentence: candidate.candidate_sentence.clone(),
                context: candidate.context.clone(),
            })
            .collect();
        let mut purpose = ai::RequestPurpose::new("commitment_verification");
        purpose.control = config.control;
        purpose.scope = ai::manifest::SourceScope {
            account_ids,
            record_id: None,
            revision: None,
        };
        purpose.message_count = Some(ai::sent_message_count(inputs.len()));
        let verdicts = ai::with_purpose(
            purpose,
            ai::commitment::verify(
                &inputs,
                config.provider,
                &config.model,
                config.endpoint.as_deref(),
                config.reasoning.unwrap_or_default(),
                &api_key,
            ),
        )
        .await
        .map_err(AppError::from)?;
        if !verdicts.is_empty() {
            let pairs: Vec<(String, bool)> = verdicts
                .into_iter()
                .map(|verdict| (verdict.message_id, verdict.is_commitment))
                .collect();
            let verified_at = Utc::now().to_rfc3339();
            let database = state.database.clone();
            let model_name = config.model;
            run_database_task(move || {
                database.save_promise_verifications(
                    &pairs,
                    prompt_version,
                    &model_name,
                    &verified_at,
                )
            })
            .await?;
        }
    }

    let database = state.database.clone();
    run_database_task(move || {
        database.list_verified_open_promises(account_id.as_deref(), &since, prompt_version)
    })
    .await
}

#[cfg(test)]
mod invocation_config_tests {
    use super::*;

    #[test]
    fn reads_webview_invocation_options() {
        let config: AiInvocationConfig = serde_json::from_value(serde_json::json!({
            "provider": "custom",
            "model": "example-model",
            "endpoint": "https://ai.example.test",
            "customEndpointId": "example",
            "reasoning": "off",
            "control": { "requestId": "example-request", "price": null }
        }))
        .unwrap();

        assert_eq!(config.provider, ai::AiProvider::Custom);
        assert_eq!(config.model, "example-model");
        assert_eq!(config.endpoint.as_deref(), Some("https://ai.example.test"));
        assert_eq!(config.custom_endpoint_id.as_deref(), Some("example"));
        assert_eq!(config.reasoning, Some(ai::Reasoning::Off));
        assert_eq!(config.control.unwrap().request_id, "example-request");
    }

    #[test]
    fn preserves_command_specific_required_fields() {
        let provider_only = serde_json::json!({ "provider": "openai" });
        let connection: AiInvocationConfig<Option<String>> =
            serde_json::from_value(provider_only.clone()).unwrap();
        assert!(connection.model.is_none());
        assert!(serde_json::from_value::<AiInvocationConfig>(provider_only).is_err());

        let with_model = serde_json::json!({ "provider": "openai", "model": "example-model" });
        let invocation: AiInvocationConfig = serde_json::from_value(with_model.clone()).unwrap();
        assert!(invocation.reasoning.is_none());
        assert!(
            serde_json::from_value::<AiInvocationConfig<String, ai::Reasoning>>(with_model)
                .is_err()
        );
    }
}
