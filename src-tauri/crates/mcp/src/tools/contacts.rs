//! Contacts and local Mail Trust MCP tools (bead `threestrands-4xt.3`,
//! `docs/agent-domain-tools-design.md` Domain 3): `get_contact_timeline`,
//! `list_keep_in_touch`, `get_sender_history`, and `get_message_trust`.
//!
//! The two contact tools honor `contacts_enabled`; the two mail tools do
//! not (they are ordinary mail reads). Every tool scopes strictly to the
//! visible accounts: the timeline filters accounts in SQL before paging,
//! sender history refuses a hidden account, and message trust refuses a
//! message whose owning account is hidden exactly like a missing message.
//!
//! `get_message_trust` is cached-only: it reads
//! `database.message_trust(...)` and nothing else, so it triggers no
//! verification, DNS, certificate, or provider fetch
//! (`docs/mail-safety-invariants.md`).

use super::{
    check_id, fail, input_schema, map_db_error, ok, output_schema, parse, read_access_ok,
    read_annotations, scoped_accounts, ToolReturn, UNTRUSTED_GUARD,
};
use crate::db::mcp::McpActivityOutcome;
use crate::mcp::host::ToolContext;
use crate::mcp::policy;
use crate::models::{ContactProfile, ContactTimelineItem, SenderHistory};
use crate::sender_trust::{AuthenticationVerdicts, MessageTrust, SmimeCertificate, SmimeVerdict};
use rmcp::model::{JsonObject, Tool};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

// ---- schemas (self-contained in this module) ------------------------------

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct GetContactTimelineIn {
    pub contact_id: String,
    pub account_id: Option<String>,
    pub limit: Option<i64>,
    pub offset: Option<i64>,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ContactTimelineItemView {
    pub thread_id: String,
    pub account_id: String,
    pub contact_email: String,
    pub subject: String,
    pub snippet: String,
    pub sent_at: String,
    pub labels: Vec<String>,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct GetContactTimelineOut {
    pub items: Vec<ContactTimelineItemView>,
    pub has_more: bool,
}

#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ListKeepInTouchIn {
    pub limit: Option<i64>,
    pub offset: Option<i64>,
}

/// Keep-in-touch reminder settings as a contact listing returns them.
#[derive(Debug, Clone, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct KeepInTouchView {
    pub interval_days: Option<i64>,
    pub started_at: Option<String>,
    pub snoozed_until: Option<String>,
    pub snoozed_at: Option<String>,
    pub last_touch_at: Option<String>,
}

