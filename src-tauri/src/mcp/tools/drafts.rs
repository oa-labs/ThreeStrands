//! Stage 2: drafting (`docs/mcp-server-design.md`, Stage 2 table). Every
//! write goes through [`crate::correspondence::Correspondence`] so drafts
//! autosave, push to the provider's Drafts, and use the same conflict
//! handling as composer edits. All tools require `ReadOrganize`.

use super::{check_id, fail, map_db_error, ok, organize_access_ok, parse, ToolReturn};
use crate::correspondence::{Draft, Request};
use crate::db::mcp::McpActivityOutcome;
use crate::mcp::host::ToolContext;
use crate::mcp::policy;
use crate::mcp::schema::{
    CreateDraftIn, CreateDraftOut, DiscardDraftIn, DiscardDraftOut, DraftDetail, ListSnippetsOut,
    SnippetSummary, UpdateDraftIn, UpdateDraftOut,
};
use rmcp::model::{JsonObject, Tool};

// ---- definitions ----------------------------------------------------------

pub fn tool_definitions() -> Vec<Tool> {
    vec![
        define_create(),
        define_update(),
        define_discard(),
        define_list_snippets(),
    ]
}

const KNOWN_TOOLS: &[&str] = &[
    "create_draft",
    "update_draft",
    "discard_draft",
    "list_snippets",
];

pub fn is_known_tool(name: &str) -> bool {
    KNOWN_TOOLS.contains(&name)
}

fn define_create() -> Tool {
    Tool::new(
        "create_draft",
        "Create a draft for a new message (mode `new`) or a reply, reply-all, or forward of a message. Omitting `body` keeps the quoted reply or forward text that Create builds; providing `body` replaces the body. `bodyFormat: \"markdown\"` renders Markdown to HTML.",
        std::sync::Arc::new(obj_schema(
            serde_json::json!({
                "mode": { "type": "string" },
                "threadId": { "type": "string" },
                "messageId": { "type": "string" },
                "accountId": { "type": "string" },
                "from": { "type": "string" },
                "to": { "type": "string" },
                "cc": { "type": "string" },
                "bcc": { "type": "string" },
                "subject": { "type": "string" },
                "body": { "type": "string" },
                "bodyFormat": { "type": "string" },
            }),
            &["mode"],
        )),
    )
    .with_raw_output_schema(std::sync::Arc::new(obj_schema(
        serde_json::json!({ "draft": draft_detail_schema() }),
        &["draft"],
    )))
    .with_annotations(super::organize_annotations(false, false))
}

fn define_update() -> Tool {
    Tool::new(
        "update_draft",
        "Replace a draft's recipients, subject, or body. Takes the revision the assistant last saw and refuses a stale one without writing.",
        std::sync::Arc::new(obj_schema(
            serde_json::json!({
                "draftId": { "type": "string" },
                "expectedRevision": { "type": "integer" },
                "to": { "type": "string" },
                "cc": { "type": "string" },
                "bcc": { "type": "string" },
                "subject": { "type": "string" },
                "body": { "type": "string" },
                "bodyFormat": { "type": "string" },
            }),
            &["draftId", "expectedRevision"],
        )),
    )
    .with_raw_output_schema(std::sync::Arc::new(obj_schema(
        serde_json::json!({ "draft": draft_detail_schema() }),
        &["draft"],
    )))
    .with_annotations(super::organize_annotations(false, true))
}

fn define_discard() -> Tool {
    Tool::new(
        "discard_draft",
        "Discard a draft. The draft stays restorable from the app for an hour, as for UI discards.",
        std::sync::Arc::new(obj_schema(
            serde_json::json!({ "draftId": { "type": "string" } }),
            &["draftId"],
        )),
    )
    .with_raw_output_schema(std::sync::Arc::new(obj_schema(
        serde_json::json!({ "discardedId": { "type": "string" } }),
        &["discardedId"],
    )))
    .with_annotations(super::organize_annotations(false, true))
}

fn define_list_snippets() -> Tool {
    Tool::new(
        "list_snippets",
        "List the snippets the user can insert into drafts.",
        std::sync::Arc::new(obj_schema(serde_json::json!({}), &[])),
    )
    .with_raw_output_schema(std::sync::Arc::new(obj_schema(
        serde_json::json!({
            "snippets": { "type": "array", "items": snippet_schema() },
        }),
        &["snippets"],
    )))
    .with_annotations(
        rmcp::model::ToolAnnotations::new()
            .read_only(true)
            .destructive(false)
            .idempotent(true)
            .open_world(false),
    )
}

