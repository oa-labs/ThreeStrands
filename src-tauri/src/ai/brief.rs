//! Thread briefs, summaries, and suggested calendar additions and to-dos.

use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::error_text::display;
use crate::models::{ActionAnalysis, ActionProposal, BriefEvidence, ProposalEvidence};

use super::context::{
    action_context, brief_context, focused_thread_bodies, is_new_message, ActionMessageInput,
    ThreadMessageInput, MAX_BODY_CHARS, MAX_MESSAGES,
};
use super::output::{decode_json_output, OutputDecodeError};
use super::proposals::{
    find_normalized_case_insensitive, proposal_array_schema, proposal_evidence, resolve_evidence,
    validate_proposal_items,
};
use super::provider::{
    call_provider, call_provider_reply, AiCall, AiProvider, OutputSchema, Reasoning,
    STRUCTURED_OUTPUT_TOKENS, TEXT_OUTPUT_TOKENS,
};

pub struct SummarizeRequest {
    pub provider: AiProvider,
    pub model: String,
    pub endpoint: Option<String>,
    pub reasoning: Reasoning,
    pub subject: String,
    pub messages: Vec<ThreadMessageInput>,
    /// See `AnalyzeRequest::focus_from`.
    pub focus_from: Option<String>,
}

pub struct AnalyzeRequest {
    pub provider: AiProvider,
    pub model: String,
    pub endpoint: Option<String>,
    pub subject: String,
    pub messages: Vec<ActionMessageInput>,
    pub current_time: String,
    pub user_time_zone: String,
    /// The account's own sending addresses; see `MAX_PROMPT_USER_ADDRESSES`.
    pub user_addresses: Vec<String>,
    /// Names the user goes by, such as sending-identity display names, so the
    /// model can tell when a message names the user; see `MAX_PROMPT_USER_NAMES`.
    pub user_names: Vec<String>,
    /// The account's active goals a suggested task may name; see `MAX_PROMPT_GOALS`.
    pub goals: Vec<GoalPromptInput>,
    /// The send time of the first message the user hasn't been briefed on;
    /// see `brief_focus_start`. Messages sent before it are background only.
    /// `None` treats every message as new.
    pub focus_from: Option<String>,
}

/// What an earlier brief or suggestion run covered: the conversation's newest
/// message time then, and where its new messages started.
pub struct PriorCoverage<'a> {
    pub revision: &'a str,
    pub focus_from: Option<&'a str>,
}

/// The send time of the first message a brief should focus on: those after
/// the user's own latest message and after anything an earlier brief or
/// suggestion run covered, and always at least the newest message.
/// Refreshing a brief for the same newest message keeps its earlier focus.
/// `messages` are `(sent_at, sender)` pairs, oldest first.
pub fn brief_focus_start(
    messages: &[(&str, &str)],
    user_addresses: &[String],
    revision: &str,
    prior: &[PriorCoverage<'_>],
) -> Option<String> {
    if let Some(focus_from) = prior
        .iter()
        .filter(|coverage| coverage.revision == revision)
        .find_map(|coverage| coverage.focus_from)
    {
        return Some(focus_from.to_string());
    }
    let replied = messages
        .iter()
        .rev()
        .find(|(_, sender)| is_own_sender(sender, user_addresses))
        .map(|(sent_at, _)| *sent_at);
    let briefed = prior
        .iter()
        .map(|coverage| coverage.revision)
        .filter(|covered| *covered < revision)
        .max();
    let cutoff = replied.max(briefed);
    messages
        .iter()
        .find(|(sent_at, _)| cutoff.is_none_or(|cutoff| *sent_at > cutoff))
        .or(messages.last())
        .map(|(sent_at, _)| sent_at.to_string())
}

/// One of the user's goals as the model sees it.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GoalPromptInput {
    pub id: String,
    pub title: String,
    pub horizon: String,
    pub period: String,
}

/// Bounds the goals listed in an analysis prompt.
pub const MAX_PROMPT_GOALS: usize = 40;

/// Bounds the user's own addresses listed in an analysis prompt.
pub const MAX_PROMPT_USER_ADDRESSES: usize = 20;

/// Bounds the user's own names listed in an analysis prompt.
pub const MAX_PROMPT_USER_NAMES: usize = 10;

/// Bounds each message's To addresses listed in an analysis prompt.
const MAX_PROMPT_RECIPIENTS: usize = 50;

/// Keeps a task proposal's goal only when it names a goal the prompt listed,
/// so a model cannot link a task to a goal it invented or one in another account.
pub(super) fn keep_known_goal_links(analysis: &mut ActionAnalysis, goals: &[GoalPromptInput]) {
    for proposal in &mut analysis.proposals {
        if let ActionProposal::Task(task) = proposal {
            if task
                .goal_id
                .as_ref()
                .is_some_and(|id| !goals.iter().any(|goal| &goal.id == id))
            {
                task.goal_id = None;
            }
        }
    }
}

const MAX_BRIEF_SUMMARY_LINES: usize = 5;

/// What a thread is for, as the brief prompt names it. The kind steers the
/// brief's `toClose` line; an `fyi` thread has nothing to complete.
const BRIEF_KINDS: [&str; 6] = ["support", "deal", "scheduling", "decision", "fyi", "other"];

