//! Stage 2: drafting (`docs/mcp-server-design.md`, Stage 2 table). Every
//! write goes through [`crate::correspondence::Correspondence`] so drafts
//! autosave, push to the provider's Drafts, and use the same conflict
//! handling as composer edits. All tools require `ReadOrganize`.

use super::{check_id, fail, map_db_error, ok, organize_access_ok, parse, ToolReturn};
use crate::correspondence::{plain_text_html, Draft, Request};
use crate::db::mcp::McpActivityOutcome;
use crate::mcp::host::ToolContext;
use crate::mcp::policy;
use crate::mcp::schema::{
    CreateDraftIn, CreateDraftOut, DiscardDraftIn, DiscardDraftOut, DraftDetail, ListSnippetsOut,
    SnippetSummary, UpdateDraftIn, UpdateDraftOut,
};
use crate::signatures::utf16_byte_offset;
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
        "Create a draft for a new message (mode `new`) or a reply, reply-all, or forward of a message. Omitting `body` keeps the quoted reply or forward text that Create builds; `body` is what you write above the quoted message. `bodyFormat: \"markdown\"` renders Markdown to HTML.",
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
        "Replace a draft's recipients, subject, or body. `body` replaces what was written above the signature and quoted message, or the whole body when the draft has no signature. Takes the revision the assistant last saw and refuses a stale one without writing.",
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
            Err(fail(message, outcome, account, thread_id, draft_id))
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
        if subject.len() > policy::MAX_DRAFT_SUBJECT_BYTES {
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
    if recipients > policy::MAX_DRAFT_RECIPIENTS_BYTES {
        return Err(fail(
            "recipients are too long",
            McpActivityOutcome::Refused,
            None,
            None,
            None,
        ));
    }
    if let Some(body) = body {
        if body.len() > policy::MAX_DRAFT_BODY_BYTES {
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
    // One left-to-right pass: at each position try a code span, then
    // `**strong**`, then `*em*`, then a `[label](url)` link, and otherwise
    // emit one escaped char. Escaping happens as text is emitted, so a
    // URL's `&` is escaped once and its `*` never becomes emphasis.
    let mut out = String::new();
    let mut rest = text;
    // A search that found no closing delimiter disables that delimiter
    // for the rest of this call, so input with thousands of unmatched
    // delimiters stays linear instead of quadratic.
    let mut no_code = false;
    let mut no_strong = false;
    let mut no_em = false;
    let mut no_link = false;
    // A `[` that reached a `](…)` whose URL doesn't qualify fails for
    // every earlier `[` too, since they all find the same `](`. Links stay
    // off while `rest` is longer than this.
    let mut link_blocked_above = usize::MAX;
    while !rest.is_empty() {
        if !no_code && rest.starts_with('`') {
            match rest[1..].find('`') {
                Some(end) if end > 0 => {
                    out.push_str("<code>");
                    out.push_str(&escape_html(&rest[1..1 + end]));
                    out.push_str("</code>");
                    rest = &rest[end + 2..];
                    continue;
                }
                Some(_) => {}
                None => no_code = true,
            }
        }
        if !no_strong && rest.starts_with("**") {
            match rest[2..].find("**") {
                Some(end) if end > 0 => {
                    out.push_str("<strong>");
                    out.push_str(&inline_markdown(&rest[2..2 + end]));
                    out.push_str("</strong>");
                    rest = &rest[end + 4..];
                    continue;
                }
                Some(_) => {}
                None => no_strong = true,
            }
        }
        if !no_em && rest.starts_with('*') {
            match rest[1..].find('*') {
                Some(end) if end > 0 => {
                    out.push_str("<em>");
                    out.push_str(&inline_markdown(&rest[1..1 + end]));
                    out.push_str("</em>");
                    rest = &rest[end + 2..];
                    continue;
                }
                Some(_) => {}
                None => no_em = true,
            }
        }
        if !no_link && rest.len() <= link_blocked_above && rest.starts_with('[') {
            if let Some(remaining) =
                try_inline_link(rest, &mut out, &mut no_link, &mut link_blocked_above)
            {
                rest = remaining;
                continue;
            }
        }
        // Nothing matched here: one escaped char and advance.
        let Some(ch) = rest.chars().next() else {
            break;
        };
        push_escaped_char(&mut out, ch);
        rest = &rest[ch.len_utf8()..];
    }
    out
}

fn push_escaped_char(out: &mut String, ch: char) {
    match ch {
        '&' => out.push_str("&amp;"),
        '<' => out.push_str("&lt;"),
        '>' => out.push_str("&gt;"),
        '"' => out.push_str("&quot;"),
        _ => out.push(ch),
    }
}

/// Tries to read a `[label](url)` link at the start of `rest`. On a
/// match pushes the anchor (the label rendered inline, the href escaped
/// exactly once) and returns the remainder after `)`. Returns `None`
/// when this position is not a link; when no `](` or `)` remains at all,
/// disables links for this call, and when the URL doesn't qualify,
/// disables them until past its `](`.
fn try_inline_link<'a>(
    rest: &'a str,
    out: &mut String,
    no_link: &mut bool,
    blocked_above: &mut usize,
) -> Option<&'a str> {
    let after = &rest[1..];
    let mid = match after.find("](") {
        Some(mid) => mid,
        None => {
            *no_link = true;
            return None;
        }
    };
    let label = &after[..mid];
    let url_and_rest = &after[mid + 2..];
    let close = match url_and_rest.find(')') {
        Some(close) => close,
        None => {
            *no_link = true;
            return None;
        }
    };
    let url = &url_and_rest[..close];
    let qualifies = (url.starts_with("http://") || url.starts_with("https://"))
        && !url.chars().any(|c| c.is_whitespace())
        && !url.contains(['<', '>', '"', '`']);
    if !qualifies {
        // Every `[` before this `](` would reach the same URL.
        *blocked_above = url_and_rest.len() + 1;
        return None;
    }
    out.push_str("<a href=\"");
    out.push_str(&escape_href(url));
    out.push_str("\">");
    out.push_str(&inline_markdown(label));
    out.push_str("</a>");
    Some(&url_and_rest[close + 1..])
}