fn obj_schema(properties: serde_json::Value, required: &[&str]) -> JsonObject {
    let required: Vec<serde_json::Value> = required
        .iter()
        .map(|name| serde_json::Value::String((*name).to_string()))
        .collect();
    serde_json::Map::from_iter([
        ("type".to_string(), serde_json::json!("object")),
        ("properties".to_string(), properties),
        ("required".to_string(), serde_json::Value::Array(required)),
    ])
}

fn attachment_meta_schema() -> serde_json::Value {
    serde_json::json!({
        "type": "object",
        "properties": {
            "id": { "type": "string" },
            "filename": { "type": "string" },
            "mimeType": { "type": "string" },
            "size": { "type": "integer" },
        },
        "required": ["id", "filename", "mimeType", "size"],
    })
}

fn draft_detail_schema() -> serde_json::Value {
    serde_json::json!({
        "type": "object",
        "properties": {
            "id": { "type": "string" },
            "revision": { "type": "integer" },
            "account": { "type": "string" },
            "from": { "type": ["string", "null"] },
            "mode": { "type": "string" },
            "threadId": { "type": ["string", "null"] },
            "to": { "type": "string" },
            "cc": { "type": "string" },
            "bcc": { "type": "string" },
            "subject": { "type": "string" },
            "bodyText": { "type": "string" },
            "truncated": { "type": "boolean" },
            "attachments": { "type": "array", "items": attachment_meta_schema() },
            "updatedAt": { "type": "integer" },
        },
        "required": ["id", "revision", "account", "from", "mode", "threadId", "to", "cc",
            "bcc", "subject", "bodyText", "truncated", "attachments", "updatedAt"],
    })
}

fn snippet_schema() -> serde_json::Value {
    serde_json::json!({
        "type": "object",
        "properties": {
            "id": { "type": "string" },
            "name": { "type": "string" },
            "body": { "type": "string" },
            "createdAt": { "type": "string" },
        },
        "required": ["id", "name", "body", "createdAt"],
    })
}

// ---- dispatch -------------------------------------------------------------

pub async fn dispatch(
    context: &ToolContext,
    name: &str,
    arguments: Option<JsonObject>,
) -> ToolReturn {
    match name {
        "create_draft" => create_draft(context, arguments).await,
        "update_draft" => update_draft(context, arguments).await,
        "discard_draft" => discard_draft(context, arguments).await,
        "list_snippets" => list_snippets(context).await,
        other => fail(
            format!("unknown tool: {other}"),
            McpActivityOutcome::Refused,
            None,
            None,
            None,
        ),
    }
}

// ---- shared draft helpers -------------------------------------------------

fn draft_detail(draft: &Draft) -> DraftDetail {
    let (body_text, truncated) = policy::truncate_chars(&draft.body, policy::MESSAGE_BODY_CHARS);
    DraftDetail {
        attachments: draft
            .attachments
            .iter()
            .map(|attachment| crate::mcp::schema::AttachmentMeta {
                id: attachment.id.clone(),
                filename: attachment.name.clone(),
                mime_type: attachment.mime.clone(),
                size: attachment.size,
            })
            .collect(),
        id: draft.id.clone(),
        revision: draft.revision,
        account: draft.account.clone(),
        from: draft.from.clone(),
        mode: draft.mode.clone(),
        thread_id: draft.thread_id.clone(),
        to: draft.to.clone(),
        cc: draft.cc.clone(),
        bcc: draft.bcc.clone(),
        subject: draft.subject.clone(),
        body_text,
        truncated,
        updated_at: draft.updated_at,
    }
}

/// Correspondence errors whose message names a caller fix refuse the call;
/// the rest are genuine failures.
fn corr_error(message: String) -> (String, McpActivityOutcome) {
    let lower = message.to_ascii_lowercase();
    let refusal = lower.contains("changed elsewhere")
        || lower.contains("changed while preparing")
        || lower.contains("is too large")
        || lower.contains("no longer exists")
        || lower.contains("is not one of this account")
        || lower.contains("unknown compose")
        || lower.contains("select a source")
        || lower.contains("has no message-id")
        || lower.contains("only new messages can change");
    if refusal {
        (message, McpActivityOutcome::Refused)
    } else {
        (message, McpActivityOutcome::Error)
    }
}