/// Starts the stored brief line saying what would complete the thread.
const TO_CLOSE_PREFIX: &str = "To close: ";
const MAX_BRIEF_SUMMARY_LINE_CHARS: usize = 500;

pub(super) const SYSTEM_PROMPT: &str = concat!(
    "You summarize email threads for a mail client. ",
    super::prompts::untrusted_data_guard!("Email subjects, senders, and bodies in emailContext"),
    r#" Use only supported facts.
Return only valid JSON with keys bullets, earlier, earlierSourceMessageId, and earlierExcerpt (no markdown fences, commentary, or extra keys).
- bullets: 1 to 3 short plain-text sentences (no leading "- " or markdown), each with sourceMessageId and an exact verbatim excerpt from a message with isNew set to true supporting it.
- Lead with the immediate request and any stated deadline, or the current situation when no action is needed; add only distinct facts needed to understand it.
- Aim for at most 80 words total (fewer for short emails); never repeat a request, name, or deadline across bullets; preserve uncertainty and distinguish an immediate review from a later decision.
- Summarize messages with isNew set to true. Messages with isNew set to false are background the user already knows: bullets must summarize only new messages and never restate earlier ones.
- earlier: at most one short sentence recapping isNew: false messages (without an "Earlier: " prefix) only when the new messages are hard to follow without it, with earlierSourceMessageId and an exact verbatim earlierExcerpt from an isNew: false message; otherwise set earlier, earlierSourceMessageId, and earlierExcerpt to null."#
);

const BRIEF_CORE_RULES: &str = r#"Voice and grounding:
- status, toClose, and each summary entry are plain-text strings without bullet characters or markdown.
- Write you and your for the reader, never their name and never "the user", even when a message names userNames or uses userAddresses. Refer to others by name or as they unless the email states their pronouns.

Brief fields:
- kind (decide first): support for a problem to fix, deal for a sale/purchase/renewal/negotiation, scheduling for agreeing a meeting time, decision for an approval/choice/sign-off, fyi for an announcement/newsletter/notification asking nothing, otherwise other.
- status: One sentence (aim for <= 25 words) saying where the thread stands after the new messages and whose move it is—lead with what you are asked to do and by when, otherwise who is waiting on whom and for what. Check all messages for later answers, reassignments, or cancellations before claiming open work; distinguish a proposal from an agreement; name any unclear owner/date/decision. Set awaitingReply only when the latest message still awaits a reply; do not calculate elapsed time. For fyi, state what it announces without inventing an action.
- statusEvidence & toCloseEvidence: Up to three {"sourceMessageId":"message-id","excerpt":"exact text"} citations supporting status and toClose (include original request and later updates when needed), or [] when absent or unsupported.
- summary: 0 to 2 supporting facts (one short sentence each, adding facts not in status). Summarize only the new messages; do not restate earlier messages. Add at most one string beginning "Earlier: " only when needed to understand the new messages. Omit or note requests already answered in later messages—never present an answered request as something you still need to do, including group requests someone else answered. Summarize lists of people, items, or records by count and kind unless you must act on each one. Short emails need [] beyond status.
- toClose: toClose is at most one short sentence naming the eventual outcome when it adds beyond status and summary (support: problem fixed/confirmed plus any workaround to undo; deal: next milestone moving it forward; scheduling: a time everyone accepts; decision: who decides and on what—keep an interim review separate from the decision). May draw on open earlier commitments. toClose is null for fyi, completed threads, or when it would repeat status/summary.
- Brevity & tone: Aim for at most 90 words across status, summary, and toClose; never pad, and skip background obvious from the subject. Never fill a field just because it exists. Mention each request, name, deadline, and rationale once; use concrete, neutral language; preserve uncertainty (a possible meeting is not a required meeting, and a target date is not an agreed deadline).
- Example milestone split (illustrative only): {"kind":"decision","status":"Lee needs your feedback before the Friday design review; a short call may also help.","summary":["The review date is tied to the print schedule."],"toClose":"The team approves or revises the brochure."}"#;

fn brief_offered_times_rules() -> String {
    format!(
        "offeredTimes: Apply the shared slot rules to the thread and require the selected message to be marked isNew. Return {{\"sourceMessageId\":\"message-id\",\"times\":[...]}} using that message's id; the empty result is null. Keep offeredTimes independent of proposals and avoid a separate meeting proposal for each option.\n{}",
        super::prompts::explicit_time_slots_rules()
    )
}

pub(super) fn action_system_prompt(has_goals: bool) -> String {
    let intro = format!(
        "You extract possible calendar additions and to-do items from email for a mail client. {}\nReturn only valid JSON with key proposals (no markdown fences, commentary, or extra keys).",
        super::prompts::EMAIL_UNTRUSTED_PREAMBLE
    );
    let proposals = super::prompts::proposal_rules(has_goals);
    super::prompts::join_sections(&[&intro, super::prompts::THREAD_PARTICIPANT_RULES, &proposals])
}