/// One keep-in-touch contact. `photoData` is deliberately absent: a photo
/// is large enough to push a page past the tool-response byte bound.
#[derive(Debug, Clone, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct KeepInTouchContactView {
    pub id: String,
    pub display_name: Option<String>,
    pub role: Option<String>,
    pub company: Option<String>,
    pub phone: Option<String>,
    pub location: Option<String>,
    pub bio: Option<String>,
    pub notes: Option<String>,
    pub links: Vec<String>,
    pub favorite: bool,
    pub addresses: Vec<String>,
    pub sent_count: i64,
    pub received_count: i64,
    pub last_interacted_at: Option<String>,
    pub birthday: Option<String>,
    pub keep_in_touch: KeepInTouchView,
    pub keep_in_touch_due_at: Option<String>,
    pub time_zone: Option<String>,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ListKeepInTouchOut {
    pub contacts: Vec<KeepInTouchContactView>,
    pub has_more: bool,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct GetSenderHistoryIn {
    pub account_id: String,
    pub email: String,
    pub limit: Option<i64>,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct SenderThreadView {
    pub thread_id: String,
    pub subject: String,
    pub snippet: String,
    pub sent_at: String,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct SenderHistoryView {
    pub received_count: i64,
    pub read_count: i64,
    pub first_at: Option<String>,
    pub last_sent_at: Option<String>,
    pub recent_received_at: Vec<String>,
    pub inbox_thread_ids: Vec<String>,
    pub threads: Vec<SenderThreadView>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct GetMessageTrustIn {
    pub message_id: String,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct AuthenticationVerdictsView {
    pub spf: Option<String>,
    pub dkim: Option<String>,
    pub dmarc: Option<String>,
    pub dkim_domains: Vec<String>,
    pub spf_domains: Vec<String>,
    pub dkim_aligned: bool,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct SmimeCertificateView {
    pub subject: String,
    pub issuer: String,
    pub san_emails: Vec<String>,
    pub not_before: String,
    pub not_after: String,
    pub sha256_fingerprint: String,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct SmimeVerdictView {
    pub kind: String,
    pub status: String,
    pub certificate: Option<SmimeCertificateView>,
    pub digest_algorithm: Option<String>,
    pub signature_algorithm: Option<String>,
    pub signing_time: Option<String>,
    pub verified_at: Option<String>,
    pub provisional: bool,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct MessageTrustView {
    pub from_domain: String,
    pub authentication: Option<AuthenticationVerdictsView>,
    pub reply_to: Option<String>,
    pub smime: Option<SmimeVerdictView>,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct GetMessageTrustOut {
    pub available: bool,
    pub trust: Option<MessageTrustView>,
}

// ---- definitions -----------------------------------------------------------

fn define_get_contact_timeline() -> Tool {
    define_read(
        "get_contact_timeline",
        "Read one contact's conversation timeline, newest first, scoped to the visible accounts (or one visible accountId).",
        input_schema::<GetContactTimelineIn>(),
        output_schema::<GetContactTimelineOut>(),
    )
}

fn define_list_keep_in_touch() -> Tool {
    define_read(
        "list_keep_in_touch",
        "List saved contacts with keep-in-touch reminders or birthdays, soonest reminder first. Contact photos are omitted.",
        input_schema::<ListKeepInTouchIn>(),
        output_schema::<ListKeepInTouchOut>(),
    )
}

fn define_get_sender_history() -> Tool {
    define_read(
        "get_sender_history",
        "Read one account's stored history with a sender address: counts, inbox conversations, and the newest conversations outside Trash.",
        input_schema::<GetSenderHistoryIn>(),
        output_schema::<SenderHistoryView>(),
    )
}

fn define_get_message_trust() -> Tool {
    define_read(
        "get_message_trust",
        "Read a message's cached sender-trust signals (From domain, Reply-To, and any stored DKIM or S/MIME verdicts) from local storage only. Nothing is verified or fetched.",
        input_schema::<GetMessageTrustIn>(),
        output_schema::<GetMessageTrustOut>(),
    )
}

crate::mcp_handler!(handle_get_contact_timeline, get_contact_timeline);
crate::mcp_handler!(handle_list_keep_in_touch, list_keep_in_touch);
crate::mcp_handler!(handle_get_sender_history, get_sender_history);
crate::mcp_handler!(handle_get_message_trust, get_message_trust);

pub(super) const TOOLS: &[super::ToolSpec] = &[
    crate::mcp_tool_spec!(
        "get_contact_timeline",
        define_get_contact_timeline,
        handle_get_contact_timeline
    ),
    crate::mcp_tool_spec!(
        "list_keep_in_touch",
        define_list_keep_in_touch,
        handle_list_keep_in_touch
    ),
    crate::mcp_tool_spec!(
        "get_sender_history",
        define_get_sender_history,
        handle_get_sender_history
    ),
    crate::mcp_tool_spec!(
        "get_message_trust",
        define_get_message_trust,
        handle_get_message_trust
    ),
];

fn define_read(
    name: &'static str,
    description: &str,
    input: JsonObject,
    output: JsonObject,
) -> Tool {
    Tool::new(
        name,
        format!("{description} {UNTRUSTED_GUARD}"),
        std::sync::Arc::new(input),
    )
    .with_raw_output_schema(std::sync::Arc::new(output))
    .with_annotations(read_annotations(false))
}

// ---- helpers ---------------------------------------------------------------

/// The two contact tools honor the Settings → Connected Assistants toggle;
/// the two mail tools do not check it.
fn contacts_enabled(context: &ToolContext) -> Result<(), ToolReturn> {
    if context.settings_snapshot().contacts_enabled {
        Ok(())
    } else {
        Err(fail(
            "contacts are turned off in Settings → Connected Assistants",
            McpActivityOutcome::Refused,
            None,
            None,
            None,
        ))
    }
}

fn db_fail(error: crate::AppError) -> ToolReturn {
    let (message, outcome) = map_db_error(error);
    fail(message, outcome, None, None, None)
}

fn refused(message: impl Into<String>) -> ToolReturn {
    fail(message, McpActivityOutcome::Refused, None, None, None)
}

fn timeline_item_view(item: ContactTimelineItem) -> ContactTimelineItemView {
    ContactTimelineItemView {
        thread_id: item.thread_id,
        account_id: item.account_id,
        contact_email: item.contact_email,
        subject: item.subject,
        snippet: item.snippet,
        sent_at: item.sent_at,
        labels: item.labels,
    }
}

fn keep_in_touch_contact_view(profile: ContactProfile) -> KeepInTouchContactView {
    // `photo_data` is dropped here, on purpose: the view has no such field.
    KeepInTouchContactView {
        id: profile.id,
        display_name: profile.display_name,
        role: profile.role,
        company: profile.company,
        phone: profile.phone,
        location: profile.location,
        bio: profile.bio,
        notes: profile.notes,
        links: profile.links,
        favorite: profile.favorite,
        addresses: profile.addresses,
        sent_count: profile.sent_count,
        received_count: profile.received_count,
        last_interacted_at: profile.last_interacted_at,
        birthday: profile.birthday,
        keep_in_touch: KeepInTouchView {
            interval_days: profile.keep_in_touch.interval_days,
            started_at: profile.keep_in_touch.started_at,
            snoozed_until: profile.keep_in_touch.snoozed_until,
            snoozed_at: profile.keep_in_touch.snoozed_at,
            last_touch_at: profile.keep_in_touch.last_touch_at,
        },
        keep_in_touch_due_at: profile.keep_in_touch_due_at,
        time_zone: profile.time_zone,
    }
}

fn sender_history_view(history: SenderHistory) -> SenderHistoryView {
    SenderHistoryView {
        received_count: history.received_count,
        read_count: history.read_count,
        first_at: history.first_at,
        last_sent_at: history.last_sent_at,
        recent_received_at: history.recent_received_at,
        inbox_thread_ids: history.inbox_thread_ids,
        threads: history
            .threads
            .into_iter()
            .map(|thread| SenderThreadView {
                thread_id: thread.thread_id,
                subject: thread.subject,
                snippet: thread.snippet,
                sent_at: thread.sent_at,
            })
            .collect(),
    }
}

fn authentication_view(verdicts: AuthenticationVerdicts) -> AuthenticationVerdictsView {
    AuthenticationVerdictsView {
        spf: verdicts.spf,
        dkim: verdicts.dkim,
        dmarc: verdicts.dmarc,
        dkim_domains: verdicts.dkim_domains,
        spf_domains: verdicts.spf_domains,
        dkim_aligned: verdicts.dkim_aligned,
    }
}

fn smime_certificate_view(certificate: SmimeCertificate) -> SmimeCertificateView {
    SmimeCertificateView {
        subject: certificate.subject,
        issuer: certificate.issuer,
        san_emails: certificate.san_emails,
        not_before: certificate.not_before,
        not_after: certificate.not_after,
        sha256_fingerprint: certificate.sha256_fingerprint,
    }
}

fn smime_view(verdict: SmimeVerdict) -> SmimeVerdictView {
    SmimeVerdictView {
        kind: verdict.kind,
        status: verdict.status,
        certificate: verdict.certificate.map(smime_certificate_view),
        digest_algorithm: verdict.digest_algorithm,
        signature_algorithm: verdict.signature_algorithm,
        signing_time: verdict.signing_time,
        verified_at: verdict.verified_at,
        provisional: verdict.provisional,
    }
}

fn message_trust_view(trust: MessageTrust) -> MessageTrustView {
    MessageTrustView {
        from_domain: trust.from_domain,
        authentication: trust.authentication.map(authentication_view),
        reply_to: trust.reply_to,
        smime: trust.smime.map(smime_view),
    }
}

/// A sender address is client input: blank, over-long, whitespace-bearing,
/// or not `local@domain` with exactly one `@` refuses without a database lookup.
fn check_email(email: &str) -> Result<(), ToolReturn> {
    let trimmed = email.trim();
    let valid_parts = trimmed.split_once('@').is_some_and(|(local, domain)| {
        !local.is_empty()
            && !domain.is_empty()
            && !domain.contains('@')
            && !trimmed.chars().any(char::is_whitespace)
    });
    if trimmed.is_empty() || trimmed.chars().count() > 320 || !valid_parts {
        return Err(refused("email must be a valid email address"));
    }
    Ok(())
}

// ---- dispatch --------------------------------------------------------------

pub async fn dispatch(
    context: &ToolContext,
    name: &str,
    arguments: Option<JsonObject>,
) -> ToolReturn {
    match TOOLS.iter().find(|spec| spec.name == name) {
        Some(spec) => (spec.handler)(context, arguments).await,
        None => fail(
            format!("unknown tool: {name}"),
            McpActivityOutcome::Refused,
            None,
            None,
            None,
        ),
    }
}

// ---- get_contact_timeline ----------------------------------------------------

async fn get_contact_timeline(context: &ToolContext, arguments: Option<JsonObject>) -> ToolReturn {
    if let Err(ret) = read_access_ok(context) {
        return ret;
    }
    if let Err(ret) = contacts_enabled(context) {
        return ret;
    }
    let input: GetContactTimelineIn = match parse(arguments) {
        Ok(input) => input,
        Err(ret) => return ret,
    };
    if let Err(ret) = check_id("contactId", &input.contact_id) {
        return ret;
    }
    let scoped = match scoped_accounts(context, input.account_id.clone()).await {
        Ok(scoped) => scoped,
        Err(ret) => return ret,
    };
    let limit = policy::page_size(input.limit);
    let offset = input.offset.unwrap_or(0).clamp(0, i64::MAX) as usize;
    // One past the page, so `hasMore` is exact. At the page maximum this
    // asks for 101 rows, which `interaction_threads` allows (its clamp is
    // 101), so a full page never reports `hasMore: false` by clamping.
    let fetch = limit.saturating_add(1);
    let database = context.database.clone();
    let contact_id = input.contact_id.clone();
    let items = match crate::run_database_task(move || {
        database.contact_timeline_for_accounts(&contact_id, offset, fetch, &scoped)
    })
    .await
    {
        Ok(items) => items,
        Err(error) => return db_fail(error),
    };
    let has_more = items.len() > limit;
    let items: Vec<ContactTimelineItemView> = items
        .into_iter()
        .take(limit)
        .map(timeline_item_view)
        .collect();
    let count = items.len() as i64;
    ok(
        GetContactTimelineOut { items, has_more },
        input.account_id.as_deref(),
        None,
        None,
        Some(count),
    )
}

// ---- list_keep_in_touch ------------------------------------------------------

async fn list_keep_in_touch(context: &ToolContext, arguments: Option<JsonObject>) -> ToolReturn {
    if let Err(ret) = read_access_ok(context) {
        return ret;
    }
    if let Err(ret) = contacts_enabled(context) {
        return ret;
    }
    let input: ListKeepInTouchIn = match parse(arguments) {
        Ok(input) => input,
        Err(ret) => return ret,
    };
    let limit = policy::page_size(input.limit);
    let offset = input.offset.unwrap_or(0).clamp(0, i64::MAX) as usize;
    let database = context.database.clone();
    let profiles = match crate::run_database_task(move || database.list_keep_in_touch()).await {
        Ok(profiles) => profiles,
        Err(error) => return db_fail(error),
    };
    let total = profiles.len();
    let has_more = offset.saturating_add(limit) < total;
    let contacts: Vec<KeepInTouchContactView> = profiles
        .into_iter()
        .skip(offset)
        .take(limit)
        .map(keep_in_touch_contact_view)
        .collect();
    let count = contacts.len() as i64;
    ok(
        ListKeepInTouchOut { contacts, has_more },
        None,
        None,
        None,
        Some(count),
    )
}

// ---- get_sender_history ------------------------------------------------------

async fn get_sender_history(context: &ToolContext, arguments: Option<JsonObject>) -> ToolReturn {
    if let Err(ret) = read_access_ok(context) {
        return ret;
    }
    let input: GetSenderHistoryIn = match parse(arguments) {
        Ok(input) => input,
        Err(ret) => return ret,
    };
    // A requested account must be visible; a hidden one is refused here
    // without ever reading its history.
    let scoped = match scoped_accounts(context, Some(input.account_id.clone())).await {
        Ok(scoped) => scoped,
        Err(ret) => return ret,
    };
    let Some(account_id) = scoped.into_iter().next() else {
        return fail(
            "account not visible",
            McpActivityOutcome::Refused,
            Some(&input.account_id),
            None,
            None,
        );
    };
    if let Err(ret) = check_email(&input.email) {
        return ret;
    }
    let limit = input
        .limit
        .unwrap_or(crate::db::MAX_SENDER_THREADS as i64)
        .clamp(1, crate::db::MAX_SENDER_THREADS as i64) as usize;
    let database = context.database.clone();
    let email = input.email.clone();
    let history_account = account_id.clone();
    let history = match crate::run_database_task(move || {
        database.sender_history(&history_account, &email, limit)
    })
    .await
    {
        Ok(history) => history,
        Err(error) => return db_fail(error),
    };
    let view = sender_history_view(history);
    let count = view.threads.len() as i64;
    ok(view, Some(&account_id), None, None, Some(count))
}

// ---- get_message_trust -------------------------------------------------------

async fn get_message_trust(context: &ToolContext, arguments: Option<JsonObject>) -> ToolReturn {
    if let Err(ret) = read_access_ok(context) {
        return ret;
    }
    let input: GetMessageTrustIn = match parse(arguments) {
        Ok(input) => input,
        Err(ret) => return ret,
    };
    if let Err(ret) = check_id("messageId", &input.message_id) {
        return ret;
    }
    // Visibility first: a message in a hidden account (or no message at
    // all) refuses as "message not found", leaking nothing about which.
    let database = context.database.clone();
    let message_id = input.message_id.clone();
    let account_id =
        match crate::run_database_task(move || database.message_account_id(&message_id)).await {
            Ok(account_id) => account_id,
            Err(error) => return db_fail(error),
        };
    let account_id = match account_id {
        Some(account_id) if context.is_account_visible(&account_id).await => account_id,
        _ => {
            return fail(
                "message not found",
                McpActivityOutcome::Refused,
                None,
                None,
                None,
            )
        }
    };
    // Cached-only: `message_trust` reads the stored payload and stored
    // verdicts. It never verifies, fetches, or touches the network.
    let database = context.database.clone();
    let message_id = input.message_id.clone();
    let trust = match crate::run_database_task(move || database.message_trust(&message_id)).await {
        Ok(trust) => trust,
        Err(error) => return db_fail(error),
    };
    let available = trust.is_some();
    let count = i64::from(available);
    let view = trust.map(message_trust_view);
    ok(
        GetMessageTrustOut {
            available,
            trust: view,
        },
        Some(&account_id),
        None,
        None,
        Some(count),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::mcp::{McpAccessLevel, McpSettings};
    use crate::db::{
        StoredSmimeCertificate, StoredSmimeSigner, StoredSmimeVerification, StoredVerification,
    };
    use crate::mime::{MimeHeader, MimePart, RawMessage};
    use crate::models::{ContactProfile, SaveContactRequest};
    use rmcp::model::ContentBlock;
    use std::collections::BTreeSet;
    use std::sync::{Arc, RwLock};

    const VISIBLE: &str = "you@example.com";
    const SECOND: &str = "other@example.com";
    const HIDDEN: &str = "hidden@example.com";
    const JANE: &str = "jane@example.com";

    fn new_db() -> Arc<crate::db::Database> {
        Arc::new(crate::db::Database::open_memory())
    }

    fn context(
        database: Arc<crate::db::Database>,
        visible: Option<BTreeSet<String>>,
        contacts_enabled: bool,
    ) -> ToolContext {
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
        ToolContext {
            database,
            correspondence,
            auth_config: crate::auth::AuthConfig::default(),
            recording: None,
            events: None,
            replicated_sync: None,
            settings: Arc::new(RwLock::new(McpSettings {
                enabled: true,
                access_level: McpAccessLevel::ReadOnly,
                visible_accounts: visible,
                contacts_enabled,
                ..Default::default()
            })),
            client_name: Arc::new(RwLock::new("ContactsTest".to_string())),
            client_version: Arc::new(RwLock::new("test".to_string())),
            session_id: "contacts-session".to_string(),
            approvals: Arc::new(crate::mcp::approval::ApprovalRegistry::new()),
            tool_call_permits: Arc::new(tokio::sync::Semaphore::new(
                crate::mcp::policy::MAX_CONCURRENT_TOOL_CALLS,
            )),
            session_auth: Arc::new(RwLock::new(crate::mcp::host::SessionAuth::Interactive)),
        }
    }

    fn visible_set(accounts: &[&str]) -> Option<BTreeSet<String>> {
        Some(
            accounts
                .iter()
                .map(|account| (*account).to_string())
                .collect(),
        )
    }

    async fn call(
        context: &ToolContext,
        name: &str,
        args: serde_json::Value,
    ) -> super::super::ToolReturn {
        let object = args.as_object().cloned().unwrap_or_default();
        dispatch(context, name, Some(object)).await
    }

    fn structured(ret: &super::super::ToolReturn) -> serde_json::Value {
        ret.result
            .structured_content
            .clone()
            .unwrap_or_else(|| panic!("expected structured content, got {:?}", ret.result))
    }

    fn error_text(ret: &super::super::ToolReturn) -> String {
        ret.result
            .content
            .iter()
            .map(|block| match block {
                ContentBlock::Text(text) => text.text.clone(),
                other => format!("{other:?}"),
            })
            .collect::<Vec<String>>()
            .join("\n")
    }

    fn assert_refused(ret: &super::super::ToolReturn) {
        assert_eq!(ret.result.is_error, Some(true), "{}", error_text(ret));
        assert_eq!(ret.outcome, McpActivityOutcome::Refused);
    }

    fn assert_ok(ret: &super::super::ToolReturn) {
        assert_ne!(ret.result.is_error, Some(true), "{}", error_text(ret));
    }

    fn save_contact(
        db: &crate::db::Database,
        name: &str,
        email: &str,
        birthday: Option<&str>,
    ) -> ContactProfile {
        db.save_contact_profile(&SaveContactRequest {
            id: None,
            display_name: Some(name.into()),
            role: None,
            company: None,
            phone: None,
            location: None,
            bio: None,
            notes: None,
            links: vec![],
            photo_data: None,
            favorite: false,
            addresses: vec![email.into()],
            birthday: birthday.map(Into::into),
            keep_in_touch: None,
            time_zone: None,
        })
        .unwrap()
    }

    /// One message from Jane to `account`, indexing a `received` interaction
    /// for the contact timeline.
    fn seed_from_jane(db: &crate::db::Database, account: &str, id: &str, thread: &str, date: &str) {
        db.adopt_account(account).unwrap();
        let mut message = crate::db::test_support::message(id, thread, date, "hello jane");
        message.from = format!("Jane <{JANE}>");
        message.to = vec![account.into()];
        db.upsert_thread(account, &[message]).unwrap();
    }

    fn timeline_ids(page: &serde_json::Value) -> Vec<String> {
        page["items"]
            .as_array()
            .expect("items array")
            .iter()
            .filter_map(|item| item["threadId"].as_str().map(str::to_string))
            .collect()
    }

    #[tokio::test]
    async fn contact_timeline_hides_hidden_accounts_and_paginates_across_visible() {
        let db = new_db();
        let jane = save_contact(&db, "Jane", JANE, None);
        // The hidden threads are the newest and oldest overall; filtering
        // in SQL before paging keeps them out of every page.
        seed_from_jane(&db, HIDDEN, "h-new", "hidden-new", "2026-09-20T12:00:00Z");
        seed_from_jane(&db, VISIBLE, "v1", "v-one", "2026-09-10T12:00:00Z");
        seed_from_jane(&db, SECOND, "v2", "v-two", "2026-09-09T12:00:00Z");
        seed_from_jane(&db, VISIBLE, "v3", "v-three", "2026-09-08T12:00:00Z");
        seed_from_jane(&db, HIDDEN, "h-old", "hidden-old", "2026-09-01T12:00:00Z");
        let context = context(db.clone(), visible_set(&[VISIBLE, SECOND]), true);

        let first = call(
            &context,
            "get_contact_timeline",
            serde_json::json!({ "contactId": jane.id, "limit": 2, "offset": 0 }),
        )
        .await;
        assert_ok(&first);
        let page = structured(&first);
        assert_eq!(
            timeline_ids(&page),
            vec![format!("{VISIBLE}:v-one"), format!("{SECOND}:v-two")],
            "{page}"
        );
        assert_eq!(page["hasMore"], true, "{page}");
        assert!(!page.to_string().contains(HIDDEN), "{page}");

        let second = call(
            &context,
            "get_contact_timeline",
            serde_json::json!({ "contactId": jane.id, "limit": 2, "offset": 2 }),
        )
        .await;
        assert_ok(&second);
        let page = structured(&second);
        assert_eq!(
            timeline_ids(&page),
            vec![format!("{VISIBLE}:v-three")],
            "{page}"
        );
        assert_eq!(page["hasMore"], false, "{page}");

        // One visible account scopes the timeline to that account only.
        let scoped = call(
            &context,
            "get_contact_timeline",
            serde_json::json!({ "contactId": jane.id, "accountId": SECOND }),
        )
        .await;
        assert_ok(&scoped);
        let page = structured(&scoped);
        assert_eq!(
            timeline_ids(&page),
            vec![format!("{SECOND}:v-two")],
            "{page}"
        );
        assert_eq!(page["hasMore"], false, "{page}");

        // A hidden requested account is refused, never searched.
        let hidden = call(
            &context,
            "get_contact_timeline",
            serde_json::json!({ "contactId": jane.id, "accountId": HIDDEN }),
        )
        .await;
        assert_refused(&hidden);
        assert!(
            error_text(&hidden).contains("account not visible"),
            "{}",
            error_text(&hidden)
        );
    }

    #[tokio::test]
    async fn contact_timeline_at_the_page_maximum_still_reports_has_more() {
        let db = new_db();
        let jane = save_contact(&db, "Jane", JANE, None);
        for index in 0..101usize {
            let month = 1 + index / 28;
            let day = 1 + index % 28;
            let date = format!("2026-{month:02}-{day:02}T12:00:00Z");
            seed_from_jane(
                &db,
                VISIBLE,
                &format!("m{index:03}"),
                &format!("t{index:03}"),
                &date,
            );
        }
        let context = context(db.clone(), None, true);

        let first = call(
            &context,
            "get_contact_timeline",
            serde_json::json!({ "contactId": jane.id, "limit": 100, "offset": 0 }),
        )
        .await;
        assert_ok(&first);
        let page = structured(&first);
        assert_eq!(
            page["items"].as_array().expect("items").len(),
            100,
            "{page}"
        );
        assert_eq!(page["hasMore"], true, "{page}");
        assert_eq!(
            page["items"][0]["threadId"],
            format!("{VISIBLE}:t100"),
            "{page}"
        );

        let rest = call(
            &context,
            "get_contact_timeline",
            serde_json::json!({ "contactId": jane.id, "limit": 100, "offset": 100 }),
        )
        .await;
        assert_ok(&rest);
        let page = structured(&rest);
        assert_eq!(page["items"].as_array().expect("items").len(), 1, "{page}");
        assert_eq!(page["hasMore"], false, "{page}");
    }

    #[tokio::test]
    async fn contact_timeline_respects_the_toggle_and_an_empty_visible_set() {
        let db = new_db();
        let jane = save_contact(&db, "Jane", JANE, None);
        seed_from_jane(&db, VISIBLE, "v1", "v-one", "2026-09-10T12:00:00Z");

        let off = context(db.clone(), None, false);
        let refused = call(
            &off,
            "get_contact_timeline",
            serde_json::json!({ "contactId": jane.id }),
        )
        .await;
        assert_refused(&refused);
        assert!(
            error_text(&refused).contains("contacts are turned off"),
            "{}",
            error_text(&refused)
        );

        let none_visible = context(db.clone(), visible_set(&[]), true);
        let empty = call(
            &none_visible,
            "get_contact_timeline",
            serde_json::json!({ "contactId": jane.id }),
        )
        .await;
        assert_ok(&empty);
        let page = structured(&empty);
        assert_eq!(page["items"], serde_json::json!([]), "{page}");
        assert_eq!(page["hasMore"], false, "{page}");
    }

    #[tokio::test]
    async fn list_keep_in_touch_paginates_and_omits_photo_data() {
        let db = new_db();
        // Birthday-only contacts have no due date, so the list orders them
        // by display name: Ada, Ben, Cid.
        let ada = save_contact(&db, "Ada", "ada@example.com", Some("01-01"));
        save_contact(&db, "Ben", "ben@example.com", Some("02-02"));
        save_contact(&db, "Cid", "cid@example.com", Some("03-03"));
        save_contact(&db, "Ned", "ned@example.com", None);
        // A stored photo must never reach the tool response.
        db.test_connection()
            .unwrap()
            .execute(
                "UPDATE contacts SET photo_data = ?1 WHERE id = ?2",
                rusqlite::params!["PHOTO_DATA_MARKER", ada.id],
            )
            .unwrap();
        let off = context(db.clone(), None, false);
        let context = context(db.clone(), None, true);

        let first = call(
            &context,
            "list_keep_in_touch",
            serde_json::json!({ "limit": 2, "offset": 0 }),
        )
        .await;
        assert_ok(&first);
        let page = structured(&first);
        let names: Vec<&str> = page["contacts"]
            .as_array()
            .expect("contacts")
            .iter()
            .filter_map(|contact| contact["displayName"].as_str())
            .collect();
        assert_eq!(names, vec!["Ada", "Ben"], "{page}");
        assert_eq!(page["hasMore"], true, "{page}");
        let serialized = page.to_string();
        assert!(!serialized.contains("photoData"), "{serialized}");
        assert!(!serialized.contains("PHOTO_DATA_MARKER"), "{serialized}");

        let second = call(
            &context,
            "list_keep_in_touch",
            serde_json::json!({ "limit": 2, "offset": 2 }),
        )
        .await;
        assert_ok(&second);
        let page = structured(&second);
        let names: Vec<&str> = page["contacts"]
            .as_array()
            .expect("contacts")
            .iter()
            .filter_map(|contact| contact["displayName"].as_str())
            .collect();
        assert_eq!(names, vec!["Cid"], "{page}");
        assert_eq!(page["hasMore"], false, "{page}");

        let refused = call(&off, "list_keep_in_touch", serde_json::json!({})).await;
        assert_refused(&refused);
        assert!(
            error_text(&refused).contains("contacts are turned off"),
            "{}",
            error_text(&refused)
        );
    }

    fn seed_from_sender(
        db: &crate::db::Database,
        account: &str,
        id: &str,
        thread: &str,
        date: &str,
        sender: &str,
        labels: &[&str],
    ) {
        db.adopt_account(account).unwrap();
        let mut message = crate::db::test_support::message(id, thread, date, "body");
        message.from = format!("Sender <{sender}>");
        message.to = vec![account.into()];
        message.labels = labels.iter().map(|label| (*label).to_string()).collect();
        db.upsert_thread(account, &[message]).unwrap();
    }

    #[tokio::test]
    async fn sender_history_refuses_hidden_and_bad_email_and_ignores_the_toggle() {
        let db = new_db();
        seed_from_sender(
            &db,
            VISIBLE,
            "n1",
            "news-1",
            "2026-09-01T09:00:00Z",
            "news@launch.example",
            &["INBOX"],
        );
        seed_from_sender(
            &db,
            VISIBLE,
            "n2",
            "news-2",
            "2026-09-02T09:00:00Z",
            "news@launch.example",
            &["INBOX", "UNREAD"],
        );
        seed_from_sender(
            &db,
            HIDDEN,
            "h1",
            "hidden-news",
            "2026-09-03T09:00:00Z",
            "news@launch.example",
            &["INBOX"],
        );
        // The user's own reply anchors `lastSentAt`.
        let mut reply =
            crate::db::test_support::message("r1", "reply", "2026-09-04T09:00:00Z", "thanks");
        reply.from = VISIBLE.into();
        reply.to = vec!["news@launch.example".into()];
        db.upsert_thread(VISIBLE, &[reply]).unwrap();

        let off = context(db.clone(), visible_set(&[VISIBLE]), false);
        let context = context(db.clone(), visible_set(&[VISIBLE]), true);
        let history = call(
            &context,
            "get_sender_history",
            serde_json::json!({ "accountId": VISIBLE, "email": " News@Launch.example " }),
        )
        .await;
        assert_ok(&history);
        let page = structured(&history);
        assert_eq!(page["receivedCount"], 2, "{page}");
        assert_eq!(page["readCount"], 1, "{page}");
        assert_eq!(page["firstAt"], "2026-09-01T09:00:00Z", "{page}");
        assert_eq!(page["lastSentAt"], "2026-09-04T09:00:00Z", "{page}");
        assert_eq!(
            page["inboxThreadIds"],
            serde_json::json!([format!("{VISIBLE}:news-2"), format!("{VISIBLE}:news-1")]),
            "{page}"
        );
        assert_eq!(
            page["threads"].as_array().expect("threads").len(),
            2,
            "{page}"
        );
        assert_eq!(
            page["threads"][0]["threadId"],
            format!("{VISIBLE}:news-2"),
            "{page}"
        );

        // The limit clamps the thread list, not the counts.
        let limited = call(
            &context,
            "get_sender_history",
            serde_json::json!({ "accountId": VISIBLE, "email": "news@launch.example", "limit": 1 }),
        )
        .await;
        assert_ok(&limited);
        let page = structured(&limited);
        assert_eq!(page["receivedCount"], 2, "{page}");
        assert_eq!(
            page["threads"].as_array().expect("threads").len(),
            1,
            "{page}"
        );

        // Oversized limits clamp to the sender-thread maximum.
        let clamped = call(
            &context,
            "get_sender_history",
            serde_json::json!({ "accountId": VISIBLE, "email": "news@launch.example", "limit": 10000 }),
        )
        .await;
        assert_ok(&clamped);
        assert_eq!(
            structured(&clamped)["threads"]
                .as_array()
                .expect("threads")
                .len(),
            2
        );

        let hidden = call(
            &context,
            "get_sender_history",
            serde_json::json!({ "accountId": HIDDEN, "email": "news@launch.example" }),
        )
        .await;
        assert_refused(&hidden);
        assert!(
            error_text(&hidden).contains("account not visible"),
            "{}",
            error_text(&hidden)
        );

        for email in [
            "",
            "   ",
            "not-an-address",
            "@",
            "a@",
            "@b",
            "a@b@c",
            "a b@example.com",
        ] {
            let bad = call(
                &context,
                "get_sender_history",
                serde_json::json!({ "accountId": VISIBLE, "email": email }),
            )
            .await;
            assert_refused(&bad);
        }
        let overlong = format!("{}@example.com", "a".repeat(320));
        let bad = call(
            &context,
            "get_sender_history",
            serde_json::json!({ "accountId": VISIBLE, "email": overlong }),
        )
        .await;
        assert_refused(&bad);

        // A mail read: the contacts toggle does not gate it.
        let still = call(
            &off,
            "get_sender_history",
            serde_json::json!({ "accountId": VISIBLE, "email": "news@launch.example" }),
        )
        .await;
        assert_ok(&still);
        assert_eq!(structured(&still)["receivedCount"], 2);
    }

    /// A message whose cached payload carries headers (and a forged
    /// `Authentication-Results`, which must attest nothing on its own).
    fn seed_trust_message(
        db: &crate::db::Database,
        account: &str,
        id: &str,
        thread: &str,
        from: &str,
        reply_to: Option<&str>,
    ) {
        db.adopt_account(account).unwrap();
        let mut headers = vec![
            MimeHeader {
                name: "From".into(),
                value: from.into(),
            },
            MimeHeader {
                name: "Authentication-Results".into(),
                value: "forged.example; dkim=pass header.d=forged.example; spf=pass; dmarc=pass"
                    .into(),
            },
        ];
        if let Some(reply_to) = reply_to {
            headers.push(MimeHeader {
                name: "Reply-To".into(),
                value: reply_to.into(),
            });
        }
        let raw = RawMessage {
            id: id.into(),
            thread_id: thread.into(),
            label_ids: vec!["INBOX".into()],
            snippet: String::new(),
            internal_date: String::new(),
            payload: MimePart {
                headers,
                ..MimePart::default()
            },
            smime_unwrapped: false,
            decode_body_charset: false,
        };
        let mut message =
            crate::db::test_support::message(id, thread, "2026-10-01T00:00:00Z", "body");
        message.from = from.into();
        message.to = vec![account.into()];
        message.metadata_json = serde_json::to_string(&raw).unwrap();
        db.upsert_thread(account, &[message]).unwrap();
    }

    fn store_trust_verdicts(db: &crate::db::Database, message_id: &str) {
        db.store_verification(
            message_id,
            &StoredVerification {
                dkim_summary: "aligned_pass".into(),
                dkim_neutral_reason: None,
                dmarc: Some("pass".into()),
                from_domain: Some("launch.example".into()),
                signer_domains: vec!["launch.example".into()],
                signatures: "[]".into(),
                one_click_url: None,
                verified_at: "2026-10-01T00:00:00Z".into(),
            },
        )
        .unwrap();
        let signers = serde_json::to_string(&[StoredSmimeSigner {
            status: "trusted".into(),
            certificate: Some(StoredSmimeCertificate {
                subject: "CN=News Signer".into(),
                issuer: "CN=Example CA".into(),
                san_emails: vec!["news@launch.example".into()],
                not_before: "2026-01-01T00:00:00Z".into(),
                not_after: "2027-01-01T00:00:00Z".into(),
                sha256_fingerprint: "abc123".into(),
            }),
            digest_algorithm: Some("SHA-256".into()),
            signature_algorithm: Some("RSASSA-PKCS1-v1_5".into()),
            signing_time: Some("2026-09-30T00:00:00Z".into()),
        }])
        .unwrap();
        db.store_smime_verification(
            message_id,
            &StoredSmimeVerification {
                kind: "detachedSigned".into(),
                status: "trusted".into(),
                signers,
                verified_at: "2026-10-01T01:00:00Z".into(),
            },
        )
        .unwrap();
    }

    #[tokio::test]
    async fn message_trust_reads_only_cached_verdicts_and_hides_other_accounts() {
        let db = new_db();
        seed_trust_message(
            &db,
            VISIBLE,
            "trust-1",
            "trust-thread",
            "news@launch.example",
            Some("desk@elsewhere.example"),
        );
        store_trust_verdicts(&db, "trust-1");
        seed_trust_message(
            &db,
            HIDDEN,
            "trust-hidden",
            "hidden-thread",
            "news@launch.example",
            None,
        );
        store_trust_verdicts(&db, "trust-hidden");
        // A visible message whose payload was never cached.
        {
            let mut bare = crate::db::test_support::message(
                "trust-bare",
                "bare-thread",
                "2026-10-01T00:00:00Z",
                "body",
            );
            bare.from = "news@launch.example".into();
            bare.to = vec![VISIBLE.into()];
            db.upsert_thread(VISIBLE, &[bare]).unwrap();
        }
        let off = context(db.clone(), visible_set(&[VISIBLE]), false);
        let context = context(db.clone(), visible_set(&[VISIBLE]), true);

        let read = call(
            &context,
            "get_message_trust",
            serde_json::json!({ "messageId": "trust-1" }),
        )
        .await;
        assert_ok(&read);
        let page = structured(&read);
        assert_eq!(page["available"], true, "{page}");
        let trust = &page["trust"];
        assert_eq!(trust["fromDomain"], "launch.example", "{page}");
        assert_eq!(trust["replyTo"], "desk@elsewhere.example", "{page}");
        // Stored verdict only: the forged header attests nothing, the
        // stored DKIM/DMARC verdict does.
        assert_eq!(
            trust["authentication"]["spf"],
            serde_json::Value::Null,
            "{page}"
        );
        assert_eq!(trust["authentication"]["dkim"], "pass", "{page}");
        assert_eq!(trust["authentication"]["dmarc"], "pass", "{page}");
        assert_eq!(
            trust["authentication"]["dkimDomains"],
            serde_json::json!(["launch.example"]),
            "{page}"
        );
        assert_eq!(
            trust["authentication"]["spfDomains"],
            serde_json::json!([]),
            "{page}"
        );
        assert_eq!(trust["authentication"]["dkimAligned"], true, "{page}");
        assert_eq!(trust["smime"]["kind"], "detachedSigned", "{page}");
        assert_eq!(trust["smime"]["status"], "trusted", "{page}");
        assert_eq!(trust["smime"]["digestAlgorithm"], "SHA-256", "{page}");
        assert_eq!(
            trust["smime"]["signatureAlgorithm"], "RSASSA-PKCS1-v1_5",
            "{page}"
        );
        assert_eq!(
            trust["smime"]["signingTime"], "2026-09-30T00:00:00Z",
            "{page}"
        );
        assert_eq!(
            trust["smime"]["verifiedAt"], "2026-10-01T01:00:00Z",
            "{page}"
        );
        assert_eq!(trust["smime"]["provisional"], false, "{page}");
        assert_eq!(
            trust["smime"]["certificate"]["subject"], "CN=News Signer",
            "{page}"
        );
        assert_eq!(
            trust["smime"]["certificate"]["issuer"], "CN=Example CA",
            "{page}"
        );
        assert_eq!(
            trust["smime"]["certificate"]["sanEmails"],
            serde_json::json!(["news@launch.example"]),
            "{page}"
        );
        assert_eq!(
            trust["smime"]["certificate"]["sha256Fingerprint"], "abc123",
            "{page}"
        );

        // Hidden and missing are indistinguishable.
        let hidden = call(
            &context,
            "get_message_trust",
            serde_json::json!({ "messageId": "trust-hidden" }),
        )
        .await;
        let missing = call(
            &context,
            "get_message_trust",
            serde_json::json!({ "messageId": "trust-missing" }),
        )
        .await;
        assert_refused(&hidden);
        assert_refused(&missing);
        assert_eq!(error_text(&hidden), "message not found");
        assert_eq!(error_text(&missing), "message not found");

        let blank = call(
            &context,
            "get_message_trust",
            serde_json::json!({ "messageId": "   " }),
        )
        .await;
        assert_refused(&blank);

        // No cached payload: available is false and trust is null.
        let bare = call(
            &context,
            "get_message_trust",
            serde_json::json!({ "messageId": "trust-bare" }),
        )
        .await;
        assert_ok(&bare);
        let page = structured(&bare);
        assert_eq!(page["available"], false, "{page}");
        assert_eq!(page["trust"], serde_json::Value::Null, "{page}");

        // A mail read: the contacts toggle does not gate it.
        let still = call(
            &off,
            "get_message_trust",
            serde_json::json!({ "messageId": "trust-1" }),
        )
        .await;
        assert_ok(&still);
        assert_eq!(structured(&still)["available"], true);
    }
}
