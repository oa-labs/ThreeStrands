//! Output and error formatting for the JSON CLI
//! (`docs/cli-and-events-design.md`).
//!
//! `--json` pretty-prints a value as JSON; `--compact` emits the same
//! value as a single line. Error values keep the wire shape
//! `{"ok":false,"code":"...","error":"..."}` on stderr in either JSON
//! mode, and fall back to a plain `error: ...` line otherwise. The
//! default (non-JSON) mode renders concise human-readable text with a
//! generic pretty-JSON fallback for values with no dedicated
//! formatter. Every formatter reads defensively: an unexpected shape
//! degrades to the fallback instead of panicking on outside data.

use std::io::Write;

use serde_json::Value;

use crate::cli::args::{CliError, GlobalOptions};

/// Defensive human-readable formatters for the domain tools (mail,
/// drafts, tasks, notes, calendar, contacts, meetings). Each returns
/// `None` on an unexpected shape so [`render_tool_text`] falls back
/// to the generic pretty-JSON rendering.
pub(crate) mod domain;

/// Whether JSON output is wanted: `--json`, or `--compact` alone
/// (compact JSON implies JSON).
pub(crate) fn is_json_mode(globals: &GlobalOptions) -> bool {
    globals.json || globals.compact
}

fn value_str<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value.get(key).and_then(Value::as_str)
}

fn value_bool(value: &Value, key: &str) -> Option<bool> {
    value.get(key).and_then(Value::as_bool)
}

fn value_i64(value: &Value, key: &str) -> Option<i64> {
    let raw = value.get(key)?;
    raw.as_i64()
        .or_else(|| raw.as_u64().and_then(|n| i64::try_from(n).ok()))
}

fn value_array<'a>(value: &'a Value, key: &str) -> Option<&'a [Value]> {
    value.get(key).and_then(Value::as_array).map(Vec::as_slice)
}

/// Generic fallback text: pretty JSON.
pub(crate) fn render_generic_text(data: &Value) -> String {
    serde_json::to_string_pretty(data).unwrap_or_else(|_| "null".to_string())
}

/// Truncates to `max_chars` characters (counted as chars, never
/// splitting a UTF-8 sequence) with a trailing `...` marker.
fn truncate(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        text.to_string()
    } else {
        let mut out: String = text.chars().take(max_chars).collect();
        out.push_str("...");
        out
    }
}

/// One-line summary of `text`: its first line, truncated.
fn first_line_summary(text: &str, max_chars: usize) -> String {
    let first = text.lines().next().unwrap_or_default().trim();
    truncate(first, max_chars)
}

/// Writes a success value: JSON (pretty, or single-line when compact)
/// in JSON mode, otherwise the human-readable `text` (with a trailing
/// newline added when missing).
pub(crate) fn write_output(
    out: &mut dyn Write,
    globals: &GlobalOptions,
    value: &Value,
    text: &str,
) -> std::io::Result<()> {
    if is_json_mode(globals) {
        let rendered = if globals.compact {
            serde_json::to_string(value)
        } else {
            serde_json::to_string_pretty(value)
        }
        .map_err(|error| std::io::Error::new(std::io::ErrorKind::InvalidData, error))?;
        out.write_all(rendered.as_bytes())?;
        out.write_all(b"\n")
    } else if text.ends_with('\n') {
        out.write_all(text.as_bytes())
    } else {
        out.write_all(text.as_bytes())?;
        out.write_all(b"\n")
    }
}

/// Writes one CLI error to `err`: the structured
/// `{"ok":false,"code":...,"error":...}` object in JSON mode
/// (single-line when compact), else a plain `error: ...` line.
pub(crate) fn write_error(err: &mut dyn Write, error: &CliError, globals: &GlobalOptions) {
    if is_json_mode(globals) {
        let value = serde_json::json!({
            "ok": false,
            "code": error.code,
            "error": error.message,
        });
        let rendered = if globals.compact {
            serde_json::to_string(&value)
        } else {
            serde_json::to_string_pretty(&value)
        }
        .unwrap_or_else(|_| "{\"ok\":false}".to_string());
        let _ = writeln!(err, "{rendered}");
    } else {
        let _ = writeln!(err, "error: {}", error.message);
    }
}