/// Combines the thread summary and action extraction into one provider call,
/// sharing participant, proposal, and slot-extraction rules via `prompts`.
pub(super) fn brief_system_prompt(has_goals: bool) -> String {
    let intro = format!(
        "You brief the user on an email thread for a mail client: a short summary plus possible calendar additions and to-do items. {}\nReturn only valid JSON with keys kind, status, summary, toClose, proposals, offeredTimes, statusEvidence, toCloseEvidence, and awaitingReply (no markdown fences, commentary, or extra keys).",
        super::prompts::EMAIL_UNTRUSTED_PREAMBLE
    );
    let proposals = super::prompts::proposal_rules(has_goals);
    let offered_times = brief_offered_times_rules();
    super::prompts::join_sections(&[
        &intro,
        super::prompts::THREAD_PARTICIPANT_RULES,
        BRIEF_CORE_RULES,
        &proposals,
        &offered_times,
    ])
}

/// A thread summary (stored in the same `- ` line format as `summarize`)
/// and the verified proposals, produced by one provider call.
#[derive(Debug)]
pub struct ThreadBrief {
    pub summary: String,
    pub evidence: Vec<BriefEvidence>,
    pub analysis: ActionAnalysis,
    pub offered_times: Option<crate::proposed_times::OfferedTimes>,
    pub offered_times_error: Option<String>,
}

pub async fn brief(request: AnalyzeRequest, api_key: &str) -> Result<ThreadBrief, String> {
    let focus_from = request.focus_from.as_deref();
    let bounded = brief_context(&request.messages, focus_from);
    let subject: String = request.subject.chars().take(MAX_BODY_CHARS).collect();
    let prompt = build_action_prompt(
        &subject,
        &bounded,
        focus_from,
        &request.current_time,
        &request.user_time_zone,
        PromptUser {
            addresses: &request.user_addresses,
            names: &request.user_names,
        },
        &request.goals,
    )?;
    let system_prompt = brief_system_prompt(!request.goals.is_empty());
    let content = call_provider(AiCall {
        feature: crate::ai::manifest::Feature::Brief,
        provider: request.provider,
        model: &request.model,
        endpoint: request.endpoint.as_deref(),
        system_prompt: &system_prompt,
        prompt: &prompt,
        max_tokens: STRUCTURED_OUTPUT_TOKENS,
        temperature: 0.1,
        schema: Some(&brief_output_schema()),
        api_key,
    })
    .await?;
    let mut brief = parse_thread_brief_with_time(&content, &bounded, Some(&request.current_time))?;
    keep_known_goal_links(&mut brief.analysis, &request.goals);
    drop_background_proposals(&mut brief.analysis, &bounded, focus_from);
    drop_own_scheduling_proposals(&mut brief.analysis, &bounded, &request.user_addresses);
    drop_stale_offered_times(&mut brief, &bounded, focus_from, &request.user_addresses);
    Ok(brief)
}

fn drop_stale_offered_times(
    brief: &mut ThreadBrief,
    messages: &[ActionMessageInput],
    focus_from: Option<&str>,
    own_addresses: &[String],
) {
    let valid = brief.offered_times.as_ref().is_some_and(|offer| {
        messages
            .iter()
            .position(|message| message.id == offer.source_message_id)
            .is_some_and(|index| {
                is_new_message(&messages[index].sent_at, focus_from)
                    && !messages[index..]
                        .iter()
                        .any(|message| is_own_sender(&message.sender, own_addresses))
            })
    });
    if !valid {
        brief.offered_times = None;
    }
}

pub async fn analyze(request: AnalyzeRequest, api_key: &str) -> Result<ActionAnalysis, String> {
    let focus_from = request.focus_from.as_deref();
    let bounded = action_context(&request.messages, focus_from);
    let subject: String = request.subject.chars().take(MAX_BODY_CHARS).collect();
    let prompt = build_action_prompt(
        &subject,
        &bounded,
        focus_from,
        &request.current_time,
        &request.user_time_zone,
        PromptUser {
            addresses: &request.user_addresses,
            names: &request.user_names,
        },
        &request.goals,
    )?;
    let system_prompt = action_system_prompt(!request.goals.is_empty());
    let content = call_provider(AiCall {
        feature: crate::ai::manifest::Feature::Suggestions,
        provider: request.provider,
        model: &request.model,
        endpoint: request.endpoint.as_deref(),
        system_prompt: &system_prompt,
        prompt: &prompt,
        max_tokens: STRUCTURED_OUTPUT_TOKENS,
        temperature: 0.1,
        schema: Some(&action_output_schema()),
        api_key,
    })
    .await?;
    let mut analysis = parse_action_proposals(&content, &bounded)?;
    keep_known_goal_links(&mut analysis, &request.goals);
    drop_background_proposals(&mut analysis, &bounded, focus_from);
    drop_own_scheduling_proposals(&mut analysis, &bounded, &request.user_addresses);
    Ok(analysis)
}

pub(super) fn action_output_schema() -> OutputSchema {
    OutputSchema {
        name: "action_proposals",
        description: "Possible meetings and tasks, each citing an exact excerpt from the thread.",
        schema: json!({
            "type": "object",
            "additionalProperties": false,
            "required": ["proposals"],
            "properties": {
                "proposals": proposal_array_schema(),

            },
        }),
    }
}