async fn correspondence_draft(
    context: &ToolContext,
    request: Request,
    account: Option<&str>,
    draft_id: Option<&str>,
    thread_id: Option<&str>,
) -> Result<Draft, ToolReturn> {
    match context.correspondence.request(request).await {
        Ok(value) => serde_json::from_value(value).map_err(|error| {
            fail(
                format!("draft response failed: {error}"),
                McpActivityOutcome::Error,
                account,
                thread_id,
                draft_id,
            )
        }),
        Err(message) => {
            let (message, outcome) = corr_error(message);
            Err(fail(
                message,
                outcome,
                account,
                draft_id.map(|_| draft_id.unwrap_or("")),
                thread_id,
            ))
        }
    }
}

fn validate_draft_lengths(
    to: &Option<String>,
    cc: &Option<String>,
    bcc: &Option<String>,
    subject: &Option<String>,
    body: &Option<String>,
) -> Result<(), ToolReturn> {
    if let Some(subject) = subject {
        if subject.len() > 998 {
            return Err(fail(
                "subject is too long",
                McpActivityOutcome::Refused,
                None,
                None,
                None,
            ));
        }
    }
    let recipients: usize = to.as_ref().map_or(0, |s| s.len())
        + cc.as_ref().map_or(0, |s| s.len())
        + bcc.as_ref().map_or(0, |s| s.len());
    if recipients > 32_000 {
        return Err(fail(
            "recipients are too long",
            McpActivityOutcome::Refused,
            None,
            None,
            None,
        ));
    }
    if let Some(body) = body {
        if body.len() > 2 * 1024 * 1024 {
            return Err(fail(
                "body is too large",
                McpActivityOutcome::Refused,
                None,
                None,
                None,
            ));
        }
    }
    Ok(())
}

fn body_format_of(value: &Option<String>) -> Result<String, ToolReturn> {
    match value.as_deref() {
        None | Some("text") => Ok("text".to_string()),
        Some("markdown") => Ok("markdown".to_string()),
        Some(other) => Err(fail(
            format!("bodyFormat must be \"text\" or \"markdown\", got {other:?}"),
            McpActivityOutcome::Refused,
            None,
            None,
            None,
        )),
    }
}

fn plain_html(text: &str) -> String {
    escape_html(text).replace('\n', "<br>")
}