/// `status` (`ping`) text: version, access level, token label, tool
/// count, and event topics. Falls back to pretty JSON when the shape
/// is not the ping payload.
pub(crate) fn render_ping_text(data: &Value) -> String {
    let has_ping_field = [
        "version",
        "accessLevel",
        "tokenLabel",
        "toolCount",
        "eventTopics",
    ]
    .iter()
    .any(|key| data.get(*key).is_some());
    if !data.is_object() || !has_ping_field {
        return render_generic_text(data);
    }
    let mut lines: Vec<String> = Vec::new();
    match value_str(data, "version") {
        Some(version) if !version.trim().is_empty() => {
            lines.push(format!("ThreeStrands {version}"));
        }
        _ => lines.push("ThreeStrands".to_string()),
    }
    let mut access = String::new();
    if let Some(level) = value_str(data, "accessLevel") {
        access.push_str(level);
    }
    if let Some(label) = value_str(data, "tokenLabel") {
        if !access.is_empty() {
            access.push(' ');
        }
        access.push_str(&format!("(token: {label})"));
    }
    if !access.is_empty() {
        lines.push(format!("Access: {access}"));
    }
    if let Some(count) = value_i64(data, "toolCount") {
        lines.push(format!("Tools: {count}"));
    }
    if let Some(topics) = value_array(data, "eventTopics") {
        if !topics.is_empty() {
            let names: Vec<String> = topics
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect();
            if !names.is_empty() {
                lines.push(format!("Event topics: {}", names.join(", ")));
            }
        }
    }
    lines.join("\n")
}

/// `accounts` text: one line per visible account. Falls back to
/// pretty JSON when there is no `accounts` array.
pub(crate) fn render_accounts_text(data: &Value) -> String {
    let Some(accounts) = value_array(data, "accounts") else {
        return render_generic_text(data);
    };
    if accounts.is_empty() {
        return "No accounts visible.".to_string();
    }
    let mut lines: Vec<String> = Vec::new();
    for account in accounts {
        let Some(email) = value_str(account, "email") else {
            continue;
        };
        let mut descriptors: Vec<String> = Vec::new();
        if let Some(nickname) = value_str(account, "nickname") {
            if !nickname.trim().is_empty() {
                descriptors.push(nickname.to_string());
            }
        }
        if value_bool(account, "isPrimary") == Some(true) {
            descriptors.push("primary".to_string());
        }
        let mut line = email.to_string();
        if !descriptors.is_empty() {
            line.push_str(&format!(" ({})", descriptors.join(", ")));
        }
        let mut details: Vec<String> = Vec::new();
        if let Some(provider) = value_str(account, "provider") {
            if !provider.trim().is_empty() {
                details.push(provider.to_string());
            }
        }
        if let Some(status) = value_str(account, "status") {
            if !status.trim().is_empty() {
                details.push(status.to_string());
            }
        }
        if !details.is_empty() {
            line.push_str(&format!(" — {}", details.join(", ")));
        }
        lines.push(line);
    }
    if lines.is_empty() {
        render_generic_text(data)
    } else {
        lines.join("\n")
    }
}

/// `tool list` text: one line per tool (name, read-only marker, and a
/// one-line description summary). `data` is the `list_tools` payload
/// (`{"tools":[...]}`). Falls back to pretty JSON otherwise.
pub(crate) fn render_tools_text(data: &Value) -> String {
    let Some(tools) = value_array(data, "tools") else {
        return render_generic_text(data);
    };
    if tools.is_empty() {
        return "No tools available.".to_string();
    }
    let mut lines: Vec<String> = Vec::new();
    for tool in tools {
        let Some(name) = value_str(tool, "name") else {
            continue;
        };
        let mut line = name.to_string();
        if value_bool(tool, "readOnly") == Some(true) {
            line.push_str(" (read-only)");
        }
        if let Some(description) = value_str(tool, "description") {
            let summary = first_line_summary(description, 160);
            if !summary.is_empty() {
                line.push_str(&format!(": {summary}"));
            }
        }
        lines.push(line);
    }
    if lines.is_empty() {
        render_generic_text(data)
    } else {
        lines.join("\n")
    }
}