pub(super) fn brief_output_schema() -> OutputSchema {
    let evidence = json!({"type": "array", "items": {
        "type": "object", "additionalProperties": false,
        "required": ["sourceMessageId", "excerpt"], "properties": {
            "sourceMessageId": {"type": "string"}, "excerpt": {"type": "string"}
        }
    }});
    OutputSchema {
        name: "thread_brief",
        description: "Where the thread stands, a short summary, what would complete it, plus possible meetings and tasks, each citing an exact excerpt from the thread.",
        schema: json!({
            "type": "object",
            "additionalProperties": false,
            "required": ["kind", "status", "summary", "toClose", "proposals", "offeredTimes", "statusEvidence", "toCloseEvidence", "awaitingReply"],
            "properties": {
                "kind": {"type": "string", "enum": BRIEF_KINDS},
                "status": {"type": "string"},
                "statusEvidence": evidence,
                "toCloseEvidence": evidence,
                "awaitingReply": {"type": "boolean"},
                "summary": {"type": "array", "items": {"type": "string"}},
                "toClose": {"anyOf": [{"type": "null"}, {"type": "string"}]},
                "proposals": proposal_array_schema(),
                "offeredTimes": {"anyOf": [{"type":"null"}, {"type":"object", "additionalProperties":false,
                    "required":["sourceMessageId","times"], "properties": {
                        "sourceMessageId":{"type":"string"}, "times":crate::proposed_times::times_schema()
                    }}]},
            },
        }),
    }
}

/// Drops proposals whose evidence resolved to an earlier message: the user
/// has already been briefed on it, so offering it again is noise. These are
/// not counted as withheld, since nothing was wrong with them.
fn drop_background_proposals(
    analysis: &mut ActionAnalysis,
    messages: &[ActionMessageInput],
    focus_from: Option<&str>,
) {
    let before = analysis.proposals.len();
    analysis.proposals.retain(|proposal| {
        messages
            .iter()
            .find(|message| message.id == proposal_evidence(proposal).source_message_id)
            .is_some_and(|message| is_new_message(&message.sent_at, focus_from))
    });
    let dropped = before - analysis.proposals.len();
    if dropped > 0 {
        log::info!(target: "ai_analyze_thread", "dropped {dropped} proposal(s) citing earlier messages");
    }
}

/// Whether `sender` is one of the user's own addresses.
/// The names the user goes by, for a prompt: `known` names (the account and
/// sending-identity display names) first, then the display names on the
/// user's own messages among `senders`. Blank names, addresses posing as
/// names, and repeats are dropped; see `MAX_PROMPT_USER_NAMES`.
pub fn user_names<'a>(
    known: impl IntoIterator<Item = &'a str>,
    senders: impl IntoIterator<Item = &'a str>,
    user_addresses: &[String],
) -> Vec<String> {
    let own_message_names = senders.into_iter().flat_map(|sender| {
        crate::correspondence::stored_addresses(sender)
            .into_iter()
            .filter(|(_, address)| {
                user_addresses
                    .iter()
                    .any(|mine| mine.eq_ignore_ascii_case(address))
            })
            .map(|(name, _)| name)
    });
    let mut names: Vec<String> = Vec::new();
    for name in known
        .into_iter()
        .map(str::to_string)
        .chain(own_message_names)
    {
        let name = name.trim();
        if name.is_empty()
            || name.contains('@')
            || names.iter().any(|seen| seen.eq_ignore_ascii_case(name))
        {
            continue;
        }
        names.push(name.to_string());
        if names.len() == MAX_PROMPT_USER_NAMES {
            break;
        }
    }
    names
}

fn is_own_sender(sender: &str, user_addresses: &[String]) -> bool {
    crate::correspondence::stored_addresses(sender)
        .iter()
        .any(|(_, address)| {
            user_addresses
                .iter()
                .any(|mine| mine.eq_ignore_ascii_case(address))
        })
}

/// Drops meetings still to be scheduled whose evidence is the user's own
/// message: the user raised or answered that request themselves, often by
/// offering times, so offering to find times again is noise. Events the
/// user's message confirms at a set time are kept.
fn drop_own_scheduling_proposals(
    analysis: &mut ActionAnalysis,
    messages: &[ActionMessageInput],
    user_addresses: &[String],
) {
    let before = analysis.proposals.len();
    analysis.proposals.retain(|proposal| {
        let ActionProposal::Meeting(meeting) = proposal else {
            return true;
        };
        meeting.intent != "schedule"
            || !messages
                .iter()
                .find(|message| message.id == meeting.evidence.source_message_id)
                .is_some_and(|message| is_own_sender(&message.sender, user_addresses))
    });
    let dropped = before - analysis.proposals.len();
    if dropped > 0 {
        log::info!(target: "ai_analyze_thread", "dropped {dropped} meeting(s) to schedule citing the user's own message");
    }
}

/// Who the user is, as an analysis prompt describes them.
#[derive(Clone, Copy, Default)]
struct PromptUser<'a> {
    /// See `AnalyzeRequest::user_addresses`.
    addresses: &'a [String],
    /// See `AnalyzeRequest::user_names`.
    names: &'a [String],
}