fn escape_href(url: &str) -> String {
    url.replace('&', "&amp;")
        .replace('"', "&quot;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// Places the assistant's authored text above the draft's quoted history
/// and signature, modeled on `HandoffSeed::apply`: the authored text goes
/// first, the signature stays after it, and the quoted history is kept.
/// `replace_authored` is false on create, where the tail is the whole
/// existing body, and true on update, where the tail starts at the
/// signature boundary (or is empty when the draft has no signature).
/// A bad stored offset returns an error for the caller to refuse with;
/// it never panics.
fn apply_authored_body(
    draft: &mut Draft,
    authored_text: &str,
    authored_html: &str,
    replace_authored: bool,
) -> Result<(), String> {
    let offsets = draft
        .signature
        .as_ref()
        .map(|signature| (signature.text_offset, signature.html_offset));
    let (tail_text, tail_html) = if replace_authored {
        match offsets {
            Some((text_offset, html_offset)) => {
                let text_byte = utf16_byte_offset(&draft.body, text_offset)?;
                let html_byte = utf16_byte_offset(&draft.body_html, html_offset)?;
                (
                    draft.body[text_byte..].to_string(),
                    draft.body_html[html_byte..].to_string(),
                )
            }
            None => (String::new(), String::new()),
        }
    } else {
        (draft.body.clone(), draft.body_html.clone())
    };
    let tail_html = if !tail_html.trim().is_empty() {
        tail_html
    } else if !tail_text.is_empty() {
        plain_text_html(&tail_text)
    } else {
        String::new()
    };
    draft.body = format!("{authored_text}{tail_text}");
    draft.body_html = format!("{authored_html}{tail_html}");
    if let Some(signature) = &mut draft.signature {
        signature.text_offset = authored_text.encode_utf16().count();
        signature.html_offset = authored_html.encode_utf16().count();
    }
    Ok(())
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
            let authored_html = if format == "markdown" {
                markdown_to_html(body)
            } else {
                plain_text_html(body)
            };
            if let Err(error) = apply_authored_body(&mut draft, body, &authored_html, false) {
                return fail(
                    error,
                    McpActivityOutcome::Refused,
                    Some(&draft.account),
                    draft.thread_id.as_deref(),
                    Some(&draft.id),
                );
            }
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
        let authored_html = if format == "markdown" {
            markdown_to_html(body)
        } else {
            plain_text_html(body)
        };
        if let Err(error) = apply_authored_body(&mut draft, body, &authored_html, true) {
            return fail(
                error,
                McpActivityOutcome::Refused,
                Some(&draft.account),
                draft.thread_id.as_deref(),
                Some(&input.draft_id),
            );
        }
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
    use super::{apply_authored_body, markdown_to_html, validate_draft_lengths};
    use crate::correspondence::{plain_text_html, Draft};

    #[test]
    fn plain_text_html_escapes_and_breaks_lines() {
        assert_eq!(plain_text_html("a\nb"), "a<br>b");
        assert_eq!(plain_text_html("<b>&"), "&lt;b&gt;&amp;");
    }

    fn reply_draft_with_signature(body: &str, body_html: &str) -> Draft {
        serde_json::from_value(serde_json::json!({
            "id": "d1", "revision": 3, "account": "me@example.com", "mode": "reply",
            "sourceId": "m1", "threadId": "me@example.com:t1", "replyId": "r1", "references": [],
            "to": "other@example.com", "cc": "", "bcc": "", "subject": "Re: Hi",
            "body": body, "bodyHtml": body_html, "attachments": [], "updatedAt": 0,
            "signature": {"id": "s", "name": "S", "html": "<p>S</p>", "text": "S",
                "automatic": true, "htmlOffset": 0, "textOffset": 0}
        }))
        .unwrap()
    }

    #[test]
    fn create_prepends_authored_and_keeps_quoted_history() {
        let mut draft = reply_draft_with_signature("\n\nOn Mon, Other wrote:\n> hello", "");
        let authored = "Thanks!";
        let authored_html = plain_text_html(authored);
        apply_authored_body(&mut draft, authored, &authored_html, false).unwrap();
        assert!(
            draft.body.starts_with("Thanks!"),
            "authored text comes first: {:?}",
            draft.body
        );
        assert!(draft.body.contains("wrote:"));
        assert!(draft.body.contains("> hello"));
        assert!(draft.body_html.contains("wrote:"), "{}", draft.body_html);
        assert!(
            draft.body_html.contains("&gt; hello"),
            "{}",
            draft.body_html
        );
        let signature = draft.signature.unwrap();
        assert_eq!(signature.text_offset, authored.encode_utf16().count());
        assert_eq!(signature.html_offset, authored_html.encode_utf16().count());
        assert_eq!(signature.text_offset, "Thanks!".encode_utf16().count());
    }

    #[test]
    fn update_replaces_only_the_authored_part_and_keeps_history() {
        let mut draft = reply_draft_with_signature(
            "First\n\nOn Mon, Other wrote:\n> hello",
            "First<br><br>On Mon, Other wrote:<br>&gt; hello",
        );
        {
            let signature = draft.signature.as_mut().unwrap();
            signature.text_offset = "First".encode_utf16().count();
            signature.html_offset = "First".encode_utf16().count();
        }
        apply_authored_body(&mut draft, "Second", &plain_text_html("Second"), true).unwrap();
        assert_eq!(draft.body, "Second\n\nOn Mon, Other wrote:\n> hello");
        assert!(draft.body.contains("wrote:"));
        assert!(draft.body_html.contains("wrote:"), "{}", draft.body_html);
        let signature = draft.signature.unwrap();
        assert_eq!(signature.text_offset, "Second".encode_utf16().count());
        assert_eq!(signature.html_offset, "Second".encode_utf16().count());
    }

    #[test]
    fn update_without_signature_replaces_the_whole_body() {
        let mut draft = reply_draft_with_signature("old body", "old body");
        draft.signature = None;
        apply_authored_body(&mut draft, "new", "new", true).unwrap();
        assert_eq!(draft.body, "new");
        assert_eq!(draft.body_html, "new");
    }

    #[test]
    fn bad_signature_offset_errors_instead_of_panicking() {
        let mut draft = reply_draft_with_signature("short", "short");
        draft.signature.as_mut().unwrap().text_offset = 1_000;
        assert!(apply_authored_body(&mut draft, "x", "x", true).is_err());
    }

    #[test]
    fn draft_lengths_hold_below_at_and_above_the_limits() {
        use crate::mcp::policy;
        assert_eq!(policy::MAX_DRAFT_SUBJECT_BYTES, 998);
        assert_eq!(policy::MAX_DRAFT_RECIPIENTS_BYTES, 32_000);
        assert_eq!(policy::MAX_DRAFT_BODY_BYTES, 2 * 1024 * 1024);

        let subject = |len: usize| Some("s".repeat(len));
        assert!(validate_draft_lengths(&None, &None, &None, &subject(997), &None).is_ok());
        assert!(validate_draft_lengths(&None, &None, &None, &subject(998), &None).is_ok());
        assert!(validate_draft_lengths(&None, &None, &None, &subject(999), &None).is_err());

        let to = |len: usize| Some("t".repeat(len));
        assert!(validate_draft_lengths(&to(31_999), &None, &None, &None, &None).is_ok());
        assert!(validate_draft_lengths(&to(32_000), &None, &None, &None, &None).is_ok());
        assert!(validate_draft_lengths(&to(32_001), &None, &None, &None, &None).is_err());

        let body = |len: usize| Some("b".repeat(len));
        assert!(validate_draft_lengths(&None, &None, &None, &None, &body(2_097_151)).is_ok());
        assert!(validate_draft_lengths(&None, &None, &None, &None, &body(2_097_152)).is_ok());
        assert!(validate_draft_lengths(&None, &None, &None, &None, &body(2_097_153)).is_err());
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

    #[test]
    fn markdown_single_pass_escapes_once_and_keeps_code_literal() {
        // `&` in a URL is escaped exactly once.
        assert_eq!(
            markdown_to_html("[x](https://example.com/?a=1&b=2)"),
            "<p><a href=\"https://example.com/?a=1&amp;b=2\">x</a></p>"
        );
        // Code span bodies stay literal.
        assert_eq!(markdown_to_html("`a*b*c`"), "<p><code>a*b*c</code></p>");
        // A `*` in a URL stays in the href.
        let html = markdown_to_html("[x](https://example.com/a*b)");
        assert!(html.contains("href=\"https://example.com/a*b\""), "{html}");
        assert!(!html.contains("<em>"), "{html}");
        // javascript: and data: stay literal text.
        for input in [
            "Click [here](javascript:alert(1))",
            "Click [here](data:text/html;base64,AAA)",
        ] {
            let html = markdown_to_html(input);
            assert!(!html.contains("href="), "{input}: {html}");
            assert!(!html.contains("<a "), "{input}: {html}");
        }
        // `<script>` is escaped in every position.
        for input in [
            "<script>alert(1)</script>",
            "a <script> b",
            "`<script>`",
            "**<script>**",
            "[<script>](https://example.com)",
            "[x](https://example.com/<script>)",
        ] {
            let html = markdown_to_html(input);
            assert!(!html.contains("<script>"), "{input}: {html}");
            assert!(html.contains("&lt;script&gt;"), "{input}: {html}");
        }
    }

    #[test]
    fn markdown_refused_link_blocks_only_brackets_before_it() {
        // Many `[` before one refused URL all reach the same `](`; the
        // renderer gives up on them at once and stays linear.
        let input = format!("{}](javascript:x)", "[".repeat(200_000));
        let html = markdown_to_html(&input);
        assert!(!html.contains("href="));
        // A good link after a refused one still renders.
        let html = markdown_to_html("[bad](javascript:x) and [good](https://example.com)");
        assert!(html.contains("[bad](javascript:x)"), "{html}");
        assert!(
            html.contains("<a href=\"https://example.com\">good</a>"),
            "{html}"
        );
    }

    #[test]
    fn markdown_unmatched_delimiters_render_without_going_quadratic() {
        for delimiter in ["[", "*", "`"] {
            let input = delimiter.repeat(200_000);
            let html = markdown_to_html(&input);
            assert!(html.starts_with("<p>"), "{delimiter} opens a paragraph");
            assert!(html.ends_with("</p>"), "{delimiter} closes the paragraph");
            assert!(html.contains(delimiter), "{delimiter} stays literal");
        }
    }
}