/// `tool schema <NAME>` text for one tool object from `list_tools`.
pub(crate) fn render_tool_schema_text(tool: &Value) -> String {
    let (Some(name), Some(input_schema)) = (value_str(tool, "name"), tool.get("inputSchema"))
    else {
        return render_generic_text(tool);
    };
    let mut out = String::new();
    out.push_str(name);
    if value_bool(tool, "readOnly") == Some(true) {
        out.push_str(" (read-only)");
    }
    if let Some(description) = value_str(tool, "description") {
        let description = description.trim();
        if !description.is_empty() {
            out.push_str("\n\n");
            out.push_str(description);
        }
    }
    out.push_str("\n\nInput:\n");
    out.push_str(&indent_lines(&render_generic_text(input_schema), "  "));
    if let Some(output_schema) = tool.get("outputSchema") {
        if !output_schema.is_null() {
            out.push_str("\n\nOutput:\n");
            out.push_str(&indent_lines(&render_generic_text(output_schema), "  "));
        }
    }
    out
}

fn indent_lines(text: &str, prefix: &str) -> String {
    text.lines()
        .map(|line| format!("{prefix}{line}"))
        .collect::<Vec<String>>()
        .join("\n")
}

/// Detail lines cap for sync failures/extras, so a long failure list
/// stays concise in text mode (JSON mode is unaffected).
const MAX_DETAIL_LINES: usize = 20;

fn render_sync_status_view(lines: &mut Vec<String>, indent: &str, status: &Value) {
    if let Some(state) = value_str(status, "state") {
        lines.push(format!("{indent}State: {state}"));
    }
    if let Some(error) = value_str(status, "error") {
        if !error.trim().is_empty() {
            lines.push(format!("{indent}Error: {error}"));
        }
    }
    if let Some(last) = value_str(status, "lastSuccessfulSync") {
        if !last.trim().is_empty() {
            lines.push(format!("{indent}Last successful sync: {last}"));
        }
    }
    if let Some(pending) = value_i64(status, "pendingMutations") {
        lines.push(format!("{indent}Pending mutations: {pending}"));
    }
    if let Some(failed) = value_array(status, "failedMutations") {
        lines.push(format!("{indent}Failed mutations: {}", failed.len()));
        for (index, entry) in failed.iter().enumerate() {
            if index >= MAX_DETAIL_LINES {
                lines.push(format!("{indent}  ... and {} more", failed.len() - index));
                break;
            }
            let kind = value_str(entry, "kind").unwrap_or("mutation");
            let thread = value_str(entry, "threadId").unwrap_or_default();
            let error = value_str(entry, "error").unwrap_or_default();
            let attempts = value_i64(entry, "attempts").unwrap_or(0);
            lines.push(format!(
                "{indent}  - {kind} {thread}: {error} (attempts {attempts})"
            ));
        }
    }
    if let Some(quarantined) = value_array(status, "quarantinedMessages") {
        lines.push(format!(
            "{indent}Quarantined messages: {}",
            quarantined.len()
        ));
        for (index, entry) in quarantined.iter().enumerate() {
            if index >= MAX_DETAIL_LINES {
                lines.push(format!(
                    "{indent}  ... and {} more",
                    quarantined.len() - index
                ));
                break;
            }
            let message = value_str(entry, "messageId").unwrap_or_default();
            let error = value_str(entry, "error").unwrap_or_default();
            lines.push(format!("{indent}  - {message}: {error}"));
        }
    }
    if let Some(errors) = value_array(status, "fetchErrors") {
        for entry in errors {
            let account = value_str(entry, "accountId").unwrap_or_default();
            let error = value_str(entry, "error").unwrap_or_default();
            lines.push(format!("{indent}Fetch error for {account}: {error}"));
        }
    }
}

/// Sync text (`sync_status` / `sync_now` / `flush_mutations`): the
/// combined status, then one line per account.
pub(crate) fn render_sync_status_text(data: &Value) -> String {
    let Some(status) = data.get("status") else {
        return render_generic_text(data);
    };
    let mut lines: Vec<String> = Vec::new();
    render_sync_status_view(&mut lines, "", status);
    if let Some(accounts) = value_array(data, "accounts") {
        if !accounts.is_empty() {
            lines.push("Accounts:".to_string());
            for account in accounts {
                let account_id = value_str(account, "accountId").unwrap_or_default();
                let Some(account_status) = account.get("status") else {
                    lines.push(format!("  {account_id}"));
                    continue;
                };
                let state = value_str(account_status, "state").unwrap_or_default();
                let pending = value_i64(account_status, "pendingMutations").unwrap_or(0);
                let failed =
                    value_array(account_status, "failedMutations").map_or(0, <[Value]>::len);
                let mut line = format!("  {account_id}: {state}, pending {pending}");
                if failed > 0 {
                    line.push_str(&format!(", failed {failed}"));
                }
                if let Some(error) = value_str(account_status, "error") {
                    if !error.trim().is_empty() {
                        line.push_str(&format!(" — {error}"));
                    }
                }
                lines.push(line);
            }
        }
    }
    if lines.is_empty() {
        render_generic_text(data)
    } else {
        lines.join("\n")
    }
}