fn build_action_prompt(
    subject: &str,
    messages: &[ActionMessageInput],
    focus_from: Option<&str>,
    current_time: &str,
    user_time_zone: &str,
    user: PromptUser<'_>,
    goals: &[GoalPromptInput],
) -> Result<String, String> {
    let PromptUser {
        addresses: user_addresses,
        names: user_names,
    } = user;
    #[derive(Serialize)]
    #[serde(rename_all = "camelCase")]
    struct ActionPrompt<'a> {
        current_time: &'a str,
        user_time_zone: &'a str,
        user_addresses: &'a [String],
        user_names: &'a [String],
        user_goals: &'a [GoalPromptInput],
        email_context: EmailContext<'a>,
    }
    #[derive(Serialize)]
    #[serde(rename_all = "camelCase")]
    struct EmailContext<'a> {
        subject: &'a str,
        messages: &'a [PromptMessage<'a>],
    }
    #[derive(Serialize)]
    #[serde(rename_all = "camelCase")]
    struct PromptMessage<'a> {
        source_message_id: &'a str,
        sender: &'a str,
        to: &'a [String],
        sent_at: &'a str,
        is_new: bool,
        body_text: &'a str,
    }
    let prompt_messages: Vec<PromptMessage<'_>> = messages
        .iter()
        .map(|message| PromptMessage {
            source_message_id: &message.id,
            sender: &message.sender,
            to: &message.recipients[..message.recipients.len().min(MAX_PROMPT_RECIPIENTS)],
            sent_at: &message.sent_at,
            is_new: is_new_message(&message.sent_at, focus_from),
            body_text: &message.body_text,
        })
        .collect();
    serde_json::to_string_pretty(&ActionPrompt {
        current_time,
        user_time_zone,
        user_addresses: &user_addresses[..user_addresses.len().min(MAX_PROMPT_USER_ADDRESSES)],
        user_names: &user_names[..user_names.len().min(MAX_PROMPT_USER_NAMES)],
        user_goals: &goals[..goals.len().min(MAX_PROMPT_GOALS)],
        email_context: EmailContext {
            subject,
            messages: &prompt_messages,
        },
    })
    .map_err(display)
}

pub(super) fn parse_action_proposals(
    content: &str,
    messages: &[ActionMessageInput],
) -> Result<ActionAnalysis, String> {
    let value = decode_json_output(content, "action proposal").map_err(|error| {
        match error {
            OutputDecodeError::Oversized => {
                "The AI provider returned an oversized action proposal set"
            }
            OutputDecodeError::Empty => "The AI provider returned an empty action proposal set",
            OutputDecodeError::Malformed => {
                "The AI provider returned malformed action proposal JSON"
            }
        }
        .to_string()
    })?;
    // Structured output wraps the array in `{"proposals": [...]}`; a bare
    // array from a provider without schema support is accepted as well.
    let value = match value {
        serde_json::Value::Object(mut object)
            if object.len() == 1 && object.contains_key("proposals") =>
        {
            object.remove("proposals").unwrap_or_default()
        }
        value => value,
    };
    let serde_json::Value::Array(items) = value else {
        log::error!(
            target: "ai_analyze_thread",
            "action proposal JSON is not a proposal array"
        );
        return Err(
            "The AI provider returned action proposal JSON with an invalid schema".to_string(),
        );
    };
    validate_proposal_items(items, messages)
}

#[cfg(test)]
fn parse_thread_brief(
    content: &str,
    messages: &[ActionMessageInput],
) -> Result<ThreadBrief, String> {
    parse_thread_brief_with_time(content, messages, None)
}