fn escape_html(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// A deliberately small Markdown subset for assistant drafts: paragraphs,
/// `#`/`##`/`###` headings, `-` lists, `**bold**`, `*italic*`, `` `code` ``,
/// and `[text](https://…)` links. Everything else stays literal text.
/// Only `http`/`https` links are rendered; anything else (including
/// `javascript:`) stays literal so a draft cannot smuggle active HTML.
fn markdown_to_html(markdown: &str) -> String {
    let mut html = String::new();
    let mut in_list = false;
    for raw in markdown.lines() {
        let line = raw.trim_end();
        let trimmed = line.trim();
        if trimmed.is_empty() {
            if in_list {
                html.push_str("</ul>");
                in_list = false;
            }
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix("### ") {
            if in_list {
                html.push_str("</ul>");
                in_list = false;
            }
            html.push_str(&format!("<h3>{}</h3>", inline_markdown(rest)));
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix("## ") {
            if in_list {
                html.push_str("</ul>");
                in_list = false;
            }
            html.push_str(&format!("<h2>{}</h2>", inline_markdown(rest)));
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix("# ") {
            if in_list {
                html.push_str("</ul>");
                in_list = false;
            }
            html.push_str(&format!("<h1>{}</h1>", inline_markdown(rest)));
            continue;
        }
        if let Some(rest) = trimmed
            .strip_prefix("- ")
            .or_else(|| trimmed.strip_prefix("* "))
        {
            if !in_list {
                html.push_str("<ul>");
                in_list = true;
            }
            html.push_str(&format!("<li>{}</li>", inline_markdown(rest)));
            continue;
        }
        if in_list {
            html.push_str("</ul>");
            in_list = false;
        }
        html.push_str(&format!("<p>{}</p>", inline_markdown(trimmed)));
    }
    if in_list {
        html.push_str("</ul>");
    }
    html
}

fn inline_markdown(text: &str) -> String {
    // Order matters: code spans first so their contents stay literal until
    // the final escape, then bold, italic, and links.
    let mut out = String::new();
    let mut rest = text;
    while let Some(start) = rest.find('`') {
        out.push_str(&escape_html(&rest[..start]));
        let after = &rest[start + 1..];
        match after.find('`') {
            Some(end) => {
                out.push_str(&format!("<code>{}</code>", escape_html(&after[..end])));
                rest = &after[end + 1..];
            }
            None => {
                out.push_str(&escape_html(&rest[start..]));
                rest = "";
                break;
            }
        }
    }
    out.push_str(&escape_html(rest));
    let out = replace_bold(&out);
    let out = replace_italic(&out);
    replace_links(&out)
}

fn replace_bold(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(start) = rest.find("**") {
        let after = &rest[start + 2..];
        match after.find("**") {
            Some(end) if end > 0 => {
                out.push_str(&rest[..start]);
                out.push_str("<strong>");
                out.push_str(&after[..end]);
                out.push_str("</strong>");
                rest = &after[end + 2..];
            }
            _ => {
                out.push_str(&rest[..start]);
                out.push_str("**");
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

fn replace_italic(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(start) = rest.find('*') {
        let after = &rest[start + 1..];
        match after.find('*') {
            Some(end) if end > 0 => {
                out.push_str(&rest[..start]);
                out.push_str("<em>");
                out.push_str(&after[..end]);
                out.push_str("</em>");
                rest = &after[end + 1..];
            }
            _ => {
                out.push_str(&rest[..start]);
                out.push_str("*");
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

fn replace_links(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(start) = rest.find('[') {
        let after = &rest[start + 1..];
        let Some(mid) = after.find("](") else {
            out.push_str(&rest[..start]);
            out.push('[');
            rest = after;
            continue;
        };
        let label = &after[..mid];
        let url_and_rest = &after[mid + 2..];
        let Some(close) = url_and_rest.find(')') else {
            out.push_str(&rest[..start]);
            out.push('[');
            rest = after;
            continue;
        };
        let url = &url_and_rest[..close];
        if (url.starts_with("http://") || url.starts_with("https://"))
            && !url.chars().any(|c| c.is_whitespace())
        {
            out.push_str(&rest[..start]);
            out.push_str(&format!("<a href=\"{}\">{}</a>", escape_href(url), label));
            rest = &url_and_rest[close + 1..];
        } else {
            out.push_str(&rest[..start]);
            out.push('[');
            rest = after;
        }
    }
    out.push_str(rest);
    out
}

fn escape_href(url: &str) -> String {
    url.replace('&', "&amp;")
        .replace('"', "&quot;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// Clamps signature offsets that a body replacement may have invalidated so
/// `Save` keeps validating. Offsets are UTF-16 units without the signature.
fn clamp_signature(draft: &mut Draft) {
    if let Some(signature) = &mut draft.signature {
        let text_units = draft.body.encode_utf16().count();
        let html_units = draft.body_html.encode_utf16().count();
        signature.text_offset = signature.text_offset.min(text_units);
        signature.html_offset = signature.html_offset.min(html_units);
    }
}

// ---- create_draft ---------------------------------------------------------

async fn create_draft(context: &ToolContext, arguments: Option<JsonObject>) -> ToolReturn {
    if let Err(ret) = organize_access_ok(context) {
        return ret;
    }
    let input: CreateDraftIn = match parse(arguments) {
        Ok(input) => input,
        Err(ret) => return ret,
    };
    if !["new", "reply", "replyAll", "forward"].contains(&input.mode.as_str()) {
        return fail(
            "mode must be \"new\", \"reply\", \"replyAll\", or \"forward\"",
            McpActivityOutcome::Refused,
            None,
            None,
            None,
        );
    }
    let format = match body_format_of(&input.body_format) {
        Ok(format) => format,
        Err(ret) => return ret,
    };
    if let Err(ret) = validate_draft_lengths(
        &input.to,
        &input.cc,
        &input.bcc,
        &input.subject,
        &input.body,
    ) {
        return ret;
    }
    if let Some(thread) = &input.thread_id {
        if let Err(ret) = check_id("thread_id", thread) {
            return ret;
        }
    }
    if let Some(message) = &input.message_id {
        if let Err(ret) = check_id("message_id", message) {
            return ret;
        }
    }
    if let Some(account) = &input.account_id {
        if let Err(ret) = check_id("account_id", account) {
            return ret;
        }
    }
    if input
        .from
        .as_ref()
        .is_some_and(|from| from.chars().count() > 1024)
    {
        return fail(
            "from is too long",
            McpActivityOutcome::Refused,
            None,
            None,
            None,
        );
    }

    let account = if input.mode == "new" {
        match &input.account_id {
            Some(account) => {
                if !context.is_account_visible(account).await {
                    return fail(
                        "account not visible",
                        McpActivityOutcome::Refused,
                        Some(account),
                        None,
                        None,
                    );
                }
                account.clone()
            }
            None => {
                let visible = context.visible_account_ids().await;
                match visible.len() {
                    1 => visible.into_iter().next().unwrap_or_default(),
                    0 => {
                        return fail(
                            "no visible accounts",
                            McpActivityOutcome::Refused,
                            None,
                            None,
                            None,
                        )
                    }
                    _ => {
                        return fail(
                            "accountId is required when more than one account is visible",
                            McpActivityOutcome::Refused,
                            None,
                            None,
                            None,
                        )
                    }
                }
            }
        }
    } else {
        match &input.thread_id {
            Some(thread_id) => {
                let Some((prefix, _)) = thread_id.split_once(':') else {
                    return fail(
                        "threadId must be in the form account:provider_thread_id",
                        McpActivityOutcome::Refused,
                        None,
                        Some(thread_id),
                        None,
                    );
                };
                if !context.is_account_visible(prefix).await {
                    return fail(
                        "thread not found",
                        McpActivityOutcome::Refused,
                        Some(prefix),
                        Some(thread_id),
                        None,
                    );
                }
                if let Some(account) = &input.account_id {
                    if account != prefix {
                        return fail(
                            "accountId does not match threadId",
                            McpActivityOutcome::Refused,
                            Some(account),
                            Some(thread_id),
                            None,
                        );
                    }
                }
                prefix.to_string()
            }
            None => match &input.account_id {
                Some(account) => {
                    if !context.is_account_visible(account).await {
                        return fail(
                            "account not visible",
                            McpActivityOutcome::Refused,
                            Some(account),
                            None,
                            None,
                        );
                    }
                    account.clone()
                }
                None => {
                    return fail(
                        "threadId is required for reply and forward drafts",
                        McpActivityOutcome::Refused,
                        None,
                        None,
                        None,
                    )
                }
            },
        }
    };

    let source_id: Option<String> = if input.mode == "new" {
        None
    } else {
        match &input.message_id {
            Some(message) => Some(message.clone()),
            None => {
                let thread_id = match &input.thread_id {
                    Some(thread) => thread.clone(),
                    None => {
                        return fail(
                            "messageId is required when threadId is not given",
                            McpActivityOutcome::Refused,
                            Some(&account),
                            None,
                            None,
                        )
                    }
                };
                let database = context.database.clone();
                let detail =
                    crate::run_database_task(move || database.get_thread(&thread_id)).await;
                match detail {
                    Ok(detail) => match detail.messages.last() {
                        Some(message) => Some(message.id.clone()),
                        None => {
                            return fail(
                                "thread has no messages to reply to",
                                McpActivityOutcome::Refused,
                                Some(&account),
                                input.thread_id.as_deref(),
                                None,
                            )
                        }
                    },
                    Err(error) => {
                        let (message, outcome) = map_db_error(error);
                        return fail(
                            message,
                            outcome,
                            Some(&account),
                            input.thread_id.as_deref(),
                            None,
                        );
                    }
                }
            }
        }
    };

    let mut draft = match correspondence_draft(
        context,
        Request::Create {
            mode: input.mode.clone(),
            source_id: source_id.clone(),
            account: Some(account.clone()),
        },
        Some(&account),
        None,
        input.thread_id.as_deref(),
    )
    .await
    {
        Ok(draft) => draft,
        Err(ret) => return ret,
    };

    if let Some(from) = &input.from {
        let trimmed = from.trim().to_string();
        let resolved = if trimmed.is_empty() {
            None
        } else {
            Some(trimmed)
        };
        draft = match correspondence_draft(
            context,
            Request::SetFrom {
                id: draft.id.clone(),
                from: resolved,
            },
            Some(&draft.account),
            Some(&draft.id),
            draft.thread_id.as_deref(),
        )
        .await
        {
            Ok(draft) => draft,
            Err(ret) => return ret,
        };
    }

    let needs_save = input.to.is_some()
        || input.cc.is_some()
        || input.bcc.is_some()
        || input.subject.is_some()
        || input.body.is_some();
    if needs_save {
        if let Some(to) = &input.to {
            draft.to = to.clone();
        }
        if let Some(cc) = &input.cc {
            draft.cc = cc.clone();
        }
        if let Some(bcc) = &input.bcc {
            draft.bcc = bcc.clone();
        }
        if let Some(subject) = &input.subject {
            draft.subject = subject.clone();
        }
        if let Some(body) = &input.body {
            draft.body = body.clone();
            draft.body_html = if format == "markdown" {
                markdown_to_html(body)
            } else {
                plain_html(body)
            };
            clamp_signature(&mut draft);
        }
        draft = match correspondence_draft(
            context,
            Request::Save {
                draft: Box::new(draft.clone()),
            },
            Some(&draft.account),
            Some(&draft.id),
            draft.thread_id.as_deref(),
        )
        .await
        {
            Ok(draft) => draft,
            Err(ret) => return ret,
        };
    }

    let detail = draft_detail(&draft);
    ok(
        CreateDraftOut { draft: detail },
        Some(&account),
        input.thread_id.as_deref(),
        Some(&draft.id),
        Some(1),
    )
}

// ---- update_draft ---------------------------------------------------------

async fn update_draft(context: &ToolContext, arguments: Option<JsonObject>) -> ToolReturn {
    if let Err(ret) = organize_access_ok(context) {
        return ret;
    }
    let input: UpdateDraftIn = match parse(arguments) {
        Ok(input) => input,
        Err(ret) => return ret,
    };
    if let Err(ret) = check_id("draft_id", &input.draft_id) {
        return ret;
    }
    let format = match body_format_of(&input.body_format) {
        Ok(format) => format,
        Err(ret) => return ret,
    };
    if let Err(ret) = validate_draft_lengths(
        &input.to,
        &input.cc,
        &input.bcc,
        &input.subject,
        &input.body,
    ) {
        return ret;
    }
    if input.to.is_none()
        && input.cc.is_none()
        && input.bcc.is_none()
        && input.subject.is_none()
        && input.body.is_none()
    {
        return fail(
            "nothing to update; set at least one of to, cc, bcc, subject, or body",
            McpActivityOutcome::Refused,
            None,
            None,
            Some(&input.draft_id),
        );
    }
    let mut draft = match correspondence_draft(
        context,
        Request::GetDraft {
            id: input.draft_id.clone(),
        },
        None,
        Some(&input.draft_id),
        None,
    )
    .await
    {
        Ok(draft) => draft,
        Err(ret) => return ret,
    };
    if !context.is_account_visible(&draft.account).await {
        return fail(
            "draft not found",
            McpActivityOutcome::Refused,
            Some(&draft.account),
            draft.thread_id.as_deref(),
            Some(&input.draft_id),
        );
    }
    if draft.revision != input.expected_revision {
        return fail(
            format!(
                "draft changed elsewhere (revision {}); reload it before editing",
                draft.revision
            ),
            McpActivityOutcome::Refused,
            Some(&draft.account),
            draft.thread_id.as_deref(),
            Some(&input.draft_id),
        );
    }
    if let Some(to) = &input.to {
        draft.to = to.clone();
    }
    if let Some(cc) = &input.cc {
        draft.cc = cc.clone();
    }
    if let Some(bcc) = &input.bcc {
        draft.bcc = bcc.clone();
    }
    if let Some(subject) = &input.subject {
        draft.subject = subject.clone();
    }
    if let Some(body) = &input.body {
        draft.body = body.clone();
        draft.body_html = if format == "markdown" {
            markdown_to_html(body)
        } else {
            plain_html(body)
        };
        clamp_signature(&mut draft);
    }
    draft = match correspondence_draft(
        context,
        Request::Save {
            draft: Box::new(draft.clone()),
        },
        Some(&draft.account),
        Some(&draft.id),
        draft.thread_id.as_deref(),
    )
    .await
    {
        Ok(draft) => draft,
        Err(ret) => return ret,
    };
    let account = draft.account.clone();
    let thread_id = draft.thread_id.clone();
    let detail = draft_detail(&draft);
    ok(
        UpdateDraftOut { draft: detail },
        Some(&account),
        thread_id.as_deref(),
        Some(&input.draft_id),
        Some(1),
    )
}

// ---- discard_draft --------------------------------------------------------

async fn discard_draft(context: &ToolContext, arguments: Option<JsonObject>) -> ToolReturn {
    if let Err(ret) = organize_access_ok(context) {
        return ret;
    }
    let input: DiscardDraftIn = match parse(arguments) {
        Ok(input) => input,
        Err(ret) => return ret,
    };
    if let Err(ret) = check_id("draft_id", &input.draft_id) {
        return ret;
    }
    let draft = match correspondence_draft(
        context,
        Request::GetDraft {
            id: input.draft_id.clone(),
        },
        None,
        Some(&input.draft_id),
        None,
    )
    .await
    {
        Ok(draft) => draft,
        Err(ret) => return ret,
    };
    if !context.is_account_visible(&draft.account).await {
        return fail(
            "draft not found",
            McpActivityOutcome::Refused,
            Some(&draft.account),
            draft.thread_id.as_deref(),
            Some(&input.draft_id),
        );
    }
    let account = draft.account.clone();
    let thread_id = draft.thread_id.clone();
    if let Err(message) = context
        .correspondence
        .request(Request::Discard {
            id: input.draft_id.clone(),
        })
        .await
    {
        let (message, outcome) = corr_error(message);
        return fail(
            message,
            outcome,
            Some(&account),
            thread_id.as_deref(),
            Some(&input.draft_id),
        );
    }
    ok(
        DiscardDraftOut {
            discarded_id: input.draft_id.clone(),
        },
        Some(&account),
        thread_id.as_deref(),
        Some(&input.draft_id),
        Some(1),
    )
}

// ---- list_snippets --------------------------------------------------------

async fn list_snippets(context: &ToolContext) -> ToolReturn {
    if let Err(ret) = organize_access_ok(context) {
        return ret;
    }
    let database = context.database.clone();
    let snippets = crate::run_database_task(move || database.list_snippets()).await;
    let snippets = match snippets {
        Ok(snippets) => snippets,
        Err(error) => {
            let (message, outcome) = map_db_error(error);
            return fail(message, outcome, None, None, None);
        }
    };
    let count = snippets.len() as i64;
    let summaries: Vec<SnippetSummary> = snippets
        .into_iter()
        .map(|snippet| SnippetSummary {
            id: snippet.id,
            name: snippet.name,
            body: snippet.body,
            created_at: snippet.created_at,
        })
        .collect();
    ok(
        ListSnippetsOut {
            snippets: summaries,
        },
        None,
        None,
        None,
        Some(count),
    )
}

#[cfg(test)]
mod tests {
    use super::{markdown_to_html, plain_html};

    #[test]
    fn plain_html_escapes_and_breaks_lines() {
        assert_eq!(plain_html("a\nb"), "a<br>b");
        assert_eq!(plain_html("<b>&"), "&lt;b&gt;&amp;");
    }

    #[test]
    fn markdown_renders_a_small_subset_safely() {
        let html = markdown_to_html("# Title\n\nHello **world** and *friend*.\n\n- one\n- two");
        assert!(html.contains("<h1>Title</h1>"), "{html}");
        assert!(html.contains("<strong>world</strong>"), "{html}");
        assert!(html.contains("<em>friend</em>"), "{html}");
        assert!(html.contains("<ul><li>one</li><li>two</li></ul>"), "{html}");
        assert!(html.contains("<p>Hello"), "{html}");

        assert_eq!(
            markdown_to_html("See [docs](https://example.com/a)"),
            "<p>See <a href=\"https://example.com/a\">docs</a></p>"
        );
        // Active schemes stay literal text.
        let active = markdown_to_html("Click [here](javascript:alert(1))");
        assert!(!active.contains("href="), "{active}");
        assert!(active.contains("[here](javascript:alert(1))"), "{active}");
        assert_eq!(
            markdown_to_html("Use `x < y`"),
            "<p>Use <code>x &lt; y</code></p>"
        );
    }
}