fn proposal_summary_line(proposal: &Value) -> Option<String> {
    let id = value_str(proposal, "id")?;
    let title = value_str(proposal, "title").unwrap_or(id);
    let state = value_str(proposal, "state").unwrap_or_default();
    let source = value_str(proposal, "source").unwrap_or_default();
    let kind = value_str(proposal, "kind").unwrap_or_default();
    let account = value_str(proposal, "accountId").unwrap_or_default();
    let created = value_str(proposal, "createdAt").unwrap_or_default();
    let mut qualifier = String::new();
    if !source.is_empty() || !kind.is_empty() {
        qualifier = format!(" ({source}/{kind})");
        if source.is_empty() {
            qualifier = format!(" ({kind})");
        }
    }
    let mut line = format!("[{state}] {title}{qualifier}");
    for part in [account, created] {
        if !part.is_empty() {
            line.push_str(&format!(" {part}"));
        }
    }
    line.push_str(&format!(" {id}"));
    Some(line)
}

/// `proposals list` text: one line per proposal, newest first as the
/// host returns them, plus a `hasMore` note.
pub(crate) fn render_proposals_text(data: &Value) -> String {
    let Some(proposals) = value_array(data, "proposals") else {
        return render_generic_text(data);
    };
    if proposals.is_empty() {
        return "No proposals found.".to_string();
    }
    let mut lines: Vec<String> = Vec::new();
    for proposal in proposals {
        if let Some(line) = proposal_summary_line(proposal) {
            lines.push(line);
        }
    }
    if value_bool(data, "hasMore") == Some(true) {
        lines.push("More proposals available; narrow the list or raise --offset.".to_string());
    }
    if lines.is_empty() {
        render_generic_text(data)
    } else {
        lines.join("\n")
    }
}

/// `proposals get` (detail view) and `proposals cancel` (summary
/// view) text. Optional detail fields are printed only when present;
/// payload/result objects follow as indented pretty JSON.
pub(crate) fn render_proposal_text(data: &Value) -> String {
    let Some(id) = value_str(data, "id") else {
        return render_generic_text(data);
    };
    let title = value_str(data, "title").unwrap_or(id);
    let state = value_str(data, "state").unwrap_or_default();
    let source = value_str(data, "source").unwrap_or_default();
    let kind = value_str(data, "kind").unwrap_or_default();
    let mut heading = format!("{title}");
    if !state.is_empty() {
        heading.push_str(&format!(" [{state}]"));
    }
    if !source.is_empty() || !kind.is_empty() {
        heading.push_str(&format!(" ({source}/{kind})"));
    }
    let mut lines: Vec<String> = vec![heading, format!("ID: {id}")];
    for (label, key) in [
        ("Account", "accountId"),
        ("Created", "createdAt"),
        ("Expires", "expiresAt"),
        ("Resolved", "resolvedAt"),
        ("Client", "clientName"),
        ("Token label", "tokenLabel"),
    ] {
        if let Some(text) = value_str(data, key) {
            if !text.trim().is_empty() {
                lines.push(format!("{label}: {text}"));
            }
        }
    }
    for (label, key) in [
        ("Summary", "summary"),
        ("Reason", "reason"),
        ("Error", "error"),
    ] {
        if let Some(text) = value_str(data, key) {
            let text = text.trim();
            if !text.is_empty() {
                lines.push(format!("{label}: {text}"));
            }
        }
    }
    for (label, key) in [("Payload", "payload"), ("Result", "result")] {
        if let Some(payload) = data.get(key) {
            let is_empty_object = payload.as_object().is_some_and(|object| object.is_empty());
            if !payload.is_null() && !is_empty_object {
                lines.push(format!("{label}:"));
                lines.push(indent_lines(&render_generic_text(payload), "  "));
            }
        }
    }
    lines.join("\n")
}