fn parse_thread_brief_with_time(
    content: &str,
    messages: &[ActionMessageInput],
    current_time: Option<&str>,
) -> Result<ThreadBrief, String> {
    let value = decode_json_output(content, "thread brief").map_err(|error| {
        match error {
            OutputDecodeError::Oversized => "The AI provider returned an oversized thread brief",
            OutputDecodeError::Empty => "The AI provider returned an empty thread brief",
            OutputDecodeError::Malformed => "The AI provider returned malformed thread brief JSON",
        }
        .to_string()
    })?;
    let invalid = || {
        log::error!(target: "ai_analyze_thread", "thread brief JSON has an invalid schema");
        "The AI provider returned a thread brief with an invalid schema".to_string()
    };
    let serde_json::Value::Object(mut object) = value else {
        return Err(invalid());
    };
    // Optional scheduling context must not discard a valid summary and tasks.
    // An unverifiable offer is withheld as a whole, with a visible retry path.
    let (offered_times, offered_times_error) = match object.remove("offeredTimes") {
        None | Some(serde_json::Value::Null) => (None, None),
        Some(value) => match parse_offered_times(value, messages) {
            Ok(offer) => (offer, None),
            Err(error) => {
                log::warn!(target: "ai_analyze_thread", "withheld offered meeting times: {error}");
                (None, Some("The proposed meeting times couldn’t be verified. Use Find Times to try reading them again.".into()))
            }
        },
    };
    // kind, status, and toClose are optional, so a reply in the older
    // summary-only shape still yields a brief.
    let kind = match object.remove("kind") {
        None | Some(serde_json::Value::Null) => None,
        Some(serde_json::Value::String(kind)) if BRIEF_KINDS.contains(&kind.as_str()) => Some(kind),
        Some(_) => return Err(invalid()),
    };
    let optional_text = |value: Option<serde_json::Value>| match value {
        None | Some(serde_json::Value::Null) => Ok(None),
        Some(serde_json::Value::String(text)) => Ok(Some(text)),
        Some(_) => Err(invalid()),
    };
    let mut status = optional_text(object.remove("status"))?;
    let mut to_close = optional_text(object.remove("toClose"))?;
    let has_status_evidence = object.contains_key("statusEvidence");
    let has_closing_evidence = object.contains_key("toCloseEvidence");
    let status_evidence = brief_evidence(object.remove("statusEvidence"), messages);
    let closing_evidence = brief_evidence(object.remove("toCloseEvidence"), messages);
    if has_status_evidence && status_evidence.is_empty() {
        status = Some("The available messages did not establish the current status.".into());
    }
    if has_closing_evidence && closing_evidence.is_empty() {
        to_close = None;
    }
    let awaiting_reply = object
        .remove("awaitingReply")
        .and_then(|value| value.as_bool())
        .unwrap_or(false);
    if awaiting_reply {
        let days = messages
            .last()
            .filter(|latest| {
                status_evidence
                    .iter()
                    .any(|item| item.source_message_id == latest.id)
            })
            .and_then(|latest| {
                let now = chrono::DateTime::parse_from_rfc3339(current_time?).ok()?;
                let sent = chrono::DateTime::parse_from_rfc3339(&latest.sent_at).ok()?;
                Some(now.signed_duration_since(sent).num_days())
            });
        if let (Some(text), Some(days)) = (&mut status, days.filter(|days| *days >= 2)) {
            if !text.trim().is_empty() && kind.as_deref() != Some("fyi") {
                *text = format!(
                    "{} · No reply in {days} days",
                    text.trim_end_matches([' ', '.'])
                );
            }
        }
    }
    if object.len() != 2 {
        return Err(invalid());
    }
    let (Some(serde_json::Value::Array(summary)), Some(serde_json::Value::Array(items))) =
        (object.remove("summary"), object.remove("proposals"))
    else {
        return Err(invalid());
    };
    // An fyi thread has nothing to complete, whatever toClose says.
    let to_close = to_close.filter(|_| kind.as_deref() != Some("fyi"));
    let summary = brief_summary_text(status.as_deref(), &summary, to_close.as_deref())?;
    let mut evidence = Vec::new();
    for (claim, sources) in [(status, status_evidence), (to_close, closing_evidence)] {
        if let Some(claim) = claim.filter(|text| !text.trim().is_empty()) {
            evidence.extend(sources.into_iter().map(|source| BriefEvidence {
                claim: claim.clone(),
                source,
            }));
        }
    }
    Ok(ThreadBrief {
        summary,
        evidence,
        analysis: validate_proposal_items(items, messages)?,
        offered_times,
        offered_times_error,
    })
}

fn brief_evidence(
    value: Option<serde_json::Value>,
    messages: &[ActionMessageInput],
) -> Vec<ProposalEvidence> {
    let Some(serde_json::Value::Array(items)) = value else {
        return Vec::new();
    };
    items
        .into_iter()
        .take(3)
        .filter_map(|item| {
            let item: ProposalEvidence = serde_json::from_value(item).ok()?;
            let excerpt = item.excerpt.trim();
            (!excerpt.is_empty()
                && excerpt.chars().count() <= 300
                && messages.iter().any(|message| {
                    message.id == item.source_message_id && message.body_text.contains(excerpt)
                }))
            .then(|| ProposalEvidence {
                source_message_id: item.source_message_id,
                excerpt: excerpt.to_owned(),
            })
        })
        .collect()
}

fn parse_offered_times(
    value: serde_json::Value,
    messages: &[ActionMessageInput],
) -> Result<Option<crate::proposed_times::OfferedTimes>, String> {
    let mut offer: crate::proposed_times::OfferedTimes =
        serde_json::from_value(value).map_err(|_| "Invalid offered-time structure")?;
    crate::proposed_times::validate_times(&offer.times)?;
    if offer.times.is_empty() {
        return Ok(None);
    }
    let source = messages
        .iter()
        .find(|message| message.id == offer.source_message_id)
        .ok_or("Unknown offered-time source message")?;
    for time in &mut offer.times {
        let evidence = crate::models::ProposalEvidence {
            source_message_id: source.id.clone(),
            excerpt: time.source_text.clone(),
        };
        // Reuse proposal evidence normalization for mail wrapping, typographic
        // dashes and whitespace, while requiring this exact cited message.
        let (_, excerpt) = resolve_evidence(&evidence, std::slice::from_ref(source))?;
        time.source_text = excerpt;
    }
    crate::proposed_times::validate_times(&offer.times)?;
    Ok(Some(offer))
}

/// Normalizes a brief to the stored `- ` line format: the status line first,
/// then the summary, then what would complete the thread, then any recap of
/// earlier messages. Rejects an empty, oversized, or non-text brief. A blank
/// status or toClose counts as absent.
fn brief_summary_text(
    status: Option<&str>,
    lines: &[serde_json::Value],
    to_close: Option<&str>,
) -> Result<String, String> {
    let invalid = || "The AI provider returned an invalid thread summary".to_string();
    let status = status.map(str::trim).filter(|line| !line.is_empty());
    let to_close = to_close
        .map(|line| strip_label(line.trim(), TO_CLOSE_PREFIX))
        .filter(|line| !line.is_empty());
    if (lines.is_empty() && status.is_none()) || lines.len() > MAX_BRIEF_SUMMARY_LINES {
        return Err(invalid());
    }
    let mut body = Vec::with_capacity(lines.len());
    for line in lines {
        body.push(brief_line(line.as_str().ok_or_else(invalid)?).ok_or_else(invalid)?);
    }
    let (earlier, body): (Vec<String>, Vec<String>) = body
        .into_iter()
        .partition(|line| strip_label(line, "Earlier:").len() < line.len());
    let mut text = Vec::with_capacity(body.len() + earlier.len() + 2);
    if let Some(status) = status {
        text.push(brief_line(status).ok_or_else(invalid)?);
    }
    text.extend(body);
    if let Some(to_close) = to_close {
        text.push(format!(
            "{TO_CLOSE_PREFIX}{}",
            brief_line(to_close).ok_or_else(invalid)?
        ));
    }
    text.extend(earlier);
    Ok(text
        .iter()
        .map(|line| format!("- {line}"))
        .collect::<Vec<_>>()
        .join("\n"))
}

/// One brief line without a leading bullet the model added despite
/// instructions, or `None` when it is empty, multi-line, or oversized.
fn brief_line(line: &str) -> Option<String> {
    let line = line.trim();
    // Keep text such as "-5 degrees" that merely starts with a dash.
    let line = line
        .strip_prefix('-')
        .or_else(|| line.strip_prefix('\u{2022}'))
        .filter(|rest| rest.is_empty() || rest.starts_with(char::is_whitespace))
        .map_or(line, str::trim_start);
    (!line.is_empty()
        && !line.contains('\n')
        && line.chars().count() <= MAX_BRIEF_SUMMARY_LINE_CHARS)
        .then(|| line.to_string())
}

/// `line` without a leading `label`, matched case-insensitively.
fn strip_label<'a>(line: &'a str, label: &str) -> &'a str {
    let label = label.trim_end();
    match line.get(..label.len()) {
        Some(start) if start.eq_ignore_ascii_case(label) => line[label.len()..].trim_start(),
        _ => line,
    }
}

const MAX_SUMMARY_BULLETS: usize = 3;

struct SummaryWindowMessage<'a> {
    id: &'a str,
    sender: &'a str,
    sent_at: &'a str,
    is_new: bool,
    body_text: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RawSummaryBullet {
    text: String,
    source_message_id: String,
    excerpt: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RawThreadSummary {
    bullets: Vec<RawSummaryBullet>,
    earlier: Option<String>,
    earlier_source_message_id: Option<String>,
    earlier_excerpt: Option<String>,
}

pub(super) fn summary_output_schema() -> OutputSchema {
    OutputSchema {
        name: "thread_summary",
        description: "Short plain-text summary bullets and optional earlier-context recap, each backed by an exact message excerpt.",
        schema: json!({
            "type": "object",
            "additionalProperties": false,
            "required": ["bullets", "earlier", "earlierSourceMessageId", "earlierExcerpt"],
            "properties": {
                "bullets": {
                    "type": "array",
                    "items": {
                        "type": "object",
                        "additionalProperties": false,
                        "required": ["text", "sourceMessageId", "excerpt"],
                        "properties": {
                            "text": { "type": "string" },
                            "sourceMessageId": { "type": "string" },
                            "excerpt": { "type": "string" }
                        }
                    }
                },
                "earlier": { "type": ["string", "null"] },
                "earlierSourceMessageId": { "type": ["string", "null"] },
                "earlierExcerpt": { "type": ["string", "null"] }
            }
        }),
    }
}

fn summary_window_messages<'a>(
    messages: &'a [ThreadMessageInput],
    focus_from: Option<&str>,
) -> Vec<SummaryWindowMessage<'a>> {
    let window = &messages[messages.len().saturating_sub(MAX_MESSAGES)..];
    let bodies = focused_thread_bodies(
        window
            .iter()
            .map(|message| (message.sent_at.as_str(), message.body_text.as_str())),
        focus_from,
    );
    window
        .iter()
        .zip(bodies)
        .map(|(message, body_text)| SummaryWindowMessage {
            id: &message.id,
            sender: &message.sender,
            sent_at: &message.sent_at,
            is_new: is_new_message(&message.sent_at, focus_from),
            body_text,
        })
        .collect()
}