/// `proposals assistants` text: one line per Inbox Assistant.
pub(crate) fn render_assistants_text(data: &Value) -> String {
    let Some(assistants) = value_array(data, "assistants") else {
        return render_generic_text(data);
    };
    let mut lines: Vec<String> = Vec::new();
    match value_bool(data, "runnerEnabled") {
        Some(true) => lines.push("Inbox Assistants (runner enabled):".to_string()),
        Some(false) => lines.push("Inbox Assistants (runner disabled):".to_string()),
        None => lines.push("Inbox Assistants:".to_string()),
    }
    if assistants.is_empty() {
        lines.push("No Inbox Assistants.".to_string());
        return lines.join("\n");
    }
    for assistant in assistants {
        let name = value_str(assistant, "name")
            .or_else(|| value_str(assistant, "agentId"))
            .unwrap_or_default();
        let enabled = match value_bool(assistant, "enabled") {
            Some(true) => "enabled",
            Some(false) => "disabled",
            None => "unknown",
        };
        let pending = value_i64(assistant, "pendingCount").unwrap_or(0);
        let mut line = format!("- {name} ({enabled}): {pending} pending");
        if let Some(account) = value_str(assistant, "accountId") {
            if !account.trim().is_empty() {
                line.push_str(&format!(", account {account}"));
            }
        }
        if let Some(last_run) = assistant.get("lastRun") {
            if !last_run.is_null() {
                let state = value_str(last_run, "state").unwrap_or_default();
                let finished = value_str(last_run, "finishedAt").unwrap_or_default();
                let scanned = value_i64(last_run, "scanned").unwrap_or(0);
                let proposed = value_i64(last_run, "proposed").unwrap_or(0);
                line.push_str(&format!(
                    ", last run {state} at {finished} (scanned {scanned}, proposed {proposed})"
                ));
                if let Some(error) = value_str(last_run, "error") {
                    if !error.trim().is_empty() {
                        line.push_str(&format!(" — {error}"));
                    }
                }
            }
        }
        lines.push(line);
    }
    lines.join("\n")
}

/// Human-readable text for one tool response, dispatching on the
/// tool name with a generic pretty-JSON fallback.
pub(crate) fn render_tool_text(tool: &str, data: &Value) -> String {
    match tool {
        "list_accounts" => render_accounts_text(data),
        "sync_status" | "sync_now" | "flush_mutations" => render_sync_status_text(data),
        "list_proposals" => render_proposals_text(data),
        "get_proposal" | "cancel_proposal" => render_proposal_text(data),
        "list_inbox_assistants" => render_assistants_text(data),
        _ => match domain::render_domain_text(tool, data) {
            Some(text) => text,
            None => render_generic_text(data),
        },
    }
}

/// One event envelope as a concise human-readable line:
/// timestamp, topic, account, and the data payload (minus the
/// duplicated account id) when there is anything beyond it.
pub(crate) fn render_event_text(value: &Value) -> String {
    let topic = value_str(value, "type").unwrap_or("event");
    let mut parts: Vec<String> = Vec::new();
    if let Some(timestamp) = value_str(value, "timestamp") {
        if !timestamp.trim().is_empty() {
            parts.push(timestamp.to_string());
        }
    }
    parts.push(topic.to_string());
    let account = value_str(value, "accountId").unwrap_or_default();
    if !account.trim().is_empty() {
        parts.push(account.to_string());
    }
    if let Some(data) = value.get("data") {
        match data {
            Value::Object(object) if !object.is_empty() => {
                let extra: serde_json::Map<String, Value> = object
                    .iter()
                    .filter(|(key, _)| {
                        !(*key == "accountId" && value_str(data, "accountId") == Some(account))
                    })
                    .map(|(key, val)| (key.clone(), val.clone()))
                    .collect();
                if !extra.is_empty() {
                    parts.push(Value::Object(extra).to_string());
                }
            }
            Value::Object(_) => {}
            Value::Null => {}
            other => parts.push(other.to_string()),
        }
    }
    parts.join(" ")
}