fn clean_summary_line(raw: &str) -> Option<String> {
    let collapsed = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    let stripped = collapsed
        .strip_prefix('-')
        .or_else(|| collapsed.strip_prefix('\u{2022}'))
        .or_else(|| collapsed.strip_prefix('*'))
        .filter(|rest| rest.is_empty() || rest.starts_with(char::is_whitespace))
        .map_or(collapsed.as_str(), str::trim_start);
    let bounded: String = stripped
        .chars()
        .take(MAX_BRIEF_SUMMARY_LINE_CHARS)
        .collect();
    let trimmed = bounded.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_string())
}

fn verify_summary_excerpt(
    source_message_id: &str,
    raw_excerpt: &str,
    subject: &str,
    messages: &[SummaryWindowMessage<'_>],
    want_new: bool,
) -> bool {
    if raw_excerpt.trim().is_empty() {
        return false;
    }
    let cited = messages
        .iter()
        .filter(|m| m.is_new == want_new && m.id == source_message_id);
    let others = messages
        .iter()
        .filter(|m| m.is_new == want_new && m.id != source_message_id);
    if cited
        .chain(others)
        .any(|m| find_normalized_case_insensitive(&m.body_text, raw_excerpt).is_some())
    {
        return true;
    }
    want_new
        && messages
            .iter()
            .filter(|m| m.is_new)
            .all(|m| m.body_text.trim().is_empty())
        && find_normalized_case_insensitive(subject, raw_excerpt).is_some()
}

fn parse_and_verify_summary(
    content: &str,
    subject: &str,
    messages: &[SummaryWindowMessage<'_>],
) -> Result<String, String> {
    let value = decode_json_output(content, "thread summary").map_err(|error| {
        match error {
            OutputDecodeError::Oversized => "The AI provider returned an oversized summary",
            OutputDecodeError::Empty => "The AI provider returned an empty summary",
            OutputDecodeError::Malformed => "The AI provider returned malformed summary JSON",
        }
        .to_string()
    })?;
    let parsed: RawThreadSummary = serde_json::from_value(value)
        .map_err(|_| "The AI provider returned a summary with an invalid schema".to_string())?;

    let mut lines = Vec::new();
    for bullet in parsed.bullets.into_iter().take(MAX_SUMMARY_BULLETS) {
        let Some(text) = clean_summary_line(&bullet.text) else {
            continue;
        };
        if !verify_summary_excerpt(
            bullet.source_message_id.trim(),
            &bullet.excerpt,
            subject,
            messages,
            true,
        ) {
            continue;
        }
        lines.push(format!("- {text}"));
    }

    if lines.is_empty() {
        return Err("The AI provider returned an unverified summary".to_string());
    }

    if messages.iter().any(|m| !m.is_new) {
        if let (Some(earlier_raw), Some(earlier_id), Some(earlier_excerpt)) = (
            parsed.earlier.as_deref(),
            parsed.earlier_source_message_id.as_deref(),
            parsed.earlier_excerpt.as_deref(),
        ) {
            if let Some(cleaned) = clean_summary_line(earlier_raw) {
                let without_prefix = strip_label(&cleaned, "Earlier:").trim();
                if !without_prefix.is_empty()
                    && verify_summary_excerpt(
                        earlier_id.trim(),
                        earlier_excerpt,
                        subject,
                        messages,
                        false,
                    )
                {
                    lines.push(format!("- Earlier: {without_prefix}"));
                }
            }
        }
    }

    Ok(lines.join("\n"))
}

pub async fn summarize(request: SummarizeRequest, api_key: &str) -> Result<String, String> {
    let focus_from = request.focus_from.as_deref();
    let window = summary_window_messages(&request.messages, focus_from);
    let prompt = format_summary_prompt(&request.subject, &window);
    let content = call_provider_reply(
        AiCall {
            feature: crate::ai::manifest::Feature::Summary,
            provider: request.provider,
            model: &request.model,
            endpoint: request.endpoint.as_deref(),
            system_prompt: SYSTEM_PROMPT,
            prompt: &prompt,
            max_tokens: TEXT_OUTPUT_TOKENS,
            temperature: 0.2,
            schema: Some(&summary_output_schema()),
            api_key,
        },
        request.reasoning,
    )
    .await?
    .content;
    parse_and_verify_summary(&content, &request.subject, &window)
}

fn format_summary_prompt(subject: &str, window: &[SummaryWindowMessage<'_>]) -> String {
    let messages: Vec<_> = window
        .iter()
        .map(|message| {
            json!({
                "sourceMessageId": message.id,
                "sender": message.sender,
                "sentAt": message.sent_at,
                "isNew": message.is_new,
                "bodyText": message.body_text.trim(),
            })
        })
        .collect();
    json!({"emailContext": {
        "subject": super::context::truncate_chars(subject, MAX_BODY_CHARS),
        "messages": messages,
    }})
    .to_string()
}

/// Builds structured email context with shorter bodies for background messages.
#[cfg(test)]
pub(super) fn build_summary_prompt(
    subject: &str,
    messages: &[ThreadMessageInput],
    focus_from: Option<&str>,
) -> String {
    let window = summary_window_messages(messages, focus_from);
    format_summary_prompt(subject, &window)
}

#[cfg(test)]
#[path = "brief_tests.rs"]
mod tests;