/// One raw event line as text: the concise rendering when it parses
/// as an event envelope, else the line itself.
pub(crate) fn render_event_line(line: &str) -> String {
    match serde_json::from_str::<Value>(line.trim()) {
        Ok(value) => render_event_text(&value),
        Err(_) => line.trim().to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn globals(json: bool, compact: bool) -> GlobalOptions {
        GlobalOptions {
            json,
            compact,
            ..Default::default()
        }
    }

    #[test]
    fn json_mode_pretty_prints_and_compact_prints_one_line() {
        let value = json!({"a": 1, "b": [1, 2]});
        let mut out: Vec<u8> = Vec::new();
        write_output(&mut out, &globals(true, false), &value, "ignored").unwrap();
        let text = String::from_utf8(out).unwrap();
        assert!(text.contains('\n'));
        assert_eq!(serde_json::from_str::<Value>(text.trim()).unwrap(), value);

        for flags in [globals(true, true), globals(false, true)] {
            let mut out: Vec<u8> = Vec::new();
            write_output(&mut out, &flags, &value, "ignored").unwrap();
            let text = String::from_utf8(out).unwrap();
            assert_eq!(text.trim().lines().count(), 1, "{text}");
        }

        let mut out: Vec<u8> = Vec::new();
        write_output(&mut out, &globals(false, false), &value, "human text").unwrap();
        assert_eq!(String::from_utf8(out).unwrap(), "human text\n");
    }

    #[test]
    fn errors_are_structured_in_json_mode_and_plain_otherwise() {
        let error = CliError::runtime("refused", "not allowed here");
        let mut err: Vec<u8> = Vec::new();
        write_error(&mut err, &error, &globals(true, false));
        let parsed: Value = serde_json::from_slice(&err).unwrap();
        assert_eq!(parsed["ok"], json!(false));
        assert_eq!(parsed["code"], "refused");
        assert_eq!(parsed["error"], "not allowed here");

        let mut err: Vec<u8> = Vec::new();
        write_error(&mut err, &error, &globals(true, true));
        let text = String::from_utf8(err).unwrap();
        assert_eq!(text.trim().lines().count(), 1, "{text}");

        let mut err: Vec<u8> = Vec::new();
        write_error(&mut err, &error, &globals(false, false));
        assert_eq!(String::from_utf8(err).unwrap(), "error: not allowed here\n");
    }

    #[test]
    fn ping_text_shows_version_access_tools_and_topics() {
        let text = render_ping_text(&json!({
            "ok": true, "version": "1.2.3", "accessLevel": "read_only",
            "tokenLabel": "laptop", "toolCount": 55,
            "eventTopics": ["mail.changed", "snooze.woke"],
        }));
        assert!(text.contains("ThreeStrands 1.2.3"), "{text}");
        assert!(text.contains("read_only"), "{text}");
        assert!(text.contains("laptop"), "{text}");
        assert!(text.contains("55"), "{text}");
        assert!(text.contains("mail.changed"), "{text}");
        // Unexpected shapes fall back to JSON instead of panicking.
        assert!(render_ping_text(&json!({"nope": 1})).contains("\"nope\""));
    }

    #[test]
    fn accounts_text_marks_primary_and_details() {
        let text = render_accounts_text(&json!({"accounts": [
            {"email": "you@example.com", "nickname": "You", "provider": "gmail",
             "status": "connected", "isPrimary": true},
            {"email": "two@example.com", "nickname": null, "provider": "imap",
             "status": "connected", "isPrimary": false},
        ]}));
        assert!(text.contains("you@example.com"), "{text}");
        assert!(text.contains("primary"), "{text}");
        assert!(text.contains("gmail"), "{text}");
        assert!(text.contains("two@example.com"), "{text}");
        assert_eq!(
            render_accounts_text(&json!({"accounts": []})),
            "No accounts visible."
        );
    }

    #[test]
    fn tools_and_schema_text_are_concise_but_complete() {
        let list = render_tools_text(&json!({"tools": [
            {"name": "list_accounts", "description": "List accounts.\nMore detail.",
             "readOnly": true, "inputSchema": {}, "outputSchema": null},
            {"name": "sync_now", "description": "Sync now.", "readOnly": false,
             "inputSchema": {}, "outputSchema": null},
        ]}));
        assert!(
            list.contains("list_accounts (read-only): List accounts."),
            "{list}"
        );
        assert!(list.contains("sync_now:"), "{list}");
        assert!(!list.contains("More detail."), "{list}");

        let schema = render_tool_schema_text(&json!({
            "name": "list_accounts", "description": "List accounts.",
            "readOnly": true, "inputSchema": {"type": "object"},
            "outputSchema": {"type": "object"},
        }));
        assert!(schema.contains("list_accounts (read-only)"), "{schema}");
        assert!(schema.contains("Input:"), "{schema}");
        assert!(schema.contains("Output:"), "{schema}");
    }

    #[test]
    fn sync_text_summarizes_combined_and_per_account_status() {
        let text = render_sync_status_text(&json!({
            "status": {
                "state": "error", "lastSuccessfulSync": "2026-01-01T00:00:00Z",
                "cursor": null, "pendingMutations": 2,
                "failedMutations": [{"id": "f1", "kind": "archive", "threadId": "t1",
                                      "attempts": 3, "error": "boom", "createdAt": "x"}],
                "quarantinedMessages": [{"messageId": "m1", "threadId": "t1",
                                          "error": "bad", "createdAt": "x", "messageCount": 1}],
                "error": "fetch failed",
                "fetchErrors": [{"accountId": "you@example.com", "error": "down"}],
            },
            "accounts": [{"accountId": "you@example.com", "status": {
                "state": "idle", "pendingMutations": 2, "failedMutations": [],
                "quarantinedMessages": [], "error": null, "fetchErrors": [],
            }}],
        }));
        assert!(text.contains("State: error"), "{text}");
        assert!(text.contains("Pending mutations: 2"), "{text}");
        assert!(text.contains("boom"), "{text}");
        assert!(text.contains("you@example.com: idle, pending 2"), "{text}");
    }

    #[test]
    fn proposals_text_covers_list_detail_assistants_and_fallback() {
        let list = render_proposals_text(&json!({
            "proposals": [{"source": "mcp", "id": "p1", "kind": "send_draft",
                           "state": "pending", "accountId": "you@example.com",
                           "title": "Approve reply?", "createdAt": "2026-01-01T00:00:00Z"}],
            "hasMore": true,
        }));
        assert!(list.contains("[pending] Approve reply?"), "{list}");
        assert!(list.contains("p1"), "{list}");
        assert!(list.contains("More proposals"), "{list}");
        assert_eq!(
            render_proposals_text(&json!({"proposals": [], "hasMore": false})),
            "No proposals found."
        );

        let detail = render_proposal_text(&json!({
            "source": "mcp", "id": "p1", "kind": "send_draft", "state": "pending",
            "accountId": "you@example.com", "title": "Approve reply?",
            "summary": "A summary", "reason": null, "createdAt": "2026-01-01T00:00:00Z",
            "expiresAt": null, "resolvedAt": null, "error": null,
            "clientName": "agent", "tokenLabel": "laptop",
            "payload": {"subject": "hi"}, "result": null,
        }));
        assert!(detail.contains("Approve reply? [pending]"), "{detail}");
        assert!(detail.contains("A summary"), "{detail}");
        assert!(detail.contains("\"subject\": \"hi\""), "{detail}");

        let assistants = render_assistants_text(&json!({
            "runnerEnabled": true,
            "assistants": [{"agentId": "a1", "name": "Triage", "enabled": true,
                            "accountId": "you@example.com", "pendingCount": 3,
                            "lastRun": {"accountId": "you@example.com", "state": "completed",
                                        "error": null, "scanned": 9, "proposed": 1,
                                        "finishedAt": "2026-01-01T00:00:00Z"}}],
        }));
        assert!(assistants.contains("Triage"), "{assistants}");
        assert!(assistants.contains("3 pending"), "{assistants}");
        assert!(assistants.contains("scanned 9"), "{assistants}");

        let generic = render_tool_text("some_other_tool", &json!({"custom": [1]}));
        assert!(generic.contains("\"custom\""), "{generic}");
    }

    #[test]
    fn event_text_is_one_concise_line() {
        let text = render_event_line(
            r#"{"type":"mail.changed","timestamp":"2026-01-01T00:00:00Z","accountId":"you@example.com","data":{"accountId":"you@example.com","inbox":true}}"#,
        );
        assert_eq!(text.matches('\n').count(), 0, "{text}");
        assert!(text.contains("mail.changed"), "{text}");
        assert!(text.contains("you@example.com"), "{text}");
        assert!(text.contains("\"inbox\":true"), "{text}");
        assert!(!text.contains("\"accountId\""), "{text}");
        assert_eq!(render_event_line("not json"), "not json");
    }
}
